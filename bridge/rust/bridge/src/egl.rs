//! EGL 窗口上下文：Java Surface → ANativeWindow* → EGLSurface → eglMakeCurrent。
//! 所有 GL 调用都发生在创建本结构的那个线程（TLS 亲和）。

use std::ffi::{c_int, c_void};

pub type EGLDisplay = *mut c_void;
pub type EGLConfig = *mut c_void;
pub type EGLSurface = *mut c_void;
pub type EGLContext = *mut c_void;
pub type EGLint = c_int;
pub type EGLNativeWindowType = *mut c_void; // ANativeWindow*
pub type EGLBoolean = u32;                  // Android egl.h: typedef unsigned int EGLBoolean

pub const EGL_NONE: EGLint = 0x3038;
pub const EGL_SURFACE_TYPE: EGLint = 0x3033;
pub const EGL_WINDOW_BIT: EGLint = 0x0004;
pub const EGL_RENDERABLE_TYPE: EGLint = 0x3040;
pub const EGL_OPENGL_ES2_BIT: EGLint = 0x0004;
pub const EGL_OPENGL_ES3_BIT: EGLint = 0x0040; // EGL_OPENGL_ES3_BIT_KHR
pub const EGL_RED_SIZE: EGLint = 0x3024;
pub const EGL_GREEN_SIZE: EGLint = 0x3023;
pub const EGL_BLUE_SIZE: EGLint = 0x3022;
pub const EGL_ALPHA_SIZE: EGLint = 0x3021;
pub const EGL_DEPTH_SIZE: EGLint = 0x3025;
pub const EGL_CONTEXT_CLIENT_VERSION: EGLint = 0x3098;

#[link(name = "EGL")]
extern "C" {
    fn eglGetDisplay(native: EGLDisplay) -> EGLDisplay;
    fn eglInitialize(dpy: EGLDisplay, major: *mut EGLint, minor: *mut EGLint) -> EGLBoolean;
    fn eglChooseConfig(dpy: EGLDisplay, attrs: *const EGLint,
                       configs: *mut EGLConfig, n: EGLint, out_n: *mut EGLint) -> EGLBoolean;
    fn eglCreateWindowSurface(dpy: EGLDisplay, cfg: EGLConfig,
                              win: EGLNativeWindowType, attrs: *const EGLint) -> EGLSurface;
    fn eglCreateContext(dpy: EGLDisplay, cfg: EGLConfig,
                        share: EGLContext, attrs: *const EGLint) -> EGLContext;
    fn eglMakeCurrent(dpy: EGLDisplay, draw: EGLSurface, read: EGLSurface,
                      ctx: EGLContext) -> EGLBoolean;
    fn eglSwapBuffers(dpy: EGLDisplay, sfc: EGLSurface) -> EGLBoolean;
    fn eglDestroySurface(dpy: EGLDisplay, sfc: EGLSurface) -> EGLBoolean;
    fn eglDestroyContext(dpy: EGLDisplay, ctx: EGLContext) -> EGLBoolean;
    fn eglTerminate(dpy: EGLDisplay) -> EGLBoolean;
    fn eglGetError() -> EGLint;
    fn eglQueryString(dpy: EGLDisplay, name: EGLint) -> *const std::ffi::c_char;
}

pub struct EglCtx {
    pub dpy: EGLDisplay,
    pub sfc: EGLSurface,
    pub ctx: EGLContext,
    /// NativeWindowGuard 的 Drop 会调用 ANativeWindow_release
    pub win: crate::NativeWindowGuard,
    es_version: u32,
}

impl EglCtx {
    /// 必须在渲染线程调用。win_ptr 来自 ANativeWindow_fromSurface 的裸指针。
    /// 先尝试 ES3，失败回落 ES2（低端设备 / 老驱动）。
    pub fn init(win_ptr: EGLNativeWindowType, win: crate::NativeWindowGuard) -> anyhow::Result<Self> {
        unsafe {
            let dpy = eglGetDisplay(std::ptr::null_mut()); // EGL_DEFAULT_DISPLAY
            if dpy.is_null() { anyhow::bail!("eglGetDisplay failed 0x{:x}", eglGetError()); }
            let mut major: EGLint = 0; let mut minor: EGLint = 0;
            if eglInitialize(dpy, &mut major, &mut minor) == 0 {
                anyhow::bail!("eglInitialize failed 0x{:x}", eglGetError());
            }
            log::info!("EGL {major}.{minor}");

            let (_cfg, sfc, ctx, es_ver) = Self::create_for(dpy, win_ptr, 3)
                .or_else(|e| {
                    log::warn!("ES3 context failed ({e}), falling back to ES2");
                    Self::create_for(dpy, win_ptr, 2)
                })?;

            if eglMakeCurrent(dpy, sfc, sfc, ctx) == 0 {
                anyhow::bail!("eglMakeCurrent failed 0x{:x}", eglGetError());
            }
            // 触发一次驱动符号加载（AOSP Loader::initialize_api 在首次使用时可能
            // 有 warm-up 开销；放在这里而不是第一帧）
            let vendor = eglQueryString(dpy, 0x3053 /* EGL_VENDOR */);
            if !vendor.is_null() {
                log::info!("EGL vendor: {}", std::ffi::CStr::from_ptr(vendor).to_string_lossy());
            }
            Ok(Self { dpy, sfc, ctx, win, es_version: es_ver })
        }
    }

    unsafe fn create_for(dpy: EGLDisplay, win_ptr: EGLNativeWindowType, ver: EGLint)
        -> anyhow::Result<(EGLConfig, EGLSurface, EGLContext, u32)>
    {
        let renderable = if ver == 3 { EGL_OPENGL_ES3_BIT } else { EGL_OPENGL_ES2_BIT };
        let attrs = [
            EGL_SURFACE_TYPE, EGL_WINDOW_BIT,
            EGL_RENDERABLE_TYPE, renderable,
            EGL_RED_SIZE, 8, EGL_GREEN_SIZE, 8, EGL_BLUE_SIZE, 8,
            EGL_ALPHA_SIZE, 8, EGL_DEPTH_SIZE, 24,
            EGL_NONE,
        ];
        let mut cfg: EGLConfig = std::ptr::null_mut();
        let mut n: EGLint = 0;
        if eglChooseConfig(dpy, attrs.as_ptr(), &mut cfg, 1, &mut n) == 0 || n == 0 {
            anyhow::bail!("eglChooseConfig(ES{ver}) failed 0x{:x}", eglGetError());
        }
        let sfc = eglCreateWindowSurface(dpy, cfg, win_ptr, std::ptr::null());
        if sfc.is_null() { anyhow::bail!("eglCreateWindowSurface failed 0x{:x}", eglGetError()); }
        let ctx_attrs = [EGL_CONTEXT_CLIENT_VERSION, ver, EGL_NONE];
        let ctx = eglCreateContext(dpy, cfg, std::ptr::null_mut(), ctx_attrs.as_ptr());
        if ctx.is_null() {
            eglDestroySurface(dpy, sfc);
            anyhow::bail!("eglCreateContext(ES{ver}) failed 0x{:x}", eglGetError());
        }
        Ok((cfg, sfc, ctx, ver as u32))
    }

    #[inline] pub fn es_version(&self) -> u32 { self.es_version }
    #[inline] pub fn swap(&self) -> bool { unsafe { eglSwapBuffers(self.dpy, self.sfc) != 0 } }

    pub fn shutdown(&mut self) {
        unsafe {
            eglMakeCurrent(self.dpy, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut());
            eglDestroySurface(self.dpy, self.sfc);
            eglDestroyContext(self.dpy, self.ctx);
            eglTerminate(self.dpy);
        }
    }
}

impl Drop for EglCtx {
    fn drop(&mut self) {
        self.shutdown();
        // self.win 的 Drop 会调用 ANativeWindow_release
    }
}
