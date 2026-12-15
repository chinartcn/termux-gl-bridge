//! EGL 窗口上下文：Java Surface → ANativeWindow* → EGLSurface → eglMakeCurrent。
//! EGL 自身函数由 khronos-egl 从 libEGL.so(.1) 动态加载，不再手写 FFI + 链接 -lEGL。
//! 所有 GL 调用都发生在创建本结构的那个线程（TLS 亲和）。

use std::ffi::c_void;
use std::sync::Arc;

use khronos_egl as egl;

/// 动态加载的 libEGL 实例。它既做 EGL 调用，又是 GL 函数 loader 的唯一来源。
pub type EglLib = egl::DynamicInstance<egl::EGL1_5>;

/// 内部持有 khronos-egl 的句柄类型；raw 指针仅供外部兼容读取。
struct Handles {
    dpy: egl::Display,
    sfc: egl::Surface,
    ctx: egl::Context,
}

pub struct EglCtx {
    /// 原始的 EGLDisplay/EGLSurface/EGLContext（裸指针，保持旧接口形状）。
    pub dpy: *mut c_void,
    pub sfc: *mut c_void,
    pub ctx: *mut c_void,
    /// 保活 libEGL，并向 Resolver / glow 共享同一个 get_proc_address。
    lib: Arc<EglLib>,
    handles: Handles,
    /// NativeWindowGuard 的 Drop 会调用 ANativeWindow_release
    pub win: crate::NativeWindowGuard,
    es_version: u32,
}

impl EglCtx {
    /// 必须在渲染线程调用。win_ptr 来自 ANativeWindow_fromSurface 的裸指针。
    /// ES3 属性优先，失败回落 ES2；DEPTH/ALPHA 不硬要，由驱动自行选配。
    pub fn init(win_ptr: *mut c_void, win: crate::NativeWindowGuard) -> anyhow::Result<Self> {
        // EGL 自身函数从 libEGL.so(.1) 动态加载（load_required 会依次尝试两个 soname）。
        let lib: Arc<EglLib> =
            Arc::new(unsafe { egl::DynamicInstance::<egl::EGL1_5>::load_required()? });

        let dpy = unsafe { lib.get_display(egl::DEFAULT_DISPLAY) }
            .ok_or_else(|| anyhow::anyhow!("eglGetDisplay(EGL_DEFAULT_DISPLAY) returned null"))?;
        let (major, minor) = lib.initialize(dpy)
            .map_err(|e| anyhow::anyhow!("eglInitialize failed: {e:?}"))?;
        log::info!("EGL {major}.{minor}");

        let (_cfg, sfc, ctx, es_ver) = Self::create_for(&lib, dpy, win_ptr, 3)
            .or_else(|e| {
                log::warn!("ES3 context failed ({e}), falling back to ES2");
                Self::create_for(&lib, dpy, win_ptr, 2)
            })?;

        lib.make_current(dpy, Some(sfc), Some(sfc), Some(ctx))
            .map_err(|e| anyhow::anyhow!("eglMakeCurrent failed: {e:?}"))?;

        // 触发一次驱动字符串查询（AOSP Loader 首次使用可能有 warm-up 开销，放在这里而非第一帧）。
        if let Ok(vendor) = lib.query_string(Some(dpy), egl::VENDOR) {
            log::info!("EGL vendor: {}", vendor.to_string_lossy());
        }

        Ok(Self {
            dpy: dpy.as_ptr(),
            sfc: sfc.as_ptr(),
            ctx: ctx.as_ptr(),
            lib,
            handles: Handles { dpy, sfc, ctx },
            win,
            es_version: es_ver,
        })
    }

    /// 返回与 EglCtx 共生的 libEGL 实例（Arc 克隆），供 Resolver 共享 loader。
    pub fn lib(&self) -> Arc<EglLib> { Arc::clone(&self.lib) }

    fn create_for(
        lib: &EglLib,
        dpy: egl::Display,
        win_ptr: *mut c_void,
        ver: egl::Int,
    ) -> anyhow::Result<(egl::Config, egl::Surface, egl::Context, u32)> {
        let renderable = if ver == 3 { egl::OPENGL_ES3_BIT } else { egl::OPENGL_ES2_BIT };
        // DEPTH / ALPHA 不列入属性：不再硬性要求 24/8，低端设备也能拿到 config。
        let attrs = [
            egl::SURFACE_TYPE, egl::WINDOW_BIT,
            egl::RENDERABLE_TYPE, renderable,
            egl::RED_SIZE, 8, egl::GREEN_SIZE, 8, egl::BLUE_SIZE, 8,
            egl::NONE,
        ];
        let cfg = lib.choose_first_config(dpy, &attrs)
            .map_err(|e| anyhow::anyhow!("eglChooseConfig(ES{ver}) failed: {e:?}"))?
            .ok_or_else(|| anyhow::anyhow!("no matching EGLConfig for ES{ver}"))?;

        let sfc = unsafe {
            lib.create_window_surface(dpy, cfg, win_ptr as egl::NativeWindowType, None)
                .map_err(|e| anyhow::anyhow!("eglCreateWindowSurface failed: {e:?}"))?
        };
        let ctx_attrs = [egl::CONTEXT_CLIENT_VERSION, ver, egl::NONE];
        let ctx = lib.create_context(dpy, cfg, None, &ctx_attrs).map_err(|e| {
            let _ = lib.destroy_surface(dpy, sfc);
            anyhow::anyhow!("eglCreateContext(ES{ver}) failed: {e:?}")
        })?;
        Ok((cfg, sfc, ctx, ver as u32))
    }

    #[inline] pub fn es_version(&self) -> u32 { self.es_version }
    #[inline] pub fn swap(&self) -> bool {
        self.lib.swap_buffers(self.handles.dpy, self.handles.sfc).is_ok()
    }

    pub fn shutdown(&mut self) {
        let h = &self.handles;
        let _ = self.lib.make_current(h.dpy, None, None, None);
        let _ = self.lib.destroy_surface(h.dpy, h.sfc);
        let _ = self.lib.destroy_context(h.dpy, h.ctx);
        let _ = self.lib.terminate(h.dpy);
    }
}

impl Drop for EglCtx {
    fn drop(&mut self) {
        self.shutdown();
        // self.win 的 Drop 会调用 ANativeWindow_release
    }
}
