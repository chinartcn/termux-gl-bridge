//! AF_UNIX SOCK_SEQPACKET 服务端：一条消息 = 一帧。
//! 头与 payload 必须用 sendmsg 的 iovec[2] 一次发出，拆两次 send 会变两帧。

use std::ffi::c_char;
use std::os::unix::io::RawFd;
use libc::{self, c_void, iovec, msghdr, sockaddr_un, AF_UNIX,
           MSG_TRUNC, SOCK_CLOEXEC, SOCK_NONBLOCK, SOCK_SEQPACKET};
use crate::protocol::{FrameHeader, HEADER_SIZE, MAX_PAYLOAD};

pub struct BridgeSocket {
    fd: RawFd,
    path: String,
}

impl BridgeSocket {
    pub fn bind(path: &str) -> anyhow::Result<Self> {
        // sun_path 上限 108 字节（含结尾 NUL）
        let pb = path.as_bytes();
        if pb.len() >= 108 { anyhow::bail!("socket path too long (max 107): {path}"); }
        unsafe { libc::unlink(path.as_ptr() as *const c_char) };

        let fd = unsafe { libc::socket(AF_UNIX, SOCK_SEQPACKET | SOCK_CLOEXEC, 0) };
        if fd < 0 { anyhow::bail!("socket: {}", std::io::Error::last_os_error()); }

        let mut addr: sockaddr_un = unsafe { std::mem::zeroed() };
        addr.sun_family = AF_UNIX as u16;
        for (i, &b) in pb.iter().enumerate() { addr.sun_path[i] = b as c_char; }
        // 用 libc::socklen_t 而非 u32：64 位 Android 上是 u32，32 位（armeabi-v7a）上是 i32。
        // 硬编码 u32 会在 32 位编译时类型不匹配（E0308）。
        let addrlen = (std::mem::offset_of!(sockaddr_un, sun_path) + pb.len() + 1) as libc::socklen_t;
        let r = unsafe { libc::bind(fd, &addr as *const _ as *const libc::sockaddr, addrlen) };
        if r < 0 {
            unsafe { libc::close(fd) };
            anyhow::bail!("bind({path}): {}", std::io::Error::last_os_error());
        }
        if unsafe { libc::listen(fd, 16) } < 0 {
            unsafe { libc::close(fd) };
            anyhow::bail!("listen: {}", std::io::Error::last_os_error());
        }
        // 私有目录由 app 保证 0700；这里不额外 chmod，避免误开权限
        Ok(Self { fd, path: path.to_string() })
    }

    pub fn as_raw_fd(&self) -> RawFd { self.fd }

    /// 非阻塞接受一个客户端；EAGAIN/EWOULDBLOCK 返回 None（不是错误）。
    pub fn accept(&self) -> Option<RawFd> {
        let c = unsafe {
            libc::accept4(self.fd, std::ptr::null_mut(), std::ptr::null_mut(),
                          SOCK_CLOEXEC | SOCK_NONBLOCK)
        };
        if c < 0 { None } else { Some(c) }
    }
}

impl Drop for BridgeSocket {
    fn drop(&mut self) {
        unsafe {
            libc::close(self.fd);
            libc::unlink(self.path.as_ptr() as *const c_char);
        }
    }
}

/// 收一帧：返回 (头, payload 长度)。payload 写入 out[..]。
pub fn recv_frame(fd: RawFd, out: &mut [u8; MAX_PAYLOAD]) -> Option<(FrameHeader, usize)> {
    let mut hdr = [0u8; HEADER_SIZE];
    let mut iov = [
        iovec { iov_base: hdr.as_mut_ptr() as *mut c_void, iov_len: HEADER_SIZE },
        iovec { iov_base: out.as_mut_ptr() as *mut c_void, iov_len: MAX_PAYLOAD },
    ];
    let mut msg: msghdr = unsafe { std::mem::zeroed() };
    msg.msg_iov = iov.as_mut_ptr();
    msg.msg_iovlen = 2;
    let n = unsafe { libc::recvmsg(fd, &mut msg, 0) };
    if n <= 0 { return None; }
    if (msg.msg_flags & MSG_TRUNC) != 0 { return None; } // 超长帧直接丢
    let h = FrameHeader::from_bytes(&hdr)?;
    let total = n as usize;
    if total < HEADER_SIZE { return None; }
    let plen = total - HEADER_SIZE;
    if plen != h.len as usize { return None; }
    Some((h, plen))
}

/// 发一帧：头 + payload 一次 sendmsg。
pub fn send_frame(fd: RawFd, h: &FrameHeader, payload: &[u8]) -> std::io::Result<()> {
    let mut hdr_buf = h.to_bytes();
    let mut iov = [
        iovec { iov_base: hdr_buf.as_mut_ptr() as *mut c_void, iov_len: HEADER_SIZE },
        iovec { iov_base: payload.as_ptr() as *mut c_void, iov_len: payload.len() },
    ];
    let mut msg: msghdr = unsafe { std::mem::zeroed() };
    msg.msg_iov = iov.as_mut_ptr();
    msg.msg_iovlen = if payload.is_empty() { 1 } else { 2 };
    let n = unsafe { libc::sendmsg(fd, &msg, 0) };
    if n < 0 { return Err(std::io::Error::last_os_error()); }
    Ok(())
}

#[derive(PartialEq, Eq)]
pub enum PollState { Data, Hup, Idle }

/// 非阻塞探测：渲染循环用 poll(..., 0) 先 drain，永不让渲染线程等事件
pub fn poll_state(fd: RawFd) -> PollState {
    let mut p = libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
    let r = unsafe { libc::poll(&mut p, 1, 0) };
    if r <= 0 { return PollState::Idle; }
    if (p.revents & libc::POLLIN) != 0 { return PollState::Data; }
    if (p.revents & (libc::POLLHUP | libc::POLLERR | libc::POLLNVAL)) != 0 {
        return PollState::Hup;
    }
    PollState::Idle
}
