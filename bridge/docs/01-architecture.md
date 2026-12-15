# 01 架构、线程模型与生命周期

## 1. 模块划分

### Rust `libbridge.so`（app 进程内）

| 文件 | 职责 |
|---|---|
| `src/lib.rs` | JNI 入口 `nativeInit/nativeStop`；`ANativeWindow_fromSurface/release` 的 RAII 包装；全局 RUNNING / SOCK_FD |
| `src/protocol.rs` | `FrameHeader`(20B)、`Args`(16B)、`Caps`(16B)、`Sig` 枚举(9 族)、opcode 常量、小端编解码 |
| `src/gl_api.rs` | ★ `GL_TABLE` 单一真源、`GlApi.tables[SIG_COUNT][slot]`、`Resolver`、`build_api`、`ExtRegistry`、`register_ext`、`call` |
| `src/egl.rs` | `libEGL.so` FFI、`EglCtx::init/swap/shutdown`、Drop 自动释放 Surface/Context |
| `src/socket.rs` | `AF_UNIX SOCK_SEQPACKET` 监听、`sendmsg`/`recvmsg` 成帧、非阻塞 `poll_state` |
| `src/render.rs` | 渲染线程主体：`Bridge` 状态机、命令分派、默认呈现、GL 字符串查询 |

### C++ 客户端（Termux 内 ELF）

| 文件 | 职责 |
|---|---|
| `include/bridge_frame.h` | 帧结构 + `static_assert`（对应 protocol.rs） |
| `include/gl_table.h` | **生成物**：`GlSig`/`GlSlot`/`GL_STATIC_BASE`/`GL_TABLE_REV` |
| `src/bridge_client.*` | connect / send_frame / recv_frame / get_caps / query_extensions / register_ext / call_ext |
| `src/main.cpp` | 验收示例流程 |

### Java（fork 的 termux-app）

只做：`System.loadLibrary("bridge")`、创建 `SurfaceView`、`surfaceCreated` 里一次 `nativeInit(surface, socketPath)`、`surfaceDestroyed` 里 `nativeStop()`。不调 `gl*`、不做反射分发。

## 2. 线程模型

```
Java 主线程 (UI)
   └─ surfaceCreated → JNI nativeInit ──┐
                                        ▼
Rust 渲染线程（★ 唯一 GL 线程）
   ├─ EglCtx::init → eglMakeCurrent     ← TLS 上下文绑定到此线程
   ├─ Resolver::new → libEGL.so / eglGetProcAddress
   ├─ build_api → 静态段解析
   ├─ BridgeSocket::bind → listen
   └─ loop: drain 命令 → gl_api::call → present(glClear + eglSwapBuffers)
                          ▲
C++ 客户端线程            │ AF_UNIX SOCK_SEQPACKET（$PREFIX/tmp/bridge.sock）
   └─ sendmsg(头+payload) ┘
```

**为什么注册与调用必须在同一线程**：AOSP `getProcAddress.cpp` 里扩展入口是 `API_ENTRY` 桩，通过 `TLS_SLOT_OPENGL_API` 读 `gl_hooks_t::ext.extensions[_api]` 跳转；`eglMakeCurrent` 底层 `setGLThreadSpecific()` 把 context 放进调用线程的 TLS。地址可以跨线程取，但桩解引用读的是**当前线程**的 TLS。所以 `Resolver::new` / `build_api` / `register_ext` / `call` 全部放在渲染线程。

`JNIEnv` 不跨线程：实现设计成「Java 推一次、Rust 自己拉」，渲染线程不 `AttachCurrentThread`、不回调 Java，省掉一整类坑。

## 3. 生命周期时序

```
surfaceCreated
  → ANativeWindow_fromSurface        (acquire 引用)
  → BridgeSocket::bind + listen
  → spawn 渲染线程
      → eglGetDisplay / eglInitialize / eglChooseConfig
      → eglCreateWindowSurface / eglCreateContext(ES3) / eglMakeCurrent
      → Resolver + build_api(A 静态段)
      → accept 客户端
      → 循环 drain + present

surfaceDestroyed
  → nativeStop: RUNNING=false, close(listen fd)
  → 渲染线程退出循环
  → EglCtx::drop:
      eglMakeCurrent(EGL_NO_CONTEXT)
      eglDestroySurface / eglDestroyContext / eglTerminate
      ANativeWindow_release           (NativeWindowGuard::drop)
  → BridgeSocket::drop: close + unlink socket
```

顺序不能反：**先停线程再释放 Surface**，否则 `eglSwapBuffers` 拿到失效窗口报 `EGL_BAD_NATIVE_WINDOW`。

## 4. 已实现与扩展点

| 已实现 | 说明 |
|---|---|
| 多客户端 | `render.rs::run` 用 `poll(listen fd + 所有 client fd, timeout=0)`，每帧全量 drain；无客户端期间仍 `present()` |
| `OP_BATCH` | 24B/项，一个 `handle()` 内连续执行完再 `present`，对其它客户端原子 |
| ES3→ES2 回落 | `egl.rs::init` 先试 ES3，失败回落 ES2 |
| 非阻塞 accept | `socket.rs::accept() -> Option<RawFd>`，EAGAIN 返回 None，不构造错误字符串 |
| REPLY 封装 | SDK 侧 `tgb_get_error` / `tgb_map_buffer` 同步等 REPLY |

| 现状 | 扩展方向 |
|---|---|
| `Args` 只有 4×u32 | 预留族 `V_U32_U32_I32_I32_U32_U32` 需把 Args 扩到 8×u32，并同步 C++ 头 |
| `REPLY` 只承载一个 u32/u64 | 带出参的 `glGen*`、`glGetBufferSubData` 需共享内存或更长 REPLY |
| 纹理/大块数据未走桥 | 若要传 blob：用 `memfd`/ashmem + `SCM_RIGHTS` 递 fd，别塞 seqpacket |
| 输入事件未接入 | 复用 `TerminalSession` 的独立写队列模型，加一个 `OP_INPUT` 帧；或用 socketpair 继承 fd |
| GL 状态全局单例 | 真隔离需 per-client context（共享 `EGLContext` 的 `eglCreateContext(share=...)` + pbuffer），属另一个量级 |
| 客户端数量无上限 | 可加 32 上限并在超限时直接 `close` |

## 5. 为什么不是别的架构（速查）

- 不是 **PTY**：字符设备无 mmap / fd 传递，`mmap` 返回 `ENODEV`；GPU 要零拷贝。
- 不是 **LD_PRELOAD / proot extension**：那些是给「不认识你的程序」用的兼容层。
- 不是 **VirGL/Venus**：那是把 Mesa 的命令流序列化到 vtest socket；两端自写只需十几个 opcode。
- 不是 **Java GLES30 反射分发**：固定静态方法表 + 50–60 倍开销 + GL 上下文 TLS 亲和。
