# 05 客户端 SDK：把 C++ 侧做成共享库

> 结论：**SDK 化是把「桥」变成「平台」的关键一步**，本包已完整实现。SDK 化会暴露两个被单客户端骨架掩盖的问题，二者在最终实现里都已解决。

---

## 1. 判断：该做，且收益明确

原包里 `cpp/client` 是一个**示例 ELF**（`myapp`），协议细节（`FrameHeader`、`seq`、iovec、`sig`/`slot`、REPLY 匹配）散在 `main.cpp` 里。改成 `libtgb_client.so` 后：

| 之前 | 之后 |
|---|---|
| 每个程序自己 copy `bridge_client.cpp` | `$PREFIX/lib/libtgb_client.so` 一份，全环境共享 |
| 每个程序自己 `GET_CAPS` 校验 | 库内懒连接时自动做，失败冒泡成 `TGB_ERR_REV` |
| 每个程序自己管 `REGISTER_EXT` 的 slot | 库内 `(sig,name)→slot` 缓存 + 桥侧幂等 |
| 脚本要懂 20 字节帧头 | 只见 `tgb_clear_color(...)` |
| 改协议要重编所有程序 | 只重编一个 .so，ABI 不变则调用方无感 |

**「不用管细节」的准确边界**：调用方不该碰帧/seq/socket/sig/slot；但**连接生命周期**和**GL 状态共享语义**不是「消失」了，而是由库替它管好。这两点做不到位，脚本会踩得更隐蔽。

---

## 2. 两个必须先解决的问题

### ① 原骨架的 `accept` 是单客户端 → SDK 化必然挂（已解决）

原 `render.rs::run` 是 `accept()` 阻塞等一个客户端，连接期间不呈现。做成共享库后，**每个脚本进程都 `dlopen` 并各开一条连接**，第二个脚本直接排队甚至挂住。

最终实现见 `rust/bridge/src/render.rs::run`：`poll(listen_fd + 所有 client_fd, timeout=0)`，每帧全量 drain，**所有命令仍在 `eglMakeCurrent` 那个 GL 线程里执行**（TLS 亲和不破）。应答按收到请求的那个 fd 回，`seq` 只需本连接内唯一。`socket.rs::accept()` 返回 `Option<RawFd>`，EAGAIN 为 None。

### ② GL 状态是全局单例 → 多个脚本会互相插帧

整个桥只有一个 `EglCtx` / `EGLContext`，**所有脚本共享同一份 GL 状态**（当前绑定的纹理、program、viewport…）。A 脚本 `bind_texture` 之后、还没 `draw` 之前，B 脚本可能插进来改了绑定。

两层对策：
- **`tgb_batch_*`**：把一组调用塞进一条 `OP_BATCH` 帧，桥侧在一个 `handle()` 里连续执行完再 `present()`，中途不 poll 别的 fd → 原子。日常脚本应尽量用 batch 提交一帧的完整状态。
- **文档约定**：把 viewport / clear color / 绑定类调用视为「每帧都要重设」，不要假设跨帧保持。若以后要真隔离，得在桥侧引入 per-client context（共享 `EGLContext` 的 `eglCreateContext(share=...)` + pbuffer），那是另一个量级的改动。

> 顺带：库内**不起线程**，同步请求-应答 + 一把 mutex 串行化。避免与 Python 解释器、信号、fork 交互；也让 REPLY 匹配天然可靠。

---

## 3. API 分层

```
脚本 / 程序（C、C++、Python ctypes、Shell via tgbcall）
        │  只见语义函数，不见协议
        ▼
libtgb_client.so   ← 本增量包
   ├─ 懒连接 + GET_CAPS 校验（GL_TABLE_REV）
   ├─ fork 检测自动重连（getpid 缓存）
   ├─ (sig,name)→slot 缓存
   ├─ REPLY 封装（tgb_get_error / tgb_map_buffer）
   └─ batch 累加 + OP_BATCH 提交
        │  C ABI（extern "C"），复用原包 BridgeClient 帧层
        ▼
$ PREFIX/tmp/bridge.sock ──► libbridge.so ──► 真 GPU
```

| 层 | 给谁 | 例子 |
|---|---|---|
| 高层语义 API | 99% 脚本 | `tgb_clear_color`、`tgb_viewport`、`tgb_get_error` |
| 逃生舱 | 需要新扩展时 | `tgb_register(name, sig)` + `tgb_call(sig, slot, args)` |
| 批量 | 原子改状态 | `tgb_batch_begin/call/submit` |
| CLI | Shell | `tgbcall clear_color 0.15 0.42 0.85 1.0` |

`tgb_init()` 是可选的：不调也行，首次调用任意函数会读 `BRIDGE_SOCKET` 懒连接。返回 `TGB_ERR_REV` 时脚本应**立刻停**，不要继续发命令（这正是原包 `GET_CAPS` 漂移检测的价值上移到库边界）。

---

## 4. fork 处理（容易漏的一个）

脚本常见 `fork` + `exec` 或 shell 管道。子进程会继承 `fd_` 这个**整数值副本**：父子在同一条 `SOCK_SEQPACKET` 上各发各的，REPLY 会串台。

库内 `locked_ensure()` 缓存 `getpid()`，发现 pid 变化就 `close()` → 清空 slot 缓存 → 重新 `connect` + `GET_CAPS`。桥侧 `ExtRegistry` 按 `(sig,name)` 幂等，重注册回**同一个 slot**，所以缓存清空没有代价。这个设计与前面「动态段属于桥、不属于连接」的结论正好咬合。

---

## 5. `OP_BATCH` 协议（已实现）

`OP_BATCH = 0x0101`，payload = N × **24 字节**：

```
[u16 sig][u16 pad][u32 slot][Args 16B = 4×u32]
```

桥侧 `handle` 加一个分支，`chunks_exact(24)` 连续调 `gl_api::call`，不回 REPLY（带返回值的调用在 batch 内被忽略并打 warn，需结果请单独 `CALL_EXT`）。协议其余一字节不改，`CALL_EXT` 热路径完全不动。

---

## 6. 部署与构建

```
$PREFIX/lib/libtgb_client.so
$PREFIX/include/tgb/{tgb.h,glsig.h}
$PREFIX/lib/pkgconfig/tgb.pc
$PREFIX/bin/tgbcall
```

完整步骤见根目录 `BUILD.md`。最简路径：

```bash
cd tgb
python3 tools/gen_gl_table.py
bash tools/build-rust.sh <termux-app/app/src/main/jniLibs>   # 出 libbridge.so
# 合入 java/ 与 gradle/ 后 ./gradlew assembleDebug 并安装
cd cpp && bash build.sh                                      # Termux 内出 SDK 与 CLI
export BRIDGE_SOCKET=$PREFIX/tmp/bridge.sock
cc example.c $(pkg-config --cflags --libs tgb) -o example && ./example
python3 example.py
bash example.sh
```

**版本同步铁律**：`libbridge.so` 与 `libtgb_client.so` 必须来自同一轮 `tools/gen_gl_table.py`（当前 `GL_TABLE_REV=0x6EE765C3`）。只更新其中一个，脚本首次调用即返回 `TGB_ERR_REV`，这是设计好的快速失败。

## 7. 验收清单

| # | 动作 | 通过标准 |
|---|---|---|
| 1 | 按 `BUILD.md` 编译桥并安装 APK | logcat `bridge ready`，`tgbcall rev` 能连通 |
| 2 | `sdk/build.sh` | 产出 4 个文件 + `glsig.h` 打印 9 个签名族 |
| 3 | `cc example.c ... && ./example` | 屏幕变色，`glGetError` 打印 0x0 |
| 4 | `python3 example.py` | 同 3，且 `tgb_extensions()` 非空 |
| 5 | `bash example.sh` | `tgbcall rev` 打印与原包一致的 `0x6EE765C3` |
| 6 | **同时跑两个脚本** | 都成功，不挂起（验证多客户端 poll） |
| 7 | A 跑 batch、B 同时发普通命令 | batch 内状态不被 B 插帧 |
| 8 | 脚本里 `fork()` 后再调 SDK | 自动重连，`register` 回同一 slot |
| 9 | 只更新 `.so` 不更新桥 | 立刻 `TGB_ERR_REV`（验证漂移检测冒泡） |

---

## 8. 新增坑清单（补到原包 `05-pitfalls.md`）

1. **必须用本包的多客户端 `render.rs`**：旧单客户端骨架会让第二个脚本挂住。
2. **GL 状态全局共享**：batch 是缓解不是隔离；跨帧不要假设状态保持。
3. **fork 继承 fd**：库内 pid 检测重连是必需的，不是优化。
4. **库内不要起线程**：同步请求-应答 + mutex，避免与脚本运行时/信号交互。
5. **`OP_BATCH` 内不带返回值**：`glGetError` / `glMapBufferOES` 单独走 `CALL_EXT`。
6. **C ABI 头文件不能用 C++ `enum : uint16_t`**：`glsig.h` 必须由脚本转成宏，否则 C/ctypes 侧编译失败。
7. **版本同步**：桥 .so 与 SDK .so 同 revision；`pkg-config` 的 `.pc` 里 prefix 要写 Termux 的 `$PREFIX` 而不是 PC 路径。
8. **`Wl,-rpath`**：Termux 里 `libtgb_client.so` 不在系统库搜索路径，`tgbcall` 与调用方要带 rpath 或设 `LD_LIBRARY_PATH=$PREFIX/lib`。
9. **C++ STL 跨 .so 边界**：SDK 对外只暴露 C ABI（`extern "C"` + 基本类型），`std::string`/`std::vector` 不跨边界 —— 这是刻意的，别图方便改成 C++ 类导出。

---

## 9. 本地验证记录（本环境实跑，详见 `BUILD.md` 第 11 节）

| 项 | 结果 |
|---|---|
| `libtgb_client.so` 编译 | `g++ -std=c++17 -fPIC -shared -Wall -Wextra` 通过，导出 **25 个 `tgb_*` 符号** |
| `tgbcall` 编译 + `example.c` 链接 | 通过 |
| `example.py` | `py_compile` 通过 |
| `glsig.h` 生成 | 9 个签名族宏，与原包 `GlSig` 枚举一致 |
| 无 `BRIDGE_SOCKET` 时 | `example` 打印错误并返回 1；`tgbcall` 报 `tgb_init failed: -1` 并返回 1，**不崩溃** |
| 假桥端到端（Python 模拟 `SOCK_SEQPACKET` 服务端） | 收到 `GET_CAPS`→`CAPS`、`QUERY_EXTENSIONS`→`EXTENSIONS`、`CALL_EXT(sig=7,slot=0,16B)`、`CALL_EXT(sig=9,slot=14,16B)`、`OP_BATCH(len=72=3×24)`、`CALL_EXT(sig=5,slot=8,16B)`；`example` 打印 `table_rev=0x6EE765C3 static_base=15`，rc=0 |

仍未验证的部分同原包说明：Rust 侧 `cargo ndk` 真机编译、EGL/驱动真机行为。上述验证覆盖的是**协议编码与 SDK ABI**，不是 GPU 渲染。
