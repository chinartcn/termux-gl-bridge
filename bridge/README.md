# Termux GL Bridge —— 完整实现

fork `termux-app`，在 app 进程内用 **Rust `cdylib`** 持 `Surface`/EGL 直连真 GPU；
Termux 内的脚本/程序通过 **`libtgb_client.so`（C ABI）** 发语义命令，不碰帧、seq、socket、sig/slot。

不创建设备节点、不需要 root、不改 sepolicy、不用 proot、不用 VirGL。

> **编译与部署请看 [BUILD.md](BUILD.md)**（照着敲即可，含环境、逐步命令、验收清单、错误速查）。

## 架构

```
┌─────────────── app 进程（fork 自 termux-app）───────────────┐
│ Java: BridgeHost(SurfaceView) → BridgeNative.nativeInit()     │
│          ↓ 一次 JNI                                          │
│ Rust cdylib: libbridge.so                                    │
│   ANativeWindow → eglMakeCurrent → 单 GL 渲染线程             │
│   poll(listen + 所有 client, 0) → drain → gl* → eglSwapBuffers│
│   GlApi: 静态段[0,15) + 动态段[15,...) 共用 (sig, slot) 表    │
│   AF_UNIX SOCK_SEQPACKET 监听 $PREFIX/tmp/bridge.sock         │
└─────────────────────┬───────────────────────────────────────┘
                      │ FrameHeader(20B) + payload（一条消息 = 一帧）
                      ▼
┌─────────────────────────────────────────────────────────────┐
│ Termux 内：libtgb_client.so + tgbcall（C ABI / CLI）          │
│   懒连接 + GET_CAPS 漂移检测 + fork 重连 + slot 缓存 + batch  │
│   C/C++、Python ctypes、Shell 都可以直接调                    │
└─────────────────────────────────────────────────────────────┘
```

## 目录

| 路径 | 内容 |
|---|---|
| `BUILD.md` | ★ 编译文档（环境、生成、Rust/Java/Gradle/C++ 构建、部署、验收、排错） |
| `tools/gen_gl_table.py` | ★ 单一真源生成器（5 个生成物，含 `GL_TABLE_REV` 漂移检测常量） |
| `tools/check-consistency.py` | 跨语言一致性自检（Rust/C++/C/ctypes 的 Sig、opcode、rev、slot、JNI 符号，40 项） |
| `tools/build-rust.sh` | `cargo ndk` 出 `libbridge.so` |
| `rust/bridge/` | 完整 Rust `cdylib`：`lib/protocol/gl_api/egl/socket/render.rs` + `Cargo.toml` |
| `java/com/termux/bridge/` | `BridgeNative.java`（JNI 声明）+ `BridgeHost.java`（Surface 生命周期） |
| `gradle/app-build.gradle.snippet` | 合入 termux-app 的 gradle 片段 |
| `cpp/` | `libtgb_client.so` 实现、帧层、`tgbcall`、C/Python/Shell 示例、构建脚本、CMake、pkg-config |
| `tests/fake_bridge.py` | 无设备端到端自测（模拟桥服务端） |
| `docs/` | 架构 / 线协议 / Termux 集成 / 坑清单 / SDK 说明 |

## 关键设计

- **A+B 混合函数表**：15 项静态 `GL_TABLE` 编译期铺，动态段由 `REGISTER_EXT` 运行时追加；所有签名族 `Vec` 等长同步增长，`CALL_EXT` 与 dispatch 不区分来源。
- **TLS 亲和**：`eglGetProcAddress` 返回的是 TLS 跳转桩（`gl_hooks_t::ext.extensions[]`），注册与调用全部在 `eglMakeCurrent` 那个 GL 线程内。
- **多客户端**：单线程 `poll(...,0)` 全量 drain，无锁、不阻塞渲染；应答按收到请求的 fd 回。
- **原子 batch**：`OP_BATCH`（24B/项）在一个 `handle()` 内连续执行完再 `present`，缓解多脚本共享同一 GL 上下文的插帧问题。
- **快速失败**：`GET_CAPS` 比对 `GL_TABLE_REV`，桥与 SDK 版本不同步时第一个命令就报 `TGB_ERR_REV`。
- **fork 安全**：SDK 缓存 `getpid()`，变化时重连；桥侧 `ExtRegistry` 按 `(sig,name)` 幂等，slot 不失效。

## 三条铁律

1. 任何构建前先跑 `python3 tools/gen_gl_table.py`。
2. `libbridge.so` 与 `libtgb_client.so` 必须来自同一轮生成，两侧同步部署。
3. `BridgeHost.BRIDGE_SOCKET` 与客户端 `BRIDGE_SOCKET` 环境变量逐字节一致，且路径 < 108 字节。

## 状态

C++ 全链路已在本环境编译 + 假桥端到端验证；Rust 侧与真机 EGL/GPU 行为按 `BUILD.md` 由你编译验收（本环境无 Rust 工具链与 Android NDK）。详见 `BUILD.md` 第 11 节。
