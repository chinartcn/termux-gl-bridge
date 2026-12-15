//! GL 函数表：静态段（A）+ 动态段（B）共用一张全局 slot 表。
//! tools/gen_gl_table.py 解析本文件的 GL_TABLE 生成 C++/C 头与 Rust 常量。

use std::collections::HashMap;
use std::ffi::{c_char, c_void, CString};
use libloading::{Library, Symbol};

use crate::protocol::{Args, Reply, Sig, SIG_COUNT};

/// 不透明函数句柄：eglGetProcAddress 返回的是 TLS 跳转桩地址，
/// 只存储，从不以这个签名调用；调用前按 Sig transmute 成真签名。
pub type RawFn = unsafe extern "C" fn();

pub struct GlApi {
    /// tables[sig as usize - 1][全局 slot] —— 所有族等长且同步增长
    pub tables: [Vec<Option<RawFn>>; SIG_COUNT],
}

impl GlApi {
    pub fn new() -> Self {
        let n = GL_TABLE.len();
        Self { tables: std::array::from_fn(|_| vec![None; n]) }
    }
    pub fn len(&self) -> usize { self.tables[0].len() }
    pub fn tab(&mut self, sig: Sig) -> &mut Vec<Option<RawFn>> {
        &mut self.tables[sig as usize - 1]
    }
    pub fn get(&self, sig: Sig, slot: u32) -> Option<RawFn> {
        self.tables[sig as usize - 1].get(slot as usize).copied().flatten()
    }
}

/// ★ 单一真源：名字 + 签名族，顺序就是静态段 slot。
/// 加一个入口 = 这里加一行 + 重跑 tools/gen_gl_table.py + 两边同步部署。
/// 名字写「无后缀」形式，Resolver 会自动尝试 OES/EXT/ARB。
pub const GL_TABLE: &[(&str, Sig)] = &[
    ("glClearColor",          Sig::V_F32_F32_F32_F32), // 0
    ("glClear",               Sig::V_U32),              // 1
    ("glActiveTexture",       Sig::V_U32),              // 2
    ("glBindTexture",         Sig::V_U32_U32),          // 3
    ("glUniform1i",           Sig::V_U32_I32),          // 4
    ("glUseProgram",          Sig::V_U32),              // 5
    ("glBindBuffer",          Sig::V_U32_U32),          // 6
    ("glDrawArrays",          Sig::V_I32_I32_I32),      // 7
    ("glGetError",            Sig::R_U32_V),            // 8
    ("glGenVertexArrays",     Sig::V_U32_U32),          // 9  ES3 核心；ES2 走 OES 后缀
    ("glBindVertexArray",     Sig::V_U32),              // 10
    ("glMapBuffer",           Sig::PTR_U32_U32),        // 11 常见为 OES/EXT
    ("glEnable",              Sig::V_U32),              // 12
    ("glDisable",             Sig::V_U32),              // 13
    ("glViewport",            Sig::V_I32_I32_I32_I32),  // 14
];

pub const STATIC_BASE: u32 = GL_TABLE.len() as u32;
pub const MAX_DYNAMIC: usize = 256;

// ---- 解析器 ---------------------------------------------------------------

type EglGetProcAddress = unsafe extern "C" fn(*const c_char) -> Option<RawFn>;

pub struct Resolver {
    _egl: Library, // 必须保活：桩地址可能依赖 libEGL 的加载状态
    get_proc: EglGetProcAddress,
}

impl Resolver {
    /// 必须在 eglMakeCurrent 之后、GL 渲染线程里构造/使用。
    /// EGL 自身函数（含 eglGetProcAddress）从 libEGL.so dlsym；
    /// 只有 GLES 入口走 eglGetProcAddress。
    pub fn new() -> anyhow::Result<Self> {
        let egl = unsafe { Library::new("libEGL.so")? };
        let sym: Symbol<EglGetProcAddress> = unsafe { egl.get(b"eglGetProcAddress\0")? };
        let get_proc: EglGetProcAddress = *sym; // Symbol<T>: Deref<Target=T>，T 为 Copy 函数指针
        Ok(Self { _egl: egl, get_proc })
    }

    /// 无后缀 → OES → EXT → ARB（gfxstream LOAD_GLES_FUNCTION_POINTER 同款顺序）
    pub fn resolve(&self, name: &str) -> Option<RawFn> {
        for cand in [
            name.to_string(),
            format!("{name}OES"),
            format!("{name}EXT"),
            format!("{name}ARB"),
        ] {
            let c = CString::new(cand).ok()?;
            if let Some(f) = unsafe { (self.get_proc)(c.as_ptr()) } {
                return Some(f);
            }
        }
        None
    }
}

/// A：启动时在 GL 线程批量解析静态段。
/// 解析失败保持 None 占位，绝不跳过 —— 否则后面所有静态 slot 错位。
pub fn build_api(r: &Resolver) -> GlApi {
    let mut api = GlApi::new();
    for (slot, (name, sig)) in GL_TABLE.iter().enumerate() {
        if let Some(raw) = r.resolve(name) {
            api.tab(*sig)[slot] = Some(raw);
        } else {
            log::warn!("GL entry missing in static table: slot={slot} name={name}");
        }
    }
    api
}

// ---- B：运行时动态注册 -----------------------------------------------------

#[derive(Default)]
pub struct ExtRegistry {
    /// 键 = (sig, name)，同名不同族防一手；值 = 全局 slot
    by_name: HashMap<(u16, String), u32>,
}

/// 幂等、只增不减：slot 一旦分配永不失效，重连无需重放注册。
pub fn register_ext(
    r: &Resolver,
    api: &mut GlApi,
    reg: &mut ExtRegistry,
    sig: Sig,
    name: &str,
) -> Option<u32> {
    let key = (sig as u16, name.to_string());
    if let Some(slot) = reg.by_name.get(&key) { return Some(*slot); } // 幂等
    if api.len() as u32 >= STATIC_BASE + MAX_DYNAMIC as u32 { return None; }

    let raw = r.resolve(name)?;
    let slot = api.len() as u32;
    for t in &mut api.tables { t.push(None); }   // ★ 所有族同步，保持等长
    api.tab(sig)[slot as usize] = Some(raw);
    reg.by_name.insert(key, slot);
    Some(slot)
}

// ---- 统一 dispatch（A/B 共用热路径）----------------------------------------

/// 返回 Some(Reply) 表示需要回 OP_REPLY 帧。
pub fn call(api: &GlApi, sig: Sig, slot: u32, a: &Args) -> Reply {
    let Some(raw) = api.get(sig, slot) else {
        log::warn!("CALL_EXT on empty slot: sig={:?} slot={}", sig, slot);
        return Reply::None;
    };
    let x = a.a;
    unsafe {
        match sig {
            Sig::V_U32 => {
                let f: unsafe extern "C" fn(u32) = std::mem::transmute(raw);
                f(x[0]);
            }
            Sig::V_U32_U32 => {
                let f: unsafe extern "C" fn(u32, u32) = std::mem::transmute(raw);
                f(x[0], x[1]);
            }
            Sig::V_U32_I32 => {
                let f: unsafe extern "C" fn(u32, i32) = std::mem::transmute(raw);
                f(x[0], x[1] as i32);
            }
            Sig::V_I32_I32_I32 => {
                let f: unsafe extern "C" fn(i32, i32, i32) = std::mem::transmute(raw);
                f(x[0] as i32, x[1] as i32, x[2] as i32);
            }
            Sig::R_U32_V => {
                let f: unsafe extern "C" fn() -> u32 = std::mem::transmute(raw);
                return Reply::U32(f());
            }
            Sig::PTR_U32_U32 => {
                let f: unsafe extern "C" fn(u32, u32) -> *mut c_void = std::mem::transmute(raw);
                return Reply::Ptr(f(x[0], x[1]) as u64);
            }
            Sig::V_F32_F32_F32_F32 => {
                let f: unsafe extern "C" fn(f32, f32, f32, f32) = std::mem::transmute(raw);
                f(f32::from_bits(x[0]), f32::from_bits(x[1]),
                  f32::from_bits(x[2]), f32::from_bits(x[3]));
            }
            Sig::V_U32_U32_I32_I32_U32_U32 => {
                // 预留族：调用方需扩展 Args 到 8×u32 并在此展开
                log::warn!("reserved sig invoked without payload extension");
            }
            Sig::V_I32_I32_I32_I32 => {
                let f: unsafe extern "C" fn(i32, i32, i32, i32) = std::mem::transmute(raw);
                f(x[0] as i32, x[1] as i32, x[2] as i32, x[3] as i32);
            }
        }
    }
    Reply::None
}

/// REGISTER_EXT payload：[2B sig 小端][NUL 结尾函数名]
pub fn parse_register_name(payload: &[u8]) -> Option<(&str, Sig)> {
    if payload.len() < 3 { return None; }
    let sig = Sig::from_u16(u16::from_le_bytes([payload[0], payload[1]]))?;
    let rest = &payload[2..];
    let end = rest.iter().position(|&b| b == 0).unwrap_or(rest.len());
    Some((std::str::from_utf8(&rest[..end]).ok()?, sig))
}
