#!/usr/bin/env python3
"""★ 单一真源生成器（每次改 GL_TABLE / Sig 后必须重跑）

输入：
  rust/bridge/src/gl_api.rs    GL_TABLE（名字 + Sig 族 + 顺序）
  rust/bridge/src/protocol.rs  Sig 枚举（族 id）

输出：
  cpp/include/gl_table.h                 C++ 侧 GlSig/GlSlot/GL_STATIC_BASE/GL_TABLE_REV
  cpp/include/tgb/glsig.h                C / ctypes 侧签名宏（C ABI 不能用 C++ enum）
  rust/bridge/src/gl_table_rev.rs        Rust 侧 GL_TABLE_REV
  rust/bridge/src/gl_slots.rs            Rust 侧 SLOT_* 常量（避免硬编码数字）
  cpp/include/gl_table_meta.h            供 CI 校验的结构化元数据（可选）

GL_TABLE_REV = sha256(所有表项 + 所有 Sig 变项) 的前 4 字节（little endian）。
桥与 SDK 必须来自同一轮生成；GET_CAPS 会比对，不一致即快速失败。
"""
import hashlib
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
GL_API = ROOT / "rust/bridge/src/gl_api.rs"
PROTO = ROOT / "rust/bridge/src/protocol.rs"
CPP_H = ROOT / "cpp/include/gl_table.h"
GSIG_H = ROOT / "cpp/include/tgb/glsig.h"
META_H = ROOT / "cpp/include/gl_table_meta.h"
RUST_REV = ROOT / "rust/bridge/src/gl_table_rev.rs"
RUST_SLOTS = ROOT / "rust/bridge/src/gl_slots.rs"

TABLE_RE = re.compile(r"pub const GL_TABLE: &\[\(&str, Sig\)\] = &\[(.*?)\];", re.S)
ITEM_RE = re.compile(r'\(\s*"([^"]+)"\s*,\s*Sig::(\w+)\s*\)')
ENUM_RE = re.compile(r"pub enum Sig \{(.*?)\n\}", re.S)
VARIANT_RE = re.compile(r"^\s*(\w+)\s*=\s*(\d+)\s*,", re.M)


def parse():
    api, proto = GL_API.read_text(), PROTO.read_text()
    m = TABLE_RE.search(api)
    if not m:
        sys.exit("GL_TABLE not found in gl_api.rs —— 请勿改动 pub const GL_TABLE 的声明形式")
    items = ITEM_RE.findall(m.group(1))
    if not items:
        sys.exit("no GL_TABLE entries parsed")
    me = ENUM_RE.search(proto)
    if not me:
        sys.exit("Sig enum not found in protocol.rs")
    variants = [(n, int(v)) for n, v in VARIANT_RE.findall(me.group(1))]
    if not variants:
        sys.exit("no Sig variants parsed")
    sigmap = dict(variants)
    for name, sig in items:
        if sig not in sigmap:
            sys.exit(f"GL_TABLE entry {name} uses unknown Sig::{sig}")
    # 族 id 必须连续 1..N，否则 Sig::from_u16 与 tables 索引会错位
    if [v for _, v in variants] != list(range(1, len(variants) + 1)):
        sys.exit("Sig variant values must be contiguous 1..N")
    return items, variants


def slot_name(gl_name: str) -> str:
    body = gl_name[2:] if gl_name.startswith("gl") else gl_name
    snake = re.sub(r"(?<!^)(?=[A-Z])", "_", body).upper()
    return "SLOT_" + snake


def rev_of(items, variants) -> int:
    blob = "\n".join([f"{n}:{s}" for n, s in items] +
                     [f"SIG:{n}={v}" for n, v in variants])
    return int.from_bytes(hashlib.sha256(blob.encode()).digest()[:4], "little")


def main():
    items, variants = parse()
    rev = rev_of(items, variants)

    # ---- C++ 头 ----
    lines = [
        "// 由 tools/gen_gl_table.py 生成，请勿手改。",
        "// 真源：rust/bridge/src/gl_api.rs (GL_TABLE) + protocol.rs (Sig)",
        "#pragma once",
        "#include <cstdint>",
        "",
        "// 签名族：必须与 Rust 端 Sig 枚举取值一致（全局命名空间，勿放进 namespace tgb）",
        "enum GlSig : std::uint16_t {",
    ]
    lines += [f"    {n} = {v}," for n, v in variants]
    lines += ["};", "", "// 静态段 slot：顺序即 GL_TABLE 下标。动态段从 GL_STATIC_BASE 起追加。",
              "enum GlSlot : std::uint32_t {"]
    lines += [f"    {slot_name(name)} = {i},  // Sig::{sig}"
              for i, (name, sig) in enumerate(items)]
    lines += [
        "};",
        "",
        f"constexpr std::uint32_t GL_STATIC_BASE = {len(items)};",
        f"constexpr std::uint32_t GL_TABLE_REV = 0x{rev:08X}u;",
        f"constexpr std::uint32_t SIG_COUNT = {len(variants)};",
        "",
    ]
    CPP_H.write_text("\n".join(lines) + "\n")

    # ---- C / ctypes 头（宏，不是 C++ enum） ----
    g = ["// 由 tools/gen_gl_table.py 生成，请勿手改。", "#pragma once"]
    g += [f"#define TGB_SIG_{n} {v}u" for n, v in variants]
    g += [f"#define TGB_SIG_COUNT {len(variants)}u",
          f"#define TGB_GL_TABLE_REV 0x{rev:08X}u",
          f"#define TGB_GL_STATIC_BASE {len(items)}u", ""]
    GSIG_H.write_text("\n".join(g) + "\n")

    # ---- 结构化元数据（CI / 自检脚本用） ----
    META_H.write_text("\n".join([
        "// 由 tools/gen_gl_table.py 生成，请勿手改。",
        "#pragma once",
        f"#define TGB_TABLE_REV_U32 0x{rev:08X}u",
        f"#define TGB_STATIC_BASE_U32 {len(items)}u",
        f"#define TGB_SIG_COUNT_U32 {len(variants)}u",
        "",
    ]) + "\n")

    RUST_REV.write_text(
        "// 由 tools/gen_gl_table.py 生成，请勿手改。\n"
        f"pub const GL_TABLE_REV: u32 = 0x{rev:08X};\n"
    )

    rs = ["// 由 tools/gen_gl_table.py 生成，请勿手改。"]
    rs += [f"pub const {slot_name(name)}: u32 = {i};"
           for i, (name, _) in enumerate(items)]
    rs += [f"pub const STATIC_BASE: u32 = {len(items)};", ""]
    RUST_SLOTS.write_text("\n".join(rs) + "\n")

    print(f"[ok] GL_TABLE entries : {len(items)}")
    print(f"[ok] Sig variants     : {len(variants)}")
    print(f"[ok] GL_STATIC_BASE   : {len(items)}")
    print(f"[ok] GL_TABLE_REV     : 0x{rev:08X}")
    for p in (CPP_H, GSIG_H, META_H, RUST_REV, RUST_SLOTS):
        print(f"[ok] wrote            : {p.relative_to(ROOT)}")
    print("\nSlots:")
    for i, (name, sig) in enumerate(items):
        print(f"  {i:3d}  {slot_name(name):36s} Sig::{sig}")


if __name__ == "__main__":
    main()
