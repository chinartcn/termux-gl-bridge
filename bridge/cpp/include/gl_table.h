// 由 tools/gen_gl_table.py 生成，请勿手改。
// 真源：rust/bridge/src/gl_api.rs (GL_TABLE) + protocol.rs (Sig)
#pragma once
#include <cstdint>

// 签名族：必须与 Rust 端 Sig 枚举取值一致（全局命名空间，勿放进 namespace tgb）
enum GlSig : std::uint16_t {
    V_U32 = 1,
    V_U32_U32 = 2,
    V_U32_I32 = 3,
    V_I32_I32_I32 = 4,
    R_U32_V = 5,
    PTR_U32_U32 = 6,
    V_F32_F32_F32_F32 = 7,
    V_U32_U32_I32_I32_U32_U32 = 8,
    V_I32_I32_I32_I32 = 9,
};

// 静态段 slot：顺序即 GL_TABLE 下标。动态段从 GL_STATIC_BASE 起追加。
enum GlSlot : std::uint32_t {
    SLOT_CLEAR_COLOR = 0,  // Sig::V_F32_F32_F32_F32
    SLOT_CLEAR = 1,  // Sig::V_U32
    SLOT_ACTIVE_TEXTURE = 2,  // Sig::V_U32
    SLOT_BIND_TEXTURE = 3,  // Sig::V_U32_U32
    SLOT_UNIFORM1I = 4,  // Sig::V_U32_I32
    SLOT_USE_PROGRAM = 5,  // Sig::V_U32
    SLOT_BIND_BUFFER = 6,  // Sig::V_U32_U32
    SLOT_DRAW_ARRAYS = 7,  // Sig::V_I32_I32_I32
    SLOT_GET_ERROR = 8,  // Sig::R_U32_V
    SLOT_GEN_VERTEX_ARRAYS = 9,  // Sig::V_U32_U32
    SLOT_BIND_VERTEX_ARRAY = 10,  // Sig::V_U32
    SLOT_MAP_BUFFER = 11,  // Sig::PTR_U32_U32
    SLOT_ENABLE = 12,  // Sig::V_U32
    SLOT_DISABLE = 13,  // Sig::V_U32
    SLOT_VIEWPORT = 14,  // Sig::V_I32_I32_I32_I32
};

constexpr std::uint32_t GL_STATIC_BASE = 15;
constexpr std::uint32_t GL_TABLE_REV = 0x6EE765C3u;
constexpr std::uint32_t SIG_COUNT = 9;

