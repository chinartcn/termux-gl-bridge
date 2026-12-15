# Termux GL Bridge — ARM 双 ABI 集成版 Termux

让 Termux 内运行的程序**直接调用真机 GPU（OpenGL ES）**的桥接方案。不建设备节点、不需要 root、不改 sepolicy、不依赖 proot/VirGL。

本仓库是基于 [termux-app](https://github.com/termux/termux-app) master 的定制版本，集成了 Termux GL Bridge（tgb），并已构建出 arm32 / arm64 双 ABI 的 debug APK（见 [Releases](https://github.com/chinartcn/termux-gl-bridge/releases)）。

## 工作原理

```
APK(Java: BridgeHost + libbridge.so)  ⇄  $PREFIX/tmp/bridge.sock  ⇄  Termux 内的 C/C++/Python/Shell 客户端
```

- fork `termux-app`，在 app 进程内用 Rust `cdylib` 持有 Surface/EGL，由渲染线程驱动 GL。
- Termux 内的程序通过 C ABI 共享库 `libtgb_client.so` 发送语义命令（`GET_CAPS` / `CALL` / `BATCH` / `REGISTER_EXT`）。
- 静态 A 表 + 运行时 B 表混合，TLS 线程亲和；多客户端单线程 `poll(...,0)` 全量 drain，不阻塞渲染。

## 目录结构

| 路径 | 说明 |
|---|---|
| `bridge/` | GL 桥完整源码：Rust 服务端、C/C++/Python/Shell 客户端 SDK、GL 表生成器、跨语言一致性自检、协议/架构文档 |
| `termux-app/` | 集成后的 termux-app 源码；`app/src/main/java/com/termux/bridge/` 为 JNI 宿主，`app/src/main/jniLibs/{armeabi-v7a,arm64-v8a}/libbridge.so` 为双 ABI 桥库 |
| `代码审查与构建报告.md` | 代码审查发现的 3 个 bug、修复方式、完整构建与验证记录 |

## 集成点

相对原生 termux-app，只改了 3 处：

1. `app/src/main/java/com/termux/bridge/`：新增 `BridgeHost.java`、`BridgeNative.java`。
2. `app/src/main/java/com/termux/app/TermuxActivity.java`：加 import、字段、`onCreate` 启动桥、`onDestroy` 停桥（共 4 行改动）。
3. `app/build.gradle`：加 `jniLibs.srcDirs`，并把 split ABI 限定为 `armeabi-v7a` / `arm64-v8a`。

## 从源码构建

环境要求：JDK 20、Android SDK（platform 36 / build-tools 36）、Android NDK r27c、Rust + `aarch64-linux-android` + `armv7-linux-androideabi` target、`cargo-ndk` 4.x。

```bash
# 1. 编译双 ABI 的 libbridge.so
cd bridge/rust/bridge
export ANDROID_NDK_HOME=/path/to/android-ndk-r27c
cargo ndk -t armeabi-v7a -t arm64-v8a -P 28 \
  -o ../../termux-app/app/src/main/jniLibs build --release

# 2. 构建 APK（bootstrap 文件系统会自动下载）
cd ../../termux-app
export ANDROID_HOME=/path/to/android-sdk
export TERMUX_SPLIT_APKS_FOR_DEBUG_BUILDS=1
./gradlew assembleDebug
```

产物在 `termux-app/app/build/outputs/apk/debug/`。详细命令与验收清单见 `bridge/BUILD.md`。

> 注意：`cargo-ndk` 4.x 用 **大写 `-P`** 表示 API level；旧文档里的 `-p 28` 会被解析成 `--package` 而报错，本仓库已修正。

## 已修复的问题

| 级别 | 位置 | 问题 | 修复 |
|---|---|---|---|
| P0 | `bridge/rust/bridge/src/render.rs` | 多客户端循环 `pfds[i+1]` 越界，配合 `panic="abort"` 会在真机首个客户端连接时崩溃 | `accept` 前固定 `n_polled`，只 drain 已 poll 的客户端 |
| P1 | `bridge/BUILD.md`、`bridge/tools/build-rust.sh` | `cargo ndk -p 28` 在 4.x 下报 `unknown package` | 改为 `-P 28` |
| P1 | `bridge/rust/bridge/src/socket.rs` | `sockaddr` 长度硬编码 `u32`，armv7 上 `socklen_t` 为 `i32`，32 位编译报 `E0308` | 改用 `libc::socklen_t` |

## GL loader 架构（khronos-egl + glow）

EGL 自身函数由 `khronos-egl` 的 `DynamicInstance::<EGL1_5>` 从 `libEGL.so(.1)` 动态加载；config 协商分两轮（ES3 → ES2），不再硬要 DEPTH / ALPHA，找不到 config 时明确报错而非静默失败。

`EglCtx` 持有唯一的 loader（`Arc<DynamicInstance>`）：`Resolver` 用它填 `GL_TABLE`，`glow` 也用同一个 `get_proc_address` 做启动探测——两边看到的函数地址完全一致，`GL_TABLE_REV`（`0x6EE765C3`）校验照旧有效。glow 只负责能力探测与诊断（`gl.version()` → CAPS 帧，`supported_extensions()` → QUERY_EXTENSIONS 帧）；热路径仍走 `gl_api::call` → `Vec<Option<RawFn>>`，解析失败继续 `push(None)` 占位。

`GL_TABLE`、Sig 族、slot 空间、`CALL_EXT` / `OP_BATCH` / `REGISTER_EXT` 均未改动。

## 内置客户端 / 默认不渲染（v1.1.1）

APK 默认**不渲染**（避免黑屏盖住终端）：只有 Termux 内的客户端连上并把命令发过来，顶部 GL 小窗才出画面。SurfaceView 是顶部 220dp 小窗，下半屏终端可正常输入。

客户端 SDK 已交叉编译并内置到 APK，由 `TgbClientInstaller` 在 bootstrap 完成后自动安装到 `$PREFIX`。**装好 APK 进 Termux 直接运行**：

```bash
export BRIDGE_SOCKET=$PREFIX/tmp/bridge.sock
example          # 顶部小窗应变成蓝色 (0.15, 0.42, 0.85)
tgbcall rev     # 看到 table_rev=0x6EE765C3 即链路通
```

内置内容：`$PREFIX/bin/{example,tgbcall}`、`$PREFIX/lib/libtgb_client.so`、`$PREFIX/include/tgb/*.h`、`$PREFIX/lib/pkgconfig/tgb.pc`，均为对应 ABI、自包含（不依赖 libc++_shared）。可用 `pkg-config --cflags --libs tgb` 编译自己的程序。

## 验证状态

- ✅ GL 表生成器、40 项跨语言一致性自检
- ✅ C++ 客户端 SDK 编译（`-Wall -Wextra` 无告警）与假桥端到端测试
- ✅ Rust 双 ABI 交叉编译，`libbridge.so` 导出 `nativeInit` / `nativeStop`
- ✅ 三份 debug APK 构建成功，`apksigner verify` 通过
- ⏳ **真机 GPU/EGL 行为未验证**（本机无 Android 设备；bridge 依赖 JNI + Surface + EGL，无法在 PC 上运行）
- ⏳ `nativeStop` → 快速 `surfaceCreated` 的竞态（旋转/HOME 回前台）建议真机实测

## 许可

`bridge/` 与集成代码沿用原项目许可；`termux-app/` 部分遵循 [GPL-3.0](termux-app/LICENSE.md)。
