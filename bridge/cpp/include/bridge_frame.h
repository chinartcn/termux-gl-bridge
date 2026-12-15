// 与 rust/bridge/src/protocol.rs 严格对应。
// 由 tools/gen_gl_table.py 保证 GL_TABLE_REV 一致；结构布局用 static_assert 锁死。
#pragma once
#include <cstdint>
#include <cstddef>

namespace tgb {

constexpr std::uint16_t FRAME_MAGIC = 0x4252; // 'BR'
constexpr std::uint16_t FRAME_VER   = 1;
constexpr std::size_t   HEADER_SIZE = 20;
constexpr std::size_t   MAX_PAYLOAD = 4096;
constexpr std::size_t   BATCH_ITEM_SIZE = 24;

struct FrameHeader {
    std::uint16_t magic;
    std::uint16_t ver;
    std::uint32_t len;     // payload 字节数，不含头
    std::uint16_t opcode;
    std::uint16_t sig;
    std::uint32_t slot;
    std::uint32_t seq;
};
static_assert(sizeof(FrameHeader) == HEADER_SIZE, "FrameHeader ABI drift with Rust bridge");

struct Args { std::uint32_t a[4]; };
static_assert(sizeof(Args) == 16, "");

struct Caps {
    std::uint32_t static_base;
    std::uint32_t table_rev;
    std::uint32_t gl_version;
    std::uint32_t dyn_count;
};
static_assert(sizeof(Caps) == 16, "");

// opcode
constexpr std::uint16_t OP_CALL_EXT          = 0x0100;
constexpr std::uint16_t OP_BATCH             = 0x0101;
constexpr std::uint16_t OP_GET_CAPS          = 0xFF00;
constexpr std::uint16_t OP_CAPS              = 0xFF01;
constexpr std::uint16_t OP_QUERY_EXTENSIONS  = 0xFF02;
constexpr std::uint16_t OP_EXTENSIONS        = 0xFF03;
constexpr std::uint16_t OP_REGISTER_EXT      = 0xFF04;
constexpr std::uint16_t OP_REGISTERED        = 0xFF05;
constexpr std::uint16_t OP_REPLY             = 0xFF06;

} // namespace tgb
