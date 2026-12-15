package com.termux.bridge;

import android.app.Activity;
import android.util.Log;
import android.view.Choreographer;
import android.view.Surface;
import android.view.SurfaceHolder;
import android.view.SurfaceView;
import android.widget.FrameLayout;

/**
 * Java 侧唯一职责：持有 Surface + 生命周期 + 一次 JNI 初始化。
 * 不调任何 gl*、不做反射分发、不碰帧协议。
 *
 * 接入 TermuxActivity 的方式见 docs/03-termux-integration.md：
 *   private BridgeHost bridgeHost;
 *   onCreate:     bridgeHost = BridgeHost.attach(this);
 *   onDestroy:    bridgeHost.release();
 */
public final class BridgeHost implements SurfaceHolder.Callback {

    private static final String TAG = "termux-gl-bridge";

    /** 与 TermuxConstants.TERMUX_FILES_DIR_PATH + "/usr/tmp/bridge.sock" 等价。
     *  务必保持 < 108 字节（sockaddr_un.sun_path）。*/
    public static final String BRIDGE_SOCKET =
            "/data/data/com.termux/files/usr/tmp/bridge.sock";

    private final Activity activity;
    private SurfaceView surfaceView;
    private boolean ready = false;
    private boolean vsyncScheduled = false;

    private BridgeHost(Activity activity) { this.activity = activity; }

    /** 在 Activity.onCreate 里调用：创建 SurfaceView 并叠加到现有 content view 之上。 */
    public static BridgeHost attach(Activity activity) {
        BridgeHost host = new BridgeHost(activity);
        SurfaceView v = new SurfaceView(activity);
        v.getHolder().addCallback(host);
        host.surfaceView = v;

        // 顶部小窗：只占屏幕顶部一小条，下半屏留给 TerminalView 输入。
        // 默认不渲染（见 Rust present），收到客户端命令后这里才出画面。
        // 置顶保证 GL 可见；如需全屏渲染改成 activity.setContentView(v)。
        int glHeightPx = Math.round(220 * activity.getResources().getDisplayMetrics().density);
        FrameLayout.LayoutParams lp = new FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT, glHeightPx);
        lp.gravity = android.view.Gravity.TOP;
        v.setZOrderOnTop(true);
        android.view.ViewGroup root = activity.findViewById(android.R.id.content);
        if (root instanceof FrameLayout) {
            ((FrameLayout) root).addView(v, lp);
        } else {
            activity.addContentView(v, lp);
        }
        return host;
    }

    /** 可选：把 SurfaceView 放到指定层级；0 表示最底（不遮挡终端），大值表示覆盖。 */
    public void setZOrder(int z) {
        if (z == 0) surfaceView.setZOrderOnTop(false);
        else surfaceView.setZOrderOnTop(true);
    }

    @Override
    public void surfaceCreated(SurfaceHolder holder) {
        Surface s = holder.getSurface();
        int rc = BridgeNative.nativeInit(s, BRIDGE_SOCKET);
        ready = (rc == 0);
        Log.i(TAG, "nativeInit rc=" + rc + " socket=" + BRIDGE_SOCKET);
        if (!ready) return;

        // 帧率交给 eglSwapBuffers / vsync；这里只保活一个回调位，不自己 sleep。
        if (!vsyncScheduled) {
            vsyncScheduled = true;
            Choreographer.getInstance().postFrameCallback(new Choreographer.FrameCallback() {
                @Override public void doFrame(long frameTimeNanos) {
                    if (ready && vsyncScheduled) {
                        Choreographer.getInstance().postFrameCallback(this);
                    } else {
                        vsyncScheduled = false;
                    }
                }
            });
        }
    }

    @Override
    public void surfaceChanged(SurfaceHolder holder, int format, int w, int h) {
        // 尺寸变化由 ANativeWindow / BufferQueue 自行处理。
        // 若要同步 viewport，应发 OP_CALL_EXT(V_I32_I32_I32_I32, SLOT_VIEWPORT, {0,0,w,h})，
        // 不要在这里碰 GL 上下文（eglMakeCurrent 在 Rust 渲染线程）。
    }

    @Override
    public void surfaceDestroyed(SurfaceHolder holder) {
        ready = false;
        vsyncScheduled = false;
        BridgeNative.nativeStop();
    }

    /** Activity.onDestroy 里调用（幂等）。 */
    public void release() {
        if (ready) { BridgeNative.nativeStop(); ready = false; }
        vsyncScheduled = false;
    }

    public boolean isReady() { return ready; }
}
