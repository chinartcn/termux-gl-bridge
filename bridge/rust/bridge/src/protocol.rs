//! 线协议：帧头、opcode、签名族、参数块。
//! 与 cpp/include/bridge_frame.h 严格对应（生成物 + static_assert 校验）。

use std::mem::size_of;

pub const FRAME_MAGIC: u16 = 0x4252; // 'BR'
pub const FRAME_VER: u16 = 1;
pub const HEADER_SIZE: usize = 20;
pub const MAX_PAYLOAD: usize = 4096;

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct FrameHeader {
    pub magic: u16,
    pub ver: u16,
    pub len: u32,   // payload 字节数，不含头
    pub opcode: u16,
    pub sig: u16,   // Sig 枚举值
    pub slot: u32,  // 全局 slot（静态段 + 动态段共享空间）
    pub seq: u32,
}
const _: () = assert!(size_of::<FrameHeader>() == HEADER_SIZE);

impl FrameHeader {
    pub fn new(opcode: u16, sig: Sig, slot: u32, seq: u32, len: usize) -> Self {
        Self {
            magic: FRAME_MAGIC,
            ver: FRAME_VER,
            len: len as u32,
            opcode,
            sig: sig as u16,
            slot,
            seq,
        }
    }

    /// 显式小端解码，不依赖 repr(C) 的内存布局运气。
    pub fn from_bytes(b: &[u8]) -> Option<Self> {
        if b.len() < HEADER_SIZE { return None; }
        let u16le = |o: usize| u16::from_le_bytes([b[o], b[o + 1]]);
        let u32le = |o: usize| u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]);
        let h = Self {
            magic: u16le(0), ver: u16le(2), len: u32le(4),
            opcode: u16le(8), sig: u16le(10), slot: u32le(12), seq: u32le(16),
        };
        if h.magic != FRAME_MAGIC || h.ver != FRAME_VER { return None; }
        if h.len as usize > MAX_PAYLOAD { return None; }
        Some(h)
    }

    pub fn to_bytes(&self) -> [u8; HEADER_SIZE] {
        let mut b = [0u8; HEADER_SIZE];
        b[0..2].copy_from_slice(&self.magic.to_le_bytes());
        b[2..4].copy_from_slice(&self.ver.to_le_bytes());
        b[4..8].copy_from_slice(&self.len.to_le_bytes());
        b[8..10].copy_from_slice(&self.opcode.to_le_bytes());
        b[10..12].copy_from_slice(&self.sig.to_le_bytes());
        b[12..16].copy_from_slice(&self.slot.to_le_bytes());
        b[16..20].copy_from_slice(&self.seq.to_le_bytes());
        b
    }
}

// ---- opcode ---------------------------------------------------------------

pub const OP_CALL_EXT: u16 = 0x0100;
pub const OP_BATCH: u16 = 0x0101;
pub const OP_GET_CAPS: u16 = 0xFF00;
pub const OP_CAPS: u16 = 0xFF01;
pub const OP_QUERY_EXTENSIONS: u16 = 0xFF02;
pub const OP_EXTENSIONS: u16 = 0xFF03;
pub const OP_REGISTER_EXT: u16 = 0xFF04;
pub const OP_REGISTERED: u16 = 0xFF05;
pub const OP_REPLY: u16 = 0xFF06;

// ---- 签名族 ---------------------------------------------------------------
// 按签名分族，每族一张 Vec<Option<RawFn>>。族不够就加新族，
// 并同步 SIG_COUNT、from_u16、gen_gl_table.py 生成的 C/ctypes 头。

#[repr(u16)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sig {
    V_U32                        = 1, // void (u32)
    V_U32_U32                    = 2, // void (u32, u32)
    V_U32_I32                    = 3, // void (u32, i32)
    V_I32_I32_I32                = 4, // void (i32, i32, i32)
    R_U32_V                      = 5, // u32  ()
    PTR_U32_U32                  = 6, // void*(u32, u32)
    V_F32_F32_F32_F32            = 7, // void (f32, f32, f32, f32)
    V_U32_U32_I32_I32_U32_U32    = 8, // 预留：glDrawElements 家族（需扩 Args）
    V_I32_I32_I32_I32            = 9, // void (i32,i32,i32,i32)  glViewport
}
pub const SIG_COUNT: usize = 9;

impl Sig {
    /// 显式 match，避免 transmute 在枚举布局变化时的 UB 风险。
    pub fn from_u16(v: u16) -> Option<Self> {
        Some(match v {
            1 => Sig::V_U32,
            2 => Sig::V_U32_U32,
            3 => Sig::V_U32_I32,
            4 => Sig::V_I32_I32_I32,
            5 => Sig::R_U32_V,
            6 => Sig::PTR_U32_U32,
            7 => Sig::V_F32_F32_F32_F32,
            8 => Sig::V_U32_U32_I32_I32_U32_U32,
            9 => Sig::V_I32_I32_I32_I32,
            _ => return None,
        })
    }
}

// ---- 参数与应答 -----------------------------------------------------------

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Args { pub a: [u32; 4] }
const _: () = assert!(size_of::<Args>() == 16);

impl Args {
    pub fn from_bytes(b: &[u8]) -> Option<Self> {
        if b.len() < 16 { return None; }
        let mut a = [0u32; 4];
        for i in 0..4 {
            a[i] = u32::from_le_bytes(b[i * 4..i * 4 + 4].try_into().ok()?);
        }
        Some(Self { a })
    }
    pub fn to_bytes(&self) -> [u8; 16] {
        let mut b = [0u8; 16];
        for i in 0..4 { b[i * 4..i * 4 + 4].copy_from_slice(&self.a[i].to_le_bytes()); }
        b
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Caps {
    pub static_base: u32,
    pub table_rev: u32,   // ★ 与 C++ 头 GL_TABLE_REV 比对，防止头/表漂移
    pub gl_version: u32,  // 例如 0x0003_0002 表示 ES 3.2
    pub dyn_count: u32,
}
const _: () = assert!(size_of::<Caps>() == 16);

impl Caps {
    pub fn to_bytes(&self) -> [u8; 16] {
        let mut b = [0u8; 16];
        b[0..4].copy_from_slice(&self.static_base.to_le_bytes());
        b[4..8].copy_from_slice(&self.table_rev.to_le_bytes());
        b[8..12].copy_from_slice(&self.gl_version.to_le_bytes());
        b[12..16].copy_from_slice(&self.dyn_count.to_le_bytes());
        b
    }
}

pub enum Reply {
    U32(u32),
    Ptr(u64),
    None,
}

/// OP_BATCH 每条调用项：24 字节
/// [u16 sig][u16 pad][u32 slot][Args 16B]
pub const BATCH_ITEM_SIZE: usize = 24;

// ---- 生成物（由 tools/gen_gl_table.py 写出，单一真源） ----
pub mod table_rev {
    include!("gl_table_rev.rs");
}
pub mod slots {
    include!("gl_slots.rs");
}
