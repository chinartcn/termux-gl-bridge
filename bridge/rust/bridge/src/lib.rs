//! JNI 入口：Java 只传 Surface + socket 路径，一次初始化，之后不再碰 GL。
//!
//! 为避开 ndk crate 各版本 `NativeWindow::from_surface` 签名差异，
//! 这里直接链接 libandroid.so 的 ANativeWindow_fromSurface/release。

pub mod protocol;
pub mod gl_api;
pub mod egl;
pub mod socket;
pub mod render;

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use jni::{JNIEnv, objects::{JClass, JObject, JString}, sys::jint};

#[link(name = "android")]
extern "C" {
    fn ANativeWindow_fromSurface(env: *mut c_void, surface: *mut c_void) -> *mut c_void;
    fn ANativeWindow_release(win: *mut c_void);
}

/// RAII 包装，Drop 自动 ANativeWindow_release。
pub struct NativeWindowGuard { pub ptr: *mut c_void }
unsafe impl Send for NativeWindowGuard {}
impl Drop for NativeWindowGuard {
    fn drop(&mut self) {
        if !self.ptr.is_null() { unsafe { ANativeWindow_release(self.ptr) }; }
    }
}

static RUNNING: AtomicBool = AtomicBool::new(false);
static SOCK_FD: AtomicI32 = AtomicI32::new(-1);

/// Java: `com.termux.bridge.BridgeNative.nativeInit(Surface, String) : int`
/// 返回 0 成功；<0 失败（错误细节看 logcat，tag: termux-gl-bridge）。
#[no_mangle]
pub extern "system" fn Java_com_termux_bridge_BridgeNative_nativeInit<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    surface: JObject<'local>,
    socket_path: JString<'local>,
) -> jint {
    if RUNNING.load(Ordering::Acquire) { return -1; }

    let jstr = match env.get_string(&socket_path) {
        Ok(j) => j,
        Err(e) => { log::error!("get_string failed: {e:?}"); return -2; }
    };
    // jni 0.21: JavaStr 实现 Deref<Target=CStr>，to_str() 走自动 deref
    let path = match jstr.to_str() {
        Ok(s) => s.to_string(),
        Err(e) => { log::error!("socket path not utf8: {e}"); return -2; }
    };

    let win = unsafe {
        ANativeWindow_fromSurface(
            env.get_raw() as *mut c_void,
            surface.as_raw() as *mut c_void,
        )
    };
    if win.is_null() { log::error!("ANativeWindow_fromSurface returned null"); return -3; }

    let sock = match socket::BridgeSocket::bind(&path) {
        Ok(s) => s,
        Err(e) => {
            log::error!("bind bridge socket {path}: {e}");
            unsafe { ANativeWindow_release(win) };
            return -4;
        }
    };
    let fd = sock.as_raw_fd();
    SOCK_FD.store(fd, Ordering::Release);
    RUNNING.store(true, Ordering::Release);

    let guard = NativeWindowGuard { ptr: win };
    std::thread::spawn(move || {
        android_logger::init_once(
            android_logger::Config::default()
                .with_tag("termux-gl-bridge")
                .with_max_level(log::LevelFilter::Debug),
        );
        if let Err(e) = render::run(sock, guard) {
            log::error!("render loop exited: {e}");
        }
        RUNNING.store(false, Ordering::Release);
    });
    0
}

/// Java 在 surfaceDestroyed 里调用：停线程、释放 EGL/Window/socket。
#[no_mangle]
pub extern "system" fn Java_com_termux_bridge_BridgeNative_nativeStop<'local>(
    _env: JNIEnv<'local>, _class: JClass<'local>,
) -> jint {
    RUNNING.store(false, Ordering::Release);
    let fd = SOCK_FD.swap(-1, Ordering::AcqRel);
    // 渲染循环每帧 poll(...,0) 并检查 RUNNING，下一帧即退出并 Drop EglCtx。
    // 不 close listen fd：交给 BridgeSocket::drop 统一 close + unlink，避免竞态。
    let _ = fd;
    0
}
