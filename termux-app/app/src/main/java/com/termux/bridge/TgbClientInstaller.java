package com.termux.bridge;

import android.content.Context;
import android.content.res.AssetManager;
import android.os.Build;
import android.util.Log;

import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;

/**
 * 把 APK assets 里内置的 tgb 客户端 SDK 安装到 Termux $PREFIX。
 * bootstrap 解压是异步的，因此后台线程轮询等待 $PREFIX/bin 出现再写文件（幂等）。
 */
public final class TgbClientInstaller {
    private static final String TAG = "termux-gl-bridge";
    private static final String PREFIX = "/data/data/com.termux/files/usr";
    private static final String ASSET_ROOT = "tgb";
    private static final String MARKER = PREFIX + "/lib/.tgb_installed_v1";

    private TgbClientInstaller() {}

    /** 在 Activity.onCreate 调用，非阻塞。 */
    public static void installAsync(final Context ctx) {
        new Thread(() -> {
            // 等待 bootstrap 解压完成：以 $PREFIX/bin/sh 出现为准（最长约 2 分钟）。
            for (int i = 0; i < 60; i++) {
                File sh = new File(PREFIX + "/bin/sh");
                if (sh.isFile()) break;
                try { Thread.sleep(2000); } catch (InterruptedException e) { return; }
            }
            try {
                doInstall(ctx.getAssets());
                Log.i(TAG, "tgb client SDK installed into " + PREFIX);
            } catch (Exception e) {
                Log.e(TAG, "tgb client install failed: " + e);
            }
        }, "tgb-client-installer").start();
    }

    private static void doInstall(AssetManager am) throws IOException {
        File marker = new File(MARKER);
        if (marker.exists()) return; // 幂等：已安装

        String abi = pickAbi();
        mkdirs(PREFIX + "/bin");
        mkdirs(PREFIX + "/lib");
        mkdirs(PREFIX + "/include/tgb");
        mkdirs(PREFIX + "/lib/pkgconfig");
        mkdirs(PREFIX + "/tmp");

        // 1) 按 ABI 安装二进制
        for (String name : new String[]{"libtgb_client.so", "tgbcall", "example"}) {
            copyAsset(am, ASSET_ROOT + "/" + abi + "/" + name, PREFIX +
                    (name.endsWith(".so") ? "/lib/" : "/bin/") + name, true);
        }
        // 2) 头文件
        for (String name : new String[]{"tgb.h", "glsig.h"}) {
            copyAsset(am, ASSET_ROOT + "/include/" + name, PREFIX + "/include/tgb/" + name, false);
        }
        // 3) pkg-config
        copyAsset(am, ASSET_ROOT + "/pkgconfig/tgb.pc", PREFIX + "/lib/pkgconfig/tgb.pc", false);

        if (!marker.createNewFile()) Log.w(TAG, "marker create failed (race)");
    }

    /** 优先 arm64-v8a，回落 armeabi-v7a；与 APK 内置的两套 ABI 对应。 */
    private static String pickAbi() {
        for (String a : Build.SUPPORTED_ABIS) {
            if ("arm64-v8a".equals(a)) return "arm64-v8a";
            if ("armeabi-v7a".equals(a)) return "armeabi-v7a";
        }
        return "arm64-v8a";
    }

    private static void mkdirs(String path) {
        File d = new File(path);
        if (!d.isDirectory()) d.mkdirs();
    }

    private static void copyAsset(AssetManager am, String asset, String dest, boolean executable)
            throws IOException {
        try (InputStream in = am.open(asset); OutputStream out = new FileOutputStream(dest)) {
            byte[] buf = new byte[8192];
            int n;
            while ((n = in.read(buf)) > 0) out.write(buf, 0, n);
        }
        File f = new File(dest);
        if (executable) {
            // 0755
            f.setReadable(true, false);
            f.setWritable(true, false);
            f.setExecutable(true, false);
        }
    }
}
