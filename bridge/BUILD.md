# 编译与部署文档（照着敲即可）

> 本包是**完整实现**：Rust 桥（`libbridge.so`）、Java 宿主、C++ 客户端 SDK（`libtgb_client.so` + `tgbcall`）全部为可编译源码，不再有「补丁片段」。
> 编译与实机由你执行；本环境已完成的验证见文末「本地已验证 / 未验证」。

---

## 0. 先看清产物关系与一条铁律

```
tools/gen_gl_table.py  ←★ 单一真源，任何构建前先跑
   ├── rust/bridge/src/gl_table_rev.rs ─┐
   ├── rust/bridge/src/gl_slots.rs    ─┼→ libbridge.so ─→ 打进 APK（app 进程，持 Surface/EGL）
   ├── cpp/include/gl_table.h         ─┤
   ├── cpp/include/tgb/glsig.h        ─┼→ libtgb_client.so + tgbcall ─→ Termux 内 $PREFIX
   └── cpp/include/gl_table_meta.h      ┘

APK（Java + libbridge.so）  ⇄  $PREFIX/tmp/bridge.sock  ⇄  Termux 内脚本/程序
```

**铁律**：`libbridge.so` 与 `libtgb_client.so` 必须来自**同一轮** `gen_gl_table.py`。
`GET_CAPS` 会比对 `GL_TABLE_REV`，只更新一侧 → 客户端第一次调用即返回 `TGB_ERR_REV(-2)`，这是刻意设计的快速失败。

当前生成值（以你本地跑出的为准）：`GL_STATIC_BASE=15`、`GL_TABLE_REV=0x6EE765C3`、9 个签名族。

---

## 1. 环境准备

### PC（编译 Rust 桥 + 打包 APK，可选交叉编 C++）

| 组件 | 版本建议 | 检查命令 |
|---|---|---|
| JDK | 17（termux-app 用的 Gradle 版本决定） | `java -version` |
| Android SDK / cmdline-tools | 最新 | `echo $ANDROID_HOME` |
| Android NDK | **LTS**（如 r27/r29） | `echo $ANDROID_NDK_HOME` |
| Rust stable | ≥ **1.77**（用到 `std::mem::offset_of!`） | `rustc --version` |
| Rust target | `aarch64-linux-android` | `rustup target list --installed` |
| cargo-ndk | 最新 | `cargo ndk --version` |
| Python 3 | ≥ 3.8 | `python3 --version` |

一次性安装：

```bash
rustup target add aarch64-linux-android
cargo install cargo-ndk --locked
export ANDROID_NDK_HOME=/path/to/android-ndk-rXX
```

> 若目标机型不是 arm64，把 `ANDROID_ABI` 改成 `armeabi-v7a`/`x86_64`/`x86`，并 `rustup target add` 对应的 Rust target（`armv7-linux-androideabi` / `x86_64-linux-android` / `i686-linux-android`）。`tools/build-rust.sh` 与 `cpp/build-cross.sh` 都读 `ANDROID_ABI`。

### Termux 内（编译 C++ 客户端，最省事的路径）

```bash
pkg update
pkg install clang make pkg-config
```

不需要在 Termux 内装 Rust（桥是 PC 交叉编的 .so）。

### 设备

- arm64 为主，建议 Android ≥ 7（API 24+）；`egl.rs::init` 已做 ES3→ES2 回落。
- 安装你自己 fork 编译出的 APK；`$PREFIX/tmp` 必须存在且属于该 app 的 UID。

---

## 2. 第 0 步：生成（所有构建之前）

```bash
cd tgb
python3 tools/gen_gl_table.py
```

输出应类似：

```
[ok] GL_TABLE entries : 15
[ok] Sig variants     : 9
[ok] GL_STATIC_BASE   : 15
[ok] GL_TABLE_REV     : 0x6EE765C3
[ok] wrote            : cpp/include/gl_table.h
[ok] wrote            : cpp/include/tgb/glsig.h
[ok] wrote            : cpp/include/gl_table_meta.h
[ok] wrote            : rust/bridge/src/gl_table_rev.rs
[ok] wrote            : rust/bridge/src/gl_slots.rs
```

脚本会校验 `Sig` 枚举取值连续 `1..N`（不连续直接退出），避免 `tables[sig-1]` 索引错位。

改完表或协议后，可再跑一次无需编译工具的跨语言自检（Rust/C++/C/ctypes 的 Sig、opcode、rev、slot 数、JNI 符号、括号平衡，共 40 项）：

```bash
python3 tools/check-consistency.py     # 全部通过（40 项）
```

---

## 3. 编译 Rust 桥 `libbridge.so`

```bash
# 参数是 fork 后的 termux-app 里 jniLibs 的绝对路径
bash tools/build-rust.sh /abs/path/to/termux-app/app/src/main/jniLibs
```

等价于：

```bash
cd rust/bridge
cargo ndk -t arm64-v8a -P 28 -o <jniLibs> build --release
```

> 注意参数大小写：cargo-ndk **4.x** 用大写 `-P` 指定 API level（小写 `-p` 是 `--package`，写 `-p 28` 会报 `unknown package: 28` 并 panic）；旧版 3.x 用小写 `-p`。`tools/build-rust.sh` 已按 4.x 修正。

产物：`<jniLibs>/arm64-v8a/libbridge.so`。

### 依赖与链接

`Cargo.toml` 的依赖只有：`jni 0.21`、`libc 0.2`、`libloading 0.8`、`anyhow 1`、`log 0.4`、`android_logger 0.14`。
FFI 链接：`#[link(name = "EGL")]`（libEGL.so）、`#[link(name = "android")]`（libandroid.so）。
`eglGetProcAddress` 由 `libloading` 运行时 `dlsym`，GLES 入口由它动态解析 —— **不需要链接 `libGLESv2/GLESv3`**。

### 不用 cargo-ndk 时（手动交叉）

新版 NDK 的 clang 都带 API 后缀（`aarch64-linux-android28-clang`），cargo 默认找不带后缀的会失败。在 `rust/bridge/.cargo/config.toml` 写：

```toml
[env]
CC_aarch64_linux_android = "/path/to/ndk/toolchains/llvm/prebuilt/linux-x86_64/bin/aarch64-linux-android28-clang"
AR_aarch64_linux_android = "/path/to/ndk/toolchains/llvm/prebuilt/linux-x86_64/bin/llvm-ar"

[target.aarch64-linux-android]
linker = "/path/to/ndk/toolchains/llvm/prebuilt/linux-x86_64/bin/aarch64-linux-android28-clang"
ar = "/path/to/ndk/toolchains/llvm/prebuilt/linux-x86_64/bin/llvm-ar"
```

然后 `cargo build --release --target aarch64-linux-android`，手动把 `target/aarch64-linux-android/release/libbridge.so` 拷到 `jniLibs/arm64-v8a/`。

### Rust 侧首次编译可能遇到的报错

| 报错 | 处理 |
|---|---|
| `offset_of!` 未找到 / unstable | rustc 需 ≥ 1.77，`rustup update stable` |
| `undefined reference to ANativeWindow_fromSurface` | 没链到 `libandroid.so`；确认 target 是 `aarch64-linux-android`（不是 `*-linux-*`）且 NDK sysroot 正确 |
| `undefined reference to eglGetDisplay` | `#[link(name = "EGL")]` 未生效；检查 NDK 的 `libEGL.so` 在 sysroot 里 |
| `android_logger` / `jni` API 不匹配 | 按报错微调：本包按 `jni 0.21`（`JNIEnv<'local>`、`JavaStr: Deref<CStr>`）、`android_logger 0.14` 写；若锁了别的版本，改动点集中在 `lib.rs` 的 `get_string` 与 `android_logger::Config` |
| `Symbol<EglGetProcAddress>` 不能解引用 | `gl_api.rs::Resolver::new` 用 `*sym`（`Symbol<T>: Deref<Target=T>`）；若版本不同改成 `std::mem::transmute_copy(&*sym)` |
| `libc::accept4` / `SOCK_NONBLOCK` 找不到 | 升级 `libc` 到 0.2 最新；Android bionic 提供 accept4 |
| `panic = "abort"` 与 JNI 边界 | 已设 `panic="abort"`，避免 unwind 跨 FFI；Rust 侧错误统一走 `anyhow` + log，不抛到 Java |

---

## 4. Java 集成与打 APK

### 4.1 拷贝文件

```
cp -r java/com/termux/bridge  <termux-app>/app/src/main/java/com/termux/
# 得到：
#   app/src/main/java/com/termux/bridge/BridgeNative.java
#   app/src/main/java/com/termux/bridge/BridgeHost.java
```

### 4.2 `TermuxActivity.java` 加三行

```java
import com.termux.bridge.BridgeHost;

public class TermuxActivity extends ... {
    private BridgeHost mBridgeHost;                       // ① 字段

    @Override protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        // ... 原有逻辑不动 ...
        mBridgeHost = BridgeHost.attach(this);           // ② 在 setContentView 之后
    }

    @Override protected void onDestroy() {
        if (mBridgeHost != null) mBridgeHost.release();  // ③ 先停桥
        super.onDestroy();
    }
}
```

`BridgeHost` 自己创建 `SurfaceView` 并 `addContentView` 叠加，不碰 `TerminalView`/`ExtraKeysView`；`surfaceCreated` 里调一次 `BridgeNative.nativeInit(surface, BRIDGE_SOCKET)`，`surfaceDestroyed` 里 `nativeStop()`。

**路径一致性**：`BridgeHost.BRIDGE_SOCKET` 写的是 `/data/data/com.termux/files/usr/tmp/bridge.sock`。如果你 fork 后改了 `applicationId` 或用了 `sharedUserId`/多用户，改成 `TermuxConstants.TERMUX_FILES_DIR_PATH + "/usr/tmp/bridge.sock"`，并保证与客户端 `BRIDGE_SOCKET` 环境变量**逐字节相同**（且 < 108 字节）。

### 4.3 Gradle

把 `gradle/app-build.gradle.snippet` 的内容合进 `app/build.gradle`，核心是：

```groovy
android {
    sourceSets {
        main { jniLibs.srcDirs += ['src/main/jniLibs'] }
    }
}
```

可选自动构建任务（snippet 里有注释版）：`preBuild.dependsOn 'buildRustBridge'`。

### 4.4 打包

```bash
cd <termux-app>
./gradlew assembleDebug        # 或项目文档里指定的构建命令
adb install -r app/build/outputs/apk/debug/app-debug.apk
```

> termux-app 各渠道 APK 有签名约束；自建调试版只要与设备上已装的 Termux 不冲突即可。若保留 `com.termux` 包名，注意与已有安装签名一致或先卸载。

---

## 5. 编译 C++ 客户端 SDK

### 路线 A：Termux 内直接编译（推荐，最省事）

```bash
# 把 cpp/ 与 tools/ 拷到手机（或 git clone 后），在 Termux 里：
cd tgb/cpp
bash build.sh
```

脚本做的事：
1. `clang++ -std=c++17 -fPIC -shared` 把 `tgb_client.cpp + bridge_client.cpp` 编成 `libtgb_client.so`；
2. 编 `tgbcall.cpp` → `tgbcall`（带 `-Wl,-rpath,$PREFIX/lib`）；
3. 编 `examples/example.c` → `example`（C 调用方示例）；
4. 安装头文件、`tgb.pc`；
5. `--no-install` 只产出到 `cpp/build/`；`--prefix` 可改安装位置。

产物：

```
$PREFIX/lib/libtgb_client.so
$PREFIX/bin/tgbcall
$PREFIX/bin/example
$PREFIX/include/tgb/{tgb.h,glsig.h}
$PREFIX/lib/pkgconfig/tgb.pc
```

### 路线 B：PC 交叉编译

```bash
export ANDROID_NDK_HOME=/path/to/android-ndk-rXX
export ANDROID_PLATFORM=28        # 脚本会拼 ${TRIPLE}${API}-clang++
bash cpp/build-cross.sh
# 产物：cpp/build/android-arm64-v8a/{libtgb_client.so,tgbcall,example}
adb push cpp/build/android-arm64-v8a/* /sdcard/
# Termux 内：
#   cp /sdcard/libtgb_client.so $PREFIX/lib/
#   cp /sdcard/tgbcall /sdcard/example $PREFIX/bin/ && chmod +x $PREFIX/bin/{tgbcall,example}
#   mkdir -p $PREFIX/include/tgb && cp /sdcard/{tgb.h,glsig.h} $PREFIX/include/tgb/  (从 cpp/include/tgb 取)
```

### 路线 C：CMake

```bash
cd cpp && cmake -B build-cmake -DCMAKE_BUILD_TYPE=Release . && cmake --build build-cmake
# Android 交叉见 cpp/CMakeLists.txt 末尾注释
```

### 调用方怎么编

```bash
cc myapp.c $(pkg-config --cflags --libs tgb) -o myapp
# 或： cc myapp.c -I$PREFIX/include -L$PREFIX/lib -ltgb_client \
#        -Wl,-rpath,$PREFIX/lib -o myapp
```

Python 用 `ctypes.CDLL("libtgb_client.so")`（见 `cpp/examples/example.py`），Shell 用 `tgbcall`（见 `example.sh`），都不需要额外依赖。

---

## 6. 部署与启动顺序（顺序不能反）

```bash
# 1) 装 APK 并启动（Java 侧 surfaceCreated → nativeInit → 建 socket + EGL）
adb install -r app-debug.apk
adb shell am start -n com.termux/.app.TermuxActivity     # 按你的实际 Activity 名

# 2) 确认桥就绪
adb logcat -s termux-gl-bridge:V
#   期望：EGL x.y / bridge ready: static_base=15 table_rev=0x... / client connected fd=N
ls -l $PREFIX/tmp/bridge.sock    # Termux 内，属主应为 u0_aXXX，不是 root

# 3) Termux 内设置并运行客户端
export BRIDGE_SOCKET=$PREFIX/tmp/bridge.sock
example                 # C 示例
python3 example.py      # Python ctypes
bash example.sh         # Shell / tgbcall
tgbcall rev             # 应打印 0x6EE765C3 base=15
```

**别用 root 起桥服务**：socket 属主必须是 app UID，否则普通 Termux 进程连不上。

---

## 7. 无设备自测（可选，但强烈建议先跑）

`tests/fake_bridge.py` 模拟桥的 `SOCK_SEQPACKET` 服务端，能验证握手、编码、batch、register、REPLY，不需要手机和 GPU：

```bash
# 终端 1
python3 tgb/tests/fake_bridge.py /tmp/tgb-test.sock

# 终端 2（先按路线 A 用 `CXX=g++ CC=gcc bash cpp/build.sh --no-install` 产出 cpp/build/）
# 注意：产物的 rpath 指向 $PREFIX/lib（真机路径），在 PC 上要显式给库搜索路径：
export LD_LIBRARY_PATH="$PWD/cpp/build"
BRIDGE_SOCKET=/tmp/tgb-test.sock tgb/cpp/build/example
BRIDGE_SOCKET=/tmp/tgb-test.sock tgb/cpp/build/tgbcall rev
BRIDGE_SOCKET=/tmp/tgb-test.sock tgb/cpp/build/tgbcall batch "clear_color .1 .2 .3 1; viewport 0 0 1080 1920; clear 0x4000"
BRIDGE_SOCKET=/tmp/tgb-test.sock tgb/cpp/build/tgbcall register glBindVertexArrayOES 1
```

服务端会打印每帧的 opcode / sig / slot / len，并校验 `magic/ver/len`。用它还能验证**多客户端**：同时跑两个终端的 `example`。

---

## 8. 真机验收清单

| # | 动作 | 通过标准 |
|---|---|---|
| 1 | `python3 tools/gen_gl_table.py` | 15 entries / 9 variants / rev 与两侧生成物一致 |
| 2 | `bash tools/build-rust.sh <jniLibs>` | 产出 `libbridge.so`，无链接错误 |
| 3 | `./gradlew assembleDebug` + 安装 | 启动无 `UnsatisfiedLinkError`，logcat 有 `bridge ready` |
| 4 | 屏幕呈现 | 出现清屏色，`eglSwapBuffers` 不报 `EGL_BAD_NATIVE_WINDOW` |
| 5 | `bash cpp/build.sh` | 产出 5 个文件，无编译警告错误 |
| 6 | `tgbcall rev` | `0x6EE765C3 base=15`；不一致立即停（查是否只更新了一侧） |
| 7 | `example` / `example.py` | 屏幕变色，`glGetError` 返回 0 |
| 8 | `tgbcall batch "..."` | 一帧内 3 项原子执行，画面无中间态 |
| 9 | 同时跑两个客户端 | 都成功、都不挂（验证多客户端 poll） |
| 10 | `tgbcall register ...` 两次 | 返回同一个 slot（桥侧 ExtRegistry 幂等） |
| 11 | 脚本里 `fork()` 后调用 SDK | 自动重连、register 回同一 slot |
| 12 | 按 HOME / 旋转 / 回前台 | `surfaceDestroyed → nativeStop` 不崩，回前台重新 `nativeInit` 正常 |
| 13 | 只更新 SDK 不更新桥 | 客户端立刻 `TGB_ERR_REV(-2)`（验证快速失败） |

---

## 9. 改 `GL_TABLE` / `Sig` 后的强制流程

```
改 rust/bridge/src/gl_api.rs 的 GL_TABLE（或 protocol.rs 的 Sig）
  → python3 tools/gen_gl_table.py          （5 个生成物同时变，GL_TABLE_REV 变）
  → bash tools/build-rust.sh <jniLibs>    （重新出 libbridge.so）
  → 重新 assembleDebug + 安装 APK
  → cd cpp && bash build.sh               （重新出 libtgb_client.so / tgbcall / example）
  → 两侧一起部署
  → tgbcall rev 校验新 rev
```

新增一个 GL 入口的完整示例（例如 `glBlendFunc`）：
1. 确认签名族够用；不够就在 `protocol.rs` 的 `Sig` 加一族（连续编号）、同步 `SIG_COUNT`、`from_u16` 的 match、`render.rs` 的 dispatch match。
2. `gl_api.rs` 的 `GL_TABLE` 末尾加 `("glBlendFunc", Sig::V_U32_U32)`。
3. 跑生成器 → C++ 侧自动出现 `SLOT_BLEND_FUNC` 与新 rev。
4. 想给脚本高层 API，就在 `tgb.h` 加声明 + `tgb_client.cpp` 加一个薄封装 + `tgbcall.cpp` 加一个命令分支（可选；不加的话脚本用 `tgb_call` / `tgbcall call` 逃生舱也能调）。

---

## 10. 错误排查速查

| 现象 | 优先查 |
|---|---|
| `GL_TABLE_REV drift` / `tgb_init failed: -2` | 只重编了一侧；两边重跑生成器 + 重新部署 |
| `tgb_init failed: -1` | `BRIDGE_SOCKET` 未设 / 两端路径不一致 / socket 还不存在（APK 没启动） / 属主是 root |
| `bind bridge socket` 失败 | 路径 ≥ 108 字节；`$PREFIX/tmp` 不存在或属主不对 |
| `eglCreateContext(ES3) failed` | Rust 侧已自动回落 ES2；若两个都失败看 `eglGetError` 与设备 GLES 支持 |
| `GL entry missing in static table: slot=N` | 该入口设备驱动不提供（Resolver 已试 OES/EXT/ARB）；`CALL_EXT` 落空槽会打 warn 并忽略 |
| `CALL_EXT on empty slot` | 动态段 slot 未注册成功，或静态段该槽解析失败（None 占位是设计） |
| 第二个脚本挂住 | 桥 APK 不是本包版本（旧骨架是单客户端 `accept`）；确认已用本包 `render.rs` |
| 画面被别的脚本改状态 | GL 状态全局单例；用 `tgb_batch_*` 提交一帧完整状态，跨帧不假设保持 |
| `OP_BATCH malformed payload` | 客户端与桥的 `BATCH_ITEM_SIZE` 不一致（应同为 24） |
| myapp 起不来 / `Permission denied` | W^X：必须是动态链接 bionic 的 ELF（靠 termux-exec 走 `/system/bin/linker64`），别编 musl 静态 |
| `error: undefined reference to ...` (C++) | 忘链 `-ltgb_client` 或 rpath 未设；Termux 里 `libtgb_client.so` 不在系统库路径 |
| 旋转后崩 | Surface 生命周期顺序：`nativeStop` → 停渲染线程 → `EglCtx::drop` → `ANativeWindow_release` |

看日志：`adb logcat -s termux-gl-bridge:V`；客户端错误直接打印在 stderr（`TGB_ERR_*` 的数值即返回码取负）。

---

## 11. 本环境已验证 / 未验证（如实说明）

**已验证**（本沙盒实跑）：
- `tools/gen_gl_table.py` 全量生成，且 Rust / C++ / C / ctypes 四侧的 `GL_TABLE_REV`、`GL_STATIC_BASE`、`SIG_COUNT` 一致；
- C++ 全量编译：`libtgb_client.so`、`tgbcall`、`example.c` 链接通过，`-Wall -Wextra` 无告警；
- `nm -D` 确认导出 25 个 `tgb_*` C ABI 符号；
- 用 `tests/fake_bridge.py` 做端到端：`GET_CAPS→CAPS`、`QUERY_EXTENSIONS→EXTENSIONS`、`CALL_EXT(sig=7,slot=0)`、`CALL_EXT(sig=9,slot=14)`、`OP_BATCH(72B = 3×24)`、`CALL_EXT(sig=5,slot=8)` 编码与顺序全部正确；
- 无 `BRIDGE_SOCKET` 时 C 示例与 `tgbcall` 干净失败、不崩溃；
- `example.py` 语法检查通过。

**未验证**（交给你）：
- Rust 侧 `cargo ndk build --release`（本环境无 Rust 工具链 / Android NDK，且无法联网安装）；首次编译请按第 3 节的表处理可能的 crate 版本差异；
- `./gradlew assembleDebug` 与真机 EGL/GPU 驱动行为；
- Java 文件与具体 termux-app 版本的 Gradle/SDK 兼容性（只依赖标准 Android API，风险低）。

Rust 代码已按 `jni 0.21` / `android_logger 0.14` / `libc 0.2` 的稳定 API 写，并把易变点集中在 `lib.rs`（JNI 取字符串）、`gl_api.rs::Resolver::new`（Symbol 解引用）两处；其余是纯 POSIX FFI 与 `#[repr(C)]` 结构体，跨版本风险很小。
