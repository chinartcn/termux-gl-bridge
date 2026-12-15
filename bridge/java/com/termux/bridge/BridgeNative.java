package com.termux.bridge;

import android.view.Surface;

/** 与 rust/bridge/src/lib.rs 的 #[no_mangle] 符号一一对应。 */
public final class BridgeNative {
    private BridgeNative() {}

    static {
        System.loadLibrary("bridge");   // libbridge.so，来自 jniLibs/arm64-v8a/
    }

    /** 唯一一次跨语言初始化：Surface + 私有 socket 路径；0 成功，<0 失败（看 logcat）。 */
    public static native int nativeInit(Surface surface, String socketPath);

    /** surfaceDestroyed 时调用：停渲染线程 → 释放 EGL/Window/socket。 */
    public static native int nativeStop();
}
