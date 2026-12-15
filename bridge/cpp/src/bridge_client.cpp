#include "bridge_client.hpp"
#include <sys/socket.h>
#include <sys/un.h>
#include <unistd.h>
#include <poll.h>
#include <cerrno>
#include <cstring>
#include <cstdio>

namespace tgb {

bool BridgeClient::connect(const char* path) {
    if (!path || std::strlen(path) >= sizeof(sockaddr_un::sun_path)) return false;
    int fd = ::socket(AF_UNIX, SOCK_SEQPACKET | SOCK_CLOEXEC, 0);
    if (fd < 0) return false;
    sockaddr_un addr{};
    addr.sun_family = AF_UNIX;
    std::strncpy(addr.sun_path, path, sizeof(addr.sun_path) - 1);
    socklen_t len = offsetof(sockaddr_un, sun_path) + std::strlen(addr.sun_path) + 1;
    if (::connect(fd, reinterpret_cast<sockaddr*>(&addr), len) < 0) {
        std::fprintf(stderr, "connect(%s) failed: %s\n", path, std::strerror(errno));
        ::close(fd);
        return false;
    }
    fd_ = fd;
    return true;
}

void BridgeClient::close() {
    if (fd_ >= 0) { ::close(fd_); fd_ = -1; }
}

bool BridgeClient::send_raw(std::uint16_t opcode, std::uint16_t sig,
                            std::uint32_t slot, std::uint32_t seq,
                            const void* payload, std::size_t len) {
    if (fd_ < 0 || len > MAX_PAYLOAD) return false;
    FrameHeader h{FRAME_MAGIC, FRAME_VER, static_cast<std::uint32_t>(len),
                  opcode, sig, slot, seq};
    std::array<std::uint8_t, HEADER_SIZE> hb{};
    auto put16 = [&](int o, std::uint16_t v) {
        hb[o] = v & 0xff; hb[o+1] = (v >> 8) & 0xff;
    };
    auto put32 = [&](int o, std::uint32_t v) {
        for (int i = 0; i < 4; ++i) hb[o+i] = (v >> (8*i)) & 0xff;
    };
    put16(0, h.magic); put16(2, h.ver); put32(4, h.len);
    put16(8, h.opcode); put16(10, h.sig); put32(12, h.slot); put32(16, h.seq);

    // ★ 头 + payload 必须一次 sendmsg（iovec[2]），拆两次 send 会变两帧
    iovec v[2] = {
        { hb.data(), hb.size() },
        { const_cast<void*>(payload), len },
    };
    msghdr m{};
    m.msg_iov = v;
    m.msg_iovlen = len ? 2 : 1;
    ssize_t n = ::sendmsg(fd_, &m, 0);
    return n == static_cast<ssize_t>(HEADER_SIZE + len);
}

bool BridgeClient::recv_frame(Frame& out, int timeout_ms) {
    if (fd_ < 0) return false;
    pollfd p{fd_, POLLIN, 0};
    if (::poll(&p, 1, timeout_ms) <= 0 || !(p.revents & POLLIN)) return false;

    std::array<std::uint8_t, HEADER_SIZE> hb{};
    std::array<std::uint8_t, MAX_PAYLOAD> pb{};
    iovec v[2] = {{hb.data(), hb.size()}, {pb.data(), pb.size()}};
    msghdr m{};
    m.msg_iov = v;
    m.msg_iovlen = 2;
    ssize_t n = ::recvmsg(fd_, &m, 0);
    if (n < static_cast<ssize_t>(HEADER_SIZE)) return false;
    if (m.msg_flags & MSG_TRUNC) return false;

    auto get16 = [&](int o) -> std::uint16_t {
        return static_cast<std::uint16_t>(hb[o] | (hb[o+1] << 8));
    };
    auto get32 = [&](int o) -> std::uint32_t {
        std::uint32_t v = 0;
        for (int i = 0; i < 4; ++i) v |= std::uint32_t(hb[o+i]) << (8*i);
        return v;
    };
    out.h = {get16(0), get16(2), get32(4), get16(8), get16(10), get32(12), get32(16)};
    if (out.h.magic != FRAME_MAGIC || out.h.ver != FRAME_VER) return false;
    std::size_t plen = static_cast<std::size_t>(n) - HEADER_SIZE;
    if (plen != out.h.len) return false;
    out.payload.assign(pb.begin(), pb.begin() + plen);
    return true;
}

bool BridgeClient::get_caps(Caps& out) {
    std::uint32_t seq = next_seq();
    if (!send_raw(OP_GET_CAPS, 0, 0, seq, nullptr, 0)) return false;
    Frame f;
    if (!recv_frame(f) || f.h.opcode != OP_CAPS || f.h.seq != seq) return false;
    if (f.payload.size() < sizeof(Caps)) return false;
    std::memcpy(&out, f.payload.data(), sizeof(Caps));

    if (out.table_rev != GL_TABLE_REV) {
        std::fprintf(stderr,
            "GL_TABLE_REV drift! client=0x%08X bridge=0x%08X\n"
            "-> 两边必须来自同一轮 tools/gen_gl_table.py 并同步部署\n",
            GL_TABLE_REV, out.table_rev);
        return false;
    }
    if (out.static_base != GL_STATIC_BASE) {
        std::fprintf(stderr, "GL_STATIC_BASE drift: %u vs %u\n",
                     GL_STATIC_BASE, out.static_base);
        return false;
    }
    return true;
}

std::string BridgeClient::query_extensions() {
    std::uint32_t seq = next_seq();
    if (!send_raw(OP_QUERY_EXTENSIONS, 0, 0, seq, nullptr, 0)) return {};
    Frame f;
    if (!recv_frame(f) || f.h.opcode != OP_EXTENSIONS || f.h.seq != seq) return {};
    return std::string(reinterpret_cast<const char*>(f.payload.data()), f.payload.size());
}

std::uint32_t BridgeClient::register_ext(GlSig sig, const char* name) {
    // payload: [2B sig 小端][NUL 结尾函数名]
    std::vector<std::uint8_t> p;
    p.push_back(static_cast<std::uint8_t>(static_cast<std::uint16_t>(sig) & 0xff));
    p.push_back(static_cast<std::uint8_t>(static_cast<std::uint16_t>(sig) >> 8));
    p.insert(p.end(), name, name + std::strlen(name));
    p.push_back(0);
    std::uint32_t seq = next_seq();
    if (!send_raw(OP_REGISTER_EXT, static_cast<std::uint16_t>(sig), 0, seq,
                  p.data(), p.size())) return UINT32_MAX;
    Frame f;
    if (!recv_frame(f) || f.h.opcode != OP_REGISTERED || f.h.seq != seq) return UINT32_MAX;
    if (f.payload.size() < 5 || f.payload[0] != 1) return UINT32_MAX;
    std::uint32_t slot = 0;
    std::memcpy(&slot, f.payload.data() + 1, 4);
    return slot;
}

bool BridgeClient::call_ext(GlSig sig, std::uint32_t slot,
                            std::array<std::uint32_t, 4> a) {
    Args args{};
    for (int i = 0; i < 4; ++i) args.a[i] = a[i];
    // 显式小端写，别靠结构体内存布局
    std::array<std::uint8_t, 16> b{};
    for (int i = 0; i < 4; ++i)
        for (int j = 0; j < 4; ++j)
            b[i*4+j] = (args.a[i] >> (8*j)) & 0xff;
    return send_raw(OP_CALL_EXT, static_cast<std::uint16_t>(sig), slot,
                    next_seq(), b.data(), b.size());
}

} // namespace tgb
