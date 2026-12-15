# 03 termux-app 集成

## 1. 实测规模（master 分支 tarball）

| 模块 | 文件数 | 行数 | 与桥的关系 |
|---|---|---|---|
| `termux-shared` | 122 | 27,387 | 只借路径常量；不动 |
| `terminal-emulator` | 39 | 12,674 | 借 `TerminalSession` 的队列/线程模型；`termux.c` 零改动 |
| `app` | 36 | 7,032 | ★ 加三行接入 `BridgeHost` |
| `terminal-view` | 8 | 2,880 | 不动 |

仓库共 347 文件 / 约 5.0 万物理行（有效代码约 3.25 万行），但本桥**要动的存量代码只有 3 行**；新增代码（Rust 桥 + Java 宿主 + C++ SDK）反而更多。

## 2. 接入步骤

### ① 拷贝 Java 文件

```
cp -r java/com/termux/bridge  <termux-app>/app/src/main/java/com/termux/
```

得到 `BridgeNative.java`（JNI 声明 + `System.loadLibrary("bridge")`）与 `BridgeHost.java`（SurfaceView + 生命周期 + 一次 `nativeInit`）。

### ② `TermuxActivity.java` 加三行

```java
import com.termux.bridge.BridgeHost;

public class TermuxActivity extends ... {
    private BridgeHost mBridgeHost;                       // ① 字段

    @Override protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        // ... 原有逻辑不动 ...
        mBridgeHost = BridgeHost.attach(this);           // ② setContentView 之后
    }

    @Override protected void onDestroy() {
        if (mBridgeHost != null) mBridgeHost.release();  // ③ 先停桥
        super.onDestroy();
    }
}
```

`BridgeHost` 自己创建 `SurfaceView` 并 `addContentView` 叠加到 `android.R.id.content`，不破坏 `TerminalView`/`ExtraKeysView`。`surfaceCreated` 里调一次 `nativeInit(surface, BRIDGE_SOCKET)`，`surfaceDestroyed` 里 `nativeStop()`。

若想让渲染全屏覆盖终端，把 `BridgeHost.attach` 里的 `addView` 换成 `activity.setContentView(v)`；`setZOrder(int)` 可控制层级。

### ③ Gradle

合入 `gradle/app-build.gradle.snippet`，核心是 `jniLibs.srcDirs += ['src/main/jniLibs']`，把 `tools/build-rust.sh` 产出的 `libbridge.so` 打进 APK。可选挂 `preBuild.dependsOn 'buildRustBridge'` 自动构建。

### ④ 路径一致性

`BridgeHost.BRIDGE_SOCKET` = `/data/data/com.termux/files/usr/tmp/bridge.sock`。
若改了 `applicationId`、用了 `sharedUserId` 或多用户，改成 `TermuxConstants.TERMUX_FILES_DIR_PATH + "/usr/tmp/bridge.sock"`，并与客户端 `BRIDGE_SOCKET` 环境变量**逐字节相同**（且 < 108 字节）。

## 3. 完全不用改的东西

- `terminal-emulator/src/main/jni/termux.c`：选 socket 方案，C++ 客户端自己 `connect($PREFIX/tmp/bridge.sock)`，与 `create_subprocess` 的 fork/exec 时序解耦，**`termux.c` 一行都不用动**（也不需要改那段关 fd 循环）。
- `terminal-emulator/.../JNI.java`：桥用独立的 `com.termux.bridge.BridgeNative`，不动。
- `TerminalEmulator.java`(3571) 的 VT/ANSI 状态机、`WcWidth`、`TerminalRenderer`：终端仿真层。
- `TermuxService` 会话/通知管理、`RunCommandService`、`termux-shared` 工具库：白拿。
- `termux-exec`（独立仓库）：以 `LD_PRELOAD` 在运行时拦 `execve`，解决 Android 10+ W^X 与路径问题，不用 fork。

> 若将来要加「输入事件通道」并选 fd 继承方案，才需要改 `termux.c` 那段 `opendir("/proc/self/fd")` 的关 fd 循环，跳过 `BRIDGE_FD`，并在 `clearenv()` 之后 `dup2(...,3)` + `setenv("BRIDGE_FD","3",1)`；`dup2` 会清掉新 fd 的 CLOEXEC，别设 `SOCK_CLOEXEC`。当前实现不需要。

## 4. 运行时约束

| 约束 | 后果 |
|---|---|
| Android 10+ 禁止执行 app data 目录里的文件 | C++ ELF 必须动态链接 bionic，靠 termux-exec 走 `/system/bin/linker64`；别编 musl 静态二进制 |
| `proot-distro` 启动会 `unset LD_PRELOAD` | 本桥不进 proot；若进，socket 方案仍可用（注意路径 bind 对齐） |
| `JNIEnv` 线程亲和 | 渲染线程不回调 Java，设计成 Java 推一次 / Rust 自拉 |
| EGL context 线程亲和 | `eglMakeCurrent` 在渲染线程，注册与调用同城 |
| `sun_path` ≤ 108 | 用短路径 |
| 许可 | termux-app 为 GPLv3（含 Apache-2.0 的 Terminal Emulator for Android 代码），fork 注意署名与许可 |

## 5. 与 `TerminalSession` 模型的关系

`TerminalSession` 用独立写/读线程 + 队列，避免主线程阻塞在 PTY fd 上。若以后加 `OP_INPUT`，Java 侧照抄这个独立写队列模型，Rust 侧 `poll(...,0)` 非阻塞 drain；不要在主线程 `write`，也不要让渲染线程等事件。
