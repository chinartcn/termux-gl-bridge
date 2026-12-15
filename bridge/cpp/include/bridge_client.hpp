#pragma once
#include <array>
#include <cstdint>
#include <cstddef>
#include <string>
#include <vector>
#include "bridge_frame.h"
#include "gl_table.h"   // 生成物：GlSig / GlSlot / GL_STATIC_BASE / GL_TABLE_REV

namespace tgb {

struct Frame {
    FrameHeader h{};
    std::vector<std::uint8_t> payload;
};

/// 帧层客户端：只负责收发帧与握手，不含业务语义。
/// 真正的「脚本不用管细节」由 libtgb_client 的 C ABI 提供。
class BridgeClient {
public:
    bool connect(const char* path);
    void close();

    // 握手：返回 false 表示 table_rev / static_base 漂移，必须停下
    bool get_caps(Caps& out);

    std::string query_extensions();

    // 幂等：同名 + 同 sig 返回已分配的全局 slot；失败 UINT32_MAX
    std::uint32_t register_ext(GlSig sig, const char* name);

    // 静态段（A）与动态段（B）共用同一条热路径
    bool call_ext(GlSig sig, std::uint32_t slot, std::array<std::uint32_t, 4> a = {});

    // 等待某一 seq 的应答
    bool recv_frame(Frame& out, int timeout_ms = 1000);

    std::uint32_t next_seq() { return seq_++; }

    /* SDK 层所需：暴露裸 fd 与任意 opcode 发送（OP_BATCH），
       send_raw 仍是私有，帧细节不泄漏给 libtgb_client 的调用方。 */
    int raw_fd() const { return fd_; }
    bool send_frame_raw(std::uint16_t opcode, std::uint16_t sig,
                        std::uint32_t slot, std::uint32_t seq,
                        const void* payload, std::size_t len) {
        return send_raw(opcode, sig, slot, seq, payload, len);
    }

private:
    bool send_raw(std::uint16_t opcode, std::uint16_t sig,
                  std::uint32_t slot, std::uint32_t seq,
                  const void* payload, std::size_t len);
    int fd_ = -1;
    std::uint32_t seq_ = 1;
};

} // namespace tgb
