# 04 坑清单（按类别汇总，对应最终实现）

## A. 帧与 ABI

1. **头 + payload 必须一次 `sendmsg`**：`SOCK_SEQPACKET` 每条 send 一帧，拆两次就变两帧。发送用 `iovec[2]`，接收也用 `iovec[2]` + `MSG_TRUNC` 检查。
2. **显式小端**：所有多字节字段手动 `to_le_bytes`/`from_le_bytes`，别靠 `#[repr(C)]` 的内存布局运气；`Caps` 的 `memcpy` 依赖同机同 ABI（同进程架构，成立）。
3. **`#[repr(C)]` 定长 + `static_assert`**：`FrameHeader=20`、`Args=16`、`Caps=16`。跨语言桥最常见的线上事故是 Rust 加了字段忘改 C++ 头，帧静默错位，比崩溃难查。
4. **`GL_TABLE_REV` 漂移检测**：改 `GL_TABLE` 或 `Sig` 必跑 `gen_gl_table.py`；C++ 在 `GET_CAPS` 比对失败要**立刻停**，不要继续发命令。
5. **`sun_path` ≤ 108**：`$PREFIX/tmp/bridge.sock` 通常够，别拼长包名。

## B. A+B 函数表（合并特有）

6. **各族 Vec 必须等长**：静态段 `vec![None; GL_TABLE.len()]`，动态段分配时所有族同步 `push(None)`，只给目标族填 `Some`。任何一处只 push 目标族 → slot 错位，症状是「随机调错函数」。
7. **解析失败保持 `None` 占位，绝不 `continue`**：否则后面所有静态 slot 偏移。`CALL_EXT` 落在空槽会打 warn 并忽略。
8. **`RawFn` 只是不透明句柄**：从不以 `unsafe extern "C" fn()` 调用，调用前才按 `sig` `transmute` 成真签名。
9. **签名族是硬约束**：transmute 到错误签名是 UB，不报错只随机崩。族不够就加新族（同步 `SIG_COUNT`、脚本、`from_u16` 范围、C++ `GlSig`）。
10. **预留族要扩 Args**：`V_U32_U32_I32_I32_U32_U32` 需要 8×u32，当前 `Args` 只有 4×u32，直接调会丢参数。
11. **动态段只增不减 + 上限 256**：slot 永不失效；`ExtRegistry` 按 `(sig,name)` 幂等去重，重连无需重放注册。
12. **带返回值的入口单独走 `REPLY`**：`glMapBufferOES` 返回指针、`glGetError` 返回 int、`glGen*` 带出参；纯 `CALL_EXT` 是单向的，别把返回值吞了。

## C. GL / EGL 运行时

13. **`eglGetProcAddress` 返回的是 TLS 跳转桩**：AOSP `getProcAddress.cpp` 的 `API_ENTRY` 桩读 `TLS_SLOT_OPENGL_API` 里的 `gl_hooks_t::ext.extensions[]`。地址可跨线程取，**注册与调用必须在 `eglMakeCurrent` 的那个 GL 线程**。
14. **`eglGetProcAddress` 只管 GLES 入口**：EGL 自身函数（含它自己）必须从 `libEGL.so` `dlsym`；核心 GL 入口也可 `#[link(name="GLESv3")]` 静态链接，只有扩展动态取。
15. **扩展名后缀回退**：无后缀 → `OES` → `EXT` → `ARB`；GL 里写「无后缀」名字，Resolver 负责试。
16. **先查扩展再注册**：函数指针非空 ≠ 设备支持。用 `glGetString(GL_EXTENSIONS)` / `glGetStringi` 的结果决定注册什么。
17. **GL 上下文线程亲和 + 渲染线程只在该线程**：`eglMakeCurrent` 底层 `setGLThreadSpecific()`；`JNIEnv` 也不跨线程，设计成 Java 推一次、Rust 自拉，别 `AttachCurrentThread` 回调 Java。
18. **Surface 生命周期顺序**：先停渲染线程 → `eglMakeCurrent(EGL_NO_CONTEXT)` → `eglDestroySurface/Context` → `ANativeWindow_release`。反了会 `EGL_BAD_NATIVE_WINDOW`。
19. **GL 版本兜底**：Android 只有 ES 子集，按 ES2/ES3 分层，别按桌面 OpenGL 写。
20. **GLES 图层链**：装了调试 layer 时 `eglGetProcAddress` 必须沿链下传，拿到的是 layer 的桩，语义仍对但性能不同；正式跑前确认没挂 layer。
21. **别做字符串分派**：`HashMap<String, fn>` 每帧查字符串等于自己重造 VirGL 慢路径；整数 `sig` + `match` 能优化成跳转表。

## D. Android / Termux

22. **W^X / termux-exec**：Android 10+ 禁止执行 app data 目录里的文件；Termux 靠 `LD_PRELOAD=$PREFIX/lib/libtermux-exec.so` 拦 `execve` 改走 `/system/bin/linker64`。C++ ELF 必须动态链接 bionic；**别编 musl 静态二进制**，别用直接发 `execve` syscall 的代码。
23. **`proot-distro` 会 `unset LD_PRELOAD`**：本桥不进 proot；若进，注意 socket 路径 bind 对齐。
24. **Termux 关 fd 循环**（仅 fd 继承方案）：`create_subprocess` 在 `execvp` 前把 `fd>2` 全 close，必须跳过 `BRIDGE_FD`；`dup2` 会清 CLOEXEC，别设 `SOCK_CLOEXEC`。
25. **socket 属主**：桥必须以 app UID 启动，别用 root 起（root 建的 socket guest 连不上）。
26. **bionic 不是 glibc**：`pthread` 已并入 libc（不用 `-lpthread`）；某些 glibc 扩展、`dlopen` 行为有差异；`std::thread`/`std::mutex` 正常。
27. **Java 侧别在 UI 线程 write**：沿用 `TerminalSession` 的独立写队列/线程模型；触摸高频时否则卡 UI。
28. **`cbindgen` / 头文件生成**：推荐用 `tools/gen_gl_table.py` 做单一真源；`cbindgen.toml` 是可选的 CI 校验路径。

## E. 当前实现的边界（不是 bug，是未做）

29. **GL 状态全局单例**：整个桥只有一个 EGLContext，多脚本共享；`OP_BATCH` 提供原子提交，但不做 per-client 隔离。跨帧不要假设状态保持。
30. **纹理/大 blob 未走桥**：需要时用 `memfd`/ashmem + `SCM_RIGHTS` 递 fd，别塞 seqpacket。
31. **Rust 侧未在 Android NDK 上编译验证**：`#[link(name="EGL")]` / `libandroid.so` FFI 与 EGL 常量按 AOSP/NDK 常见值给出；`jni 0.21` / `android_logger 0.14` 的小版本 API 差异按 `BUILD.md` 第 3 节排查表处理。
32. **客户端数量无上限**：`listen(16)`，但 `clients` Vec 不设上限。
