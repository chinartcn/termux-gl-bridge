//! 渲染线程：EGL 上下文 + GL 函数表 + 命令分派 + 呈现。
//! 注册、CALL_EXT、BATCH、gl* 全部发生在本线程（eglMakeCurrent 的 TLS 亲和要求）。

use std::ffi::c_char;
use std::os::unix::io::RawFd;
use std::sync::atomic::Ordering;

use crate::{egl::EglCtx, gl_api, protocol, socket, NativeWindowGuard};
use crate::socket::BridgeSocket;
use protocol::{
    Args, Caps, FrameHeader, Reply, Sig,
    OP_BATCH, OP_CALL_EXT, OP_CAPS, OP_EXTENSIONS, OP_GET_CAPS,
    OP_QUERY_EXTENSIONS, OP_REGISTER_EXT, OP_REGISTERED, OP_REPLY,
    BATCH_ITEM_SIZE, MAX_PAYLOAD,
};

const GL_COLOR_BUFFER_BIT: u32 = 0x0000_4000;
const GL_EXTENSIONS: u32 = 0x1F03;
const GL_VERSION: u32 = 0x1F02;

struct Bridge {
    egl: EglCtx,
    resolver: gl_api::Resolver,
    api: gl_api::GlApi,
    reg: gl_api::ExtRegistry,
    gl_version: u32,
}

impl Bridge {
    fn new(sock: &BridgeSocket, win: NativeWindowGuard) -> anyhow::Result<Self> {
        let win_ptr = win.ptr;
        let egl = EglCtx::init(win_ptr, win)?;          // ★ eglMakeCurrent 在本线程
        let resolver = gl_api::Resolver::new()?;        // eglGetProcAddress 从 libEGL.so
        let api = gl_api::build_api(&resolver);         // A：静态段批量解析
        let reg = gl_api::ExtRegistry::default();       // B：动态段常驻，不随连接销毁
        let gl_version = query_gl_version(&resolver);
        log::info!(
            "bridge ready: static_base={} table_rev=0x{:08x} gl=0x{:08x} es={} sock={}",
            gl_api::STATIC_BASE, protocol::table_rev::GL_TABLE_REV,
            gl_version, egl.es_version(), sock.as_raw_fd()
        );
        Ok(Self { egl, resolver, api, reg, gl_version })
    }

    /// 处理一帧，返回 (应答 opcode, payload)（None 表示无需应答）。
    fn handle(&mut self, h: &FrameHeader, payload: &[u8]) -> Option<(u16, Vec<u8>)> {
        match h.opcode {
            OP_GET_CAPS => {
                let c = Caps {
                    static_base: gl_api::STATIC_BASE,
                    table_rev: protocol::table_rev::GL_TABLE_REV,
                    gl_version: self.gl_version,
                    dyn_count: self.api.len() as u32 - gl_api::STATIC_BASE,
                };
                Some((OP_CAPS, c.to_bytes().to_vec()))
            }
            OP_QUERY_EXTENSIONS => {
                let s = query_gl_string(&self.resolver, GL_EXTENSIONS);
                Some((OP_EXTENSIONS, s.into_bytes()))
            }
            OP_REGISTER_EXT => {
                // 签名族以 payload 前 2 字节为准（帧头 sig 仅作回显）
                let slot = gl_api::parse_register_name(payload)
                    .and_then(|(name, sig)| {
                        gl_api::register_ext(&self.resolver, &mut self.api, &mut self.reg, sig, name)
                    });
                let mut out = Vec::with_capacity(5);
                match slot {
                    Some(s) => { out.push(1u8); out.extend_from_slice(&s.to_le_bytes()); }
                    None    => { out.push(0u8); out.extend_from_slice(&u32::MAX.to_le_bytes()); }
                }
                Some((OP_REGISTERED, out))
            }
            OP_CALL_EXT => {
                let Some(args) = Args::from_bytes(payload) else {
                    log::warn!("CALL_EXT short payload: {} bytes", payload.len());
                    return None;
                };
                let Some(sig) = Sig::from_u16(h.sig) else {
                    log::warn!("CALL_EXT unknown sig {}", h.sig);
                    return None;
                };
                match gl_api::call(&self.api, sig, h.slot, &args) {
                    Reply::U32(v) => Some((OP_REPLY, v.to_le_bytes().to_vec())),
                    Reply::Ptr(v) => Some((OP_REPLY, v.to_le_bytes().to_vec())),
                    Reply::None => None,
                }
            }
            OP_BATCH => {
                // payload = N × 24B：[u16 sig][u16 pad][u32 slot][Args 16B]
                // 一次 handle 内连续执行完，中途不 poll 别的 fd → 对其它客户端原子
                if payload.len() % BATCH_ITEM_SIZE != 0 {
                    log::warn!("OP_BATCH malformed payload: {} bytes", payload.len());
                    return None;
                }
                for chunk in payload.chunks_exact(BATCH_ITEM_SIZE) {
                    let Some(sig) = Sig::from_u16(u16::from_le_bytes([chunk[0], chunk[1]])) else {
                        log::warn!("batch: bad sig");
                        continue;
                    };
                    let slot = u32::from_le_bytes(chunk[4..8].try_into().unwrap());
                    let Some(args) = Args::from_bytes(&chunk[8..24]) else { continue; };
                    match gl_api::call(&self.api, sig, slot, &args) {
                        Reply::U32(_) | Reply::Ptr(_) => {
                            // batch 不支持带返回值的调用；需要结果请单独 CALL_EXT
                            log::warn!("batch ignored return value: sig={:?} slot={}", sig, slot);
                        }
                        Reply::None => {}
                    }
                }
                None
            }
            other => { log::warn!("unknown opcode 0x{other:04x}"); None }
        }
    }

    /// 默认呈现：清屏；颜色由客户端通过 SLOT_CLEAR_COLOR 设置后保持为 GL 状态。
    fn present(&self) {
        let clear = Args { a: [GL_COLOR_BUFFER_BIT, 0, 0, 0] };
        let _ = gl_api::call(&self.api, Sig::V_U32, protocol::slots::SLOT_CLEAR, &clear);
        self.egl.swap();
    }
}

/// 单 GL 线程主循环：poll(listen + 所有 client, timeout=0) → 全量 drain → present。
pub fn run(sock: BridgeSocket, win: NativeWindowGuard) -> anyhow::Result<()> {
    let mut bridge = Bridge::new(&sock, win)?;
    let mut clients: Vec<RawFd> = Vec::new();
    let mut payload = [0u8; MAX_PAYLOAD];

    while crate::RUNNING.load(Ordering::Acquire) {
        // ① 一次性 poll 监听 fd + 所有 client fd，timeout=0 → 渲染线程永不被阻塞。
        // ★ 只把「本轮开始时已存在」的 client 放进 pfds。新 accept 的连接若也进 pfds，
        //   就会与下面按 pfds[i+1] 取 revents 的循环错位而越界（panic=abort 直接杀进程）。
        //   新连接放到下一轮再 poll 即可（fd 非阻塞，不会丢数据）。
        let n_polled = clients.len();
        let mut pfds: Vec<libc::pollfd> = Vec::with_capacity(1 + n_polled);
        pfds.push(libc::pollfd { fd: sock.as_raw_fd(), events: libc::POLLIN, revents: 0 });
        for &c in &clients[..n_polled] {
            pfds.push(libc::pollfd { fd: c, events: libc::POLLIN, revents: 0 });
        }
        unsafe { libc::poll(pfds.as_mut_ptr(), pfds.len() as libc::nfds_t, 0) };

        // ② 接受本轮所有新连接（accept 非阻塞，None 即 EAGAIN）
        while let Some(c) = sock.accept() {
            log::info!("client connected fd={c}");
            clients.push(c);
        }

        // ③ drain 本轮 poll 过的客户端命令 —— 全部在本 GL 线程执行（TLS 亲和不变）。
        //    只遍历前 n_polled 个，与 pfds[1..] 一一对应；新连接下一轮处理。
        let mut dead: Vec<RawFd> = Vec::new();
        for (i, &c) in clients.iter().take(n_polled).enumerate() {
            let rev = pfds[i + 1].revents;
            if rev & (libc::POLLHUP | libc::POLLERR | libc::POLLNVAL) != 0 {
                dead.push(c);
                continue;
            }
            if rev & libc::POLLIN == 0 { continue; }
            loop {
                let Some((h, plen)) = socket::recv_frame(c, &mut payload) else { break; };
                if let Some((op, out)) = bridge.handle(&h, &payload[..plen]) {
                    // 应答回到收到请求的那个 fd；seq 只需本连接内唯一
                    let rh = FrameHeader::new(
                        op,
                        Sig::from_u16(h.sig).unwrap_or(Sig::V_U32),
                        h.slot, h.seq, out.len(),
                    );
                    if let Err(e) = socket::send_frame(c, &rh, &out) {
                        log::warn!("reply failed on fd={c}: {e}");
                    }
                }
            }
        }
        if !dead.is_empty() {
            for &c in &dead {
                log::info!("client disconnected fd={c}");
                unsafe { libc::close(c) };
            }
            clients.retain(|c| !dead.contains(c));
        }

        // ④ 无论有没有客户端都呈现，帧率交给 eglSwapBuffers / vsync
        bridge.present();
    }

    for c in clients { unsafe { libc::close(c) }; }
    Ok(())
}

// ---- GL 字符串查询（用 eglGetProcAddress 解析核心入口，避免链接期版本差异） ----

type GlGetString = unsafe extern "C" fn(u32) -> *const c_char;

fn gl_get_string(r: &gl_api::Resolver) -> Option<GlGetString> {
    let raw = r.resolve("glGetString")?;
    Some(unsafe { std::mem::transmute::<gl_api::RawFn, GlGetString>(raw) })
}

fn query_gl_string(r: &gl_api::Resolver, what: u32) -> String {
    let Some(f) = gl_get_string(r) else { return String::new(); };
    unsafe {
        let p = f(what);
        if p.is_null() { return String::new(); }
        std::ffi::CStr::from_ptr(p).to_string_lossy().into_owned()
    }
}

fn query_gl_version(r: &gl_api::Resolver) -> u32 {
    // 例："OpenGL ES 3.2 ..." → 0x0003_0002
    let s = query_gl_string(r, GL_VERSION);
    let mut it = s.split_whitespace();
    while let Some(w) = it.next() {
        if w == "ES" {
            if let Some(v) = it.next() {
                let mut p = v.split('.');
                let a = p.next().and_then(|x| x.parse::<u32>().ok()).unwrap_or(0);
                let b = p.next().and_then(|x| x.parse::<u32>().ok()).unwrap_or(0);
                return (a << 16) | b;
            }
        }
    }
    0
}
