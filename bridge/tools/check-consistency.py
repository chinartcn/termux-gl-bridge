#!/usr/bin/env python3
"""无需编译工具的跨语言一致性自检（改表 / 改协议后跑一次）。

检查：
  1. Rust Sig 枚举值 == 生成的 glsig.h / gl_table.h / gl_slots.rs
  2. GL_TABLE_REV / STATIC_BASE / SIG_COUNT 五侧一致
  3. Rust opcode 常量 == C++ OP_* 常量
  4. BATCH_ITEM_SIZE == C++ BATCH_ITEM_SIZE == SDK BATCH_ITEM
  5. render.rs 的 use protocol::{...} 名字都在 protocol.rs 定义
  6. Java native 方法名 == Rust #[no_mangle] JNI 符号
  7. Rust 源码大括号 / 圆括号粗平衡
"""
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
R = ROOT / "rust/bridge/src"
C = ROOT / "cpp"
ok, errs = [], []

def chk(cond, msg):
    (ok if cond else errs).append(msg)

def text(p): return p.read_text()

proto = text(R / "protocol.rs")
glapi = text(R / "gl_api.rs")
render = text(R / "render.rs")
lib = text(R / "lib.rs")
slots = text(R / "gl_slots.rs")
rev = text(R / "gl_table_rev.rs")
gthead = text(C / "include/gl_table.h")
gsig = text(C / "include/tgb/glsig.h")
meta = text(C / "include/gl_table_meta.h")
bf = text(C / "include/bridge_frame.h")
sdk = text(C / "src/tgb_client.cpp")
java = text(ROOT / "java/com/termux/bridge/BridgeNative.java")

# 1 Sig
m = re.search(r"pub enum Sig \{(.*?)\n\}", proto, re.S)
rsig = [(n, int(v)) for n, v in re.findall(r"^\s*(\w+)\s*=\s*(\d+)\s*,", m.group(1), re.M)]
csig = [(n, int(v)) for n, v in re.findall(r"^\s*(\w+)\s*=\s*(\d+)\s*,",
        re.search(r"enum GlSig :.*?\{(.*?)\};", gthead, re.S).group(1), re.M)]
gsigd = dict((n, int(v)) for n, v in re.findall(r"#define TGB_SIG_(\w+) (\d+)u", gsig)
             if n != "COUNT")
chk(dict(rsig) == dict(csig), f"Rust Sig == C++ GlSig ({len(rsig)} 族)")
chk(dict(rsig) == gsigd, "Rust Sig == C/ctypes TGB_SIG_* 宏")
chk(int(re.search(r"pub const SIG_COUNT: usize = (\d+)", proto).group(1)) == len(rsig),
    "SIG_COUNT == Sig 变项数")
chk(int(re.search(r"constexpr std::uint32_t SIG_COUNT = (\d+)", gthead).group(1)) == len(rsig),
    "C++ SIG_COUNT 一致")
chk(int(re.search(r"#define TGB_SIG_COUNT (\d+)u", gsig).group(1)) == len(rsig),
    "ctypes TGB_SIG_COUNT 一致")

# 2 rev / base
def u32hex(s): return int(s, 16)
r_rev = u32hex(re.search(r"0x([0-9A-Fa-f]{8})", rev).group(1))
c_rev = u32hex(re.search(r"GL_TABLE_REV = 0x([0-9A-Fa-f]{8})", gthead).group(1))
g_rev = u32hex(re.search(r"TGB_GL_TABLE_REV 0x([0-9A-Fa-f]{8})", gsig).group(1))
m_rev = u32hex(re.search(r"TGB_TABLE_REV_U32 0x([0-9A-Fa-f]{8})", meta).group(1))
chk(r_rev == c_rev == g_rev == m_rev, f"GL_TABLE_REV 五侧一致 (0x{r_rev:08X})")
base = int(re.search(r"pub const STATIC_BASE: u32 = (\d+)", slots).group(1))
chk(base == int(re.search(r"GL_STATIC_BASE = (\d+)", gthead).group(1)), "STATIC_BASE 一致")
chk(base == int(re.search(r"TGB_GL_STATIC_BASE (\d+)u", gsig).group(1)), "ctypes BASE 一致")
nslots = len(re.findall(r"pub const SLOT_", slots))
chk(nslots == base, f"gl_slots.rs 的 SLOT_* 数 == STATIC_BASE ({base})")
ntab = len(re.findall(r'\(\s*"gl\w+"\s*,\s*Sig::', glapi))
chk(ntab == base, f"GL_TABLE 项数 == STATIC_BASE ({base})")
ncpp = len(re.findall(r"^\s*SLOT_\w+ = \d+", gthead, re.M))
chk(ncpp == base, f"C++ GlSlot 枚举项数 == STATIC_BASE ({base})")

# 3 opcode
rops = dict((n, int(v, 16)) for n, v in
            re.findall(r"pub const (OP_\w+): u16 = 0x([0-9A-Fa-f]{4})", proto))
cop = dict((n, int(v, 16)) for n, v in
           re.findall(r"constexpr std::uint16_t (OP_\w+)\s*= 0x([0-9A-Fa-f]{4})", bf))
chk(rops == cop, f"Rust/C++ opcode 完全一致 ({len(rops)} 个)")
chk("OP_BATCH" in rops and rops["OP_BATCH"] == 0x0101, "OP_BATCH = 0x0101")

# 4 batch item
bitem = int(re.search(r"pub const BATCH_ITEM_SIZE: usize = (\d+)", proto).group(1))
cbitem = int(re.search(r"BATCH_ITEM_SIZE = (\d+)", bf).group(1))
sbitem = int(re.search(r"constexpr std::size_t BATCH_ITEM = (\d+)", sdk).group(1))
chk(bitem == cbitem == sbitem == 24, "BATCH_ITEM_SIZE 三侧一致 (24)")

# 5 render.rs 的 use protocol 列表
lst = re.search(r"use protocol::\{(.*?)\};", render, re.S).group(1)
names = [x.strip() for x in lst.replace('\n', ' ').split(',') if x.strip()]
defined = set(re.findall(r"pub (?:const|enum|struct|mod|fn) (\w+)", proto))
missing = [n for n in names if n not in defined]
chk(not missing, f"render.rs 引用的 protocol 项全部存在 (缺: {missing})")

# 6 JNI 符号
jni = re.findall(r"Java_com_termux_bridge_BridgeNative_(\w+)", lib)
methods = re.findall(r"public static native int (\w+)\(", java)
chk(sorted(jni) == sorted(methods), f"JNI 符号 == Java native 声明 {methods}")

# 7 括号粗平衡
for f in R.glob("*.rs"):
    s = text(f)
    for a, b in [('{', '}'), ('(', ')'), ('[', ']')]:
        chk(s.count(a) == s.count(b), f"{f.name}: '{a}{b}' 平衡")

print("\n".join("[OK] " + x for x in ok))
if errs:
    print("\n".join("[FAIL] " + x for x in errs))
    sys.exit(1)
print(f"\n全部通过（{len(ok)} 项）")
