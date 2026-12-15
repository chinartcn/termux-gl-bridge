/*!
 * libtgb_client 实现：把帧层（BridgeClient）包成「无感」的 C ABI。
 *
 * 线程模型：一把 mutex 串行化整个连接；不在库内起线程（避免与脚本运行时的
 * signal / fork / 解释器状态交互）。同步请求-应答，简单可预测。
 */
#include <tgb/tgb.h>
#include "bridge_client.hpp"

#include <array>
#include <cstdint>
#include <cstdlib>
#include <cstring>
#include <mutex>
#include <string>
#include <unordered_map>
#include <unistd.h>
#include <vector>

namespace {

std::mutex g_mu;
tgb::BridgeClient g_client;
bool     g_ready = false;
pid_t    g_pid = 0;
std::string g_path;                 // tgb_init 显式指定；空 = 读环境变量
std::string g_exts;
uint32_t g_rev = 0, g_base = 0;
std::unordered_map<std::string, uint32_t> g_slots;  // "sig|name" -> slot

constexpr std::size_t BATCH_ITEM = 24;  // 与 protocol.rs 的 BATCH_ITEM_SIZE 一致
std::vector<uint8_t> g_batch;
bool g_in_batch = false;

inline uint32_t f32bits(float f) { uint32_t u; std::memcpy(&u, &f, 4); return u; }
inline uint32_t i32bits(int32_t v) { uint32_t u; std::memcpy(&u, &v, 4); return u; }
inline void put16(uint8_t* p, uint16_t v) { p[0]=v&0xff; p[1]=(v>>8)&0xff; }
inline void put32(uint8_t* p, uint32_t v) { for(int i=0;i<4;++i) p[i]=(v>>(8*i))&0xff; }

// 已持 g_mu
int locked_ensure() {
    const pid_t me = ::getpid();
    if (g_ready && g_pid == me) return TGB_OK;

    // ★ fork 检测：子进程继承的是 fd 数值副本，必须关掉重连，
    //   否则父子在同一条 seqpacket 上抢 REPLY，seq 会串。
    if (g_pid != me) {
        g_client.close();
        g_ready = false;
        g_slots.clear();      // 桥侧 ExtRegistry 幂等，重注册回同一 slot
        g_pid = me;
    }
    const char* p = g_path.empty() ? std::getenv("BRIDGE_SOCKET") : g_path.c_str();
    if (!p || !*p) return TGB_ERR_CONNECT;
    if (!g_client.connect(p)) return TGB_ERR_CONNECT;

    tgb::Caps caps{};
    if (!g_client.get_caps(caps)) {          // 内含 table_rev / static_base 校验
        g_client.close();
        return TGB_ERR_REV;                  // ★ 漂移直接冒泡给脚本，不静默继续
    }
    g_rev = caps.table_rev;
    g_base = caps.static_base;
    g_exts = g_client.query_extensions();    // 缓存，脚本查询零往返
    g_ready = true;
    return TGB_OK;
}

// 已持 g_mu；out_reply=NULL 表示不等 REPLY
int locked_call(uint16_t sig, uint32_t slot,
                const std::array<uint32_t,4>& a, uint64_t* out_reply) {
    int rc = locked_ensure();
    if (rc != TGB_OK) return rc;

    if (g_in_batch) {
        uint8_t item[BATCH_ITEM] = {};
        put16(item, sig); put16(item+2, 0); put32(item+4, slot);
        for (int i=0;i<4;++i) put32(item+8+i*4, a[i]);
        g_batch.insert(g_batch.end(), item, item+BATCH_ITEM);
        return TGB_OK;
    }
    if (!g_client.call_ext(static_cast<GlSig>(sig), slot, a)) return TGB_ERR_IO;
    if (!out_reply) return TGB_OK;

    tgb::Frame f;
    if (!g_client.recv_frame(f, 1000) ||
        f.h.opcode != tgb::OP_REPLY || f.payload.size() < 4) return TGB_ERR_IO;
    if (f.payload.size() >= 8) {
        uint64_t q=0; std::memcpy(&q, f.payload.data(), 8); *out_reply = q;
    } else {
        uint32_t v=0; std::memcpy(&v, f.payload.data(), 4); *out_reply = v;
    }
    return TGB_OK;
}

// 已持 g_mu
int locked_batch_submit() {
    if (g_batch.size() > tgb::MAX_PAYLOAD) {
        return TGB_ERR_IO;   // 超过一帧上限，调用方应拆成多个 batch
    }
    int rc = locked_ensure();
    if (rc != TGB_OK) return rc;
    std::uint32_t seq = g_client.next_seq();
    if (!g_client.send_frame_raw(tgb::OP_BATCH, 0, 0, seq,
                                 g_batch.data(), g_batch.size())) {
        return TGB_ERR_IO;
    }
    return TGB_OK;
}

} // namespace

extern "C" {

int tgb_init(const char* socket_path) {
    std::lock_guard<std::mutex> lk(g_mu);
    g_path = socket_path ? socket_path : "";
    g_client.close();
    g_ready = false; g_slots.clear(); g_pid = 0;
    return locked_ensure();
}

void tgb_shutdown(void) {
    std::lock_guard<std::mutex> lk(g_mu);
    g_client.close(); g_ready=false; g_slots.clear(); g_exts.clear();
    g_batch.clear(); g_in_batch=false; g_pid=0;
}

int tgb_is_ready(void) {
    std::lock_guard<std::mutex> lk(g_mu);
    return (g_ready && g_pid == ::getpid()) ? 1 : 0;
}
uint32_t tgb_table_rev(void)   { std::lock_guard<std::mutex> lk(g_mu); return g_rev; }
uint32_t tgb_static_base(void) { std::lock_guard<std::mutex> lk(g_mu); return g_base; }
const char* tgb_extensions(void) {
    std::lock_guard<std::mutex> lk(g_mu);
    (void)locked_ensure();
    return g_exts.c_str();
}

// ---- 高层 API ----

int tgb_clear_color(float r,float g,float b,float a) {
    std::lock_guard<std::mutex> lk(g_mu);
    return locked_call(V_F32_F32_F32_F32, SLOT_CLEAR_COLOR,
                       {f32bits(r),f32bits(g),f32bits(b),f32bits(a)}, nullptr);
}
int tgb_clear(uint32_t mask) {
    std::lock_guard<std::mutex> lk(g_mu);
    return locked_call(V_U32, SLOT_CLEAR, {mask,0,0,0}, nullptr);
}
int tgb_viewport(int x,int y,int w,int h) {
    std::lock_guard<std::mutex> lk(g_mu);
    return locked_call(V_I32_I32_I32_I32, SLOT_VIEWPORT,
                       {i32bits(x),i32bits(y),i32bits(w),i32bits(h)}, nullptr);
}
int tgb_active_texture(uint32_t u) {
    std::lock_guard<std::mutex> lk(g_mu);
    return locked_call(V_U32, SLOT_ACTIVE_TEXTURE, {u,0,0,0}, nullptr);
}
int tgb_bind_texture(uint32_t t,uint32_t tex) {
    std::lock_guard<std::mutex> lk(g_mu);
    return locked_call(V_U32_U32, SLOT_BIND_TEXTURE, {t,tex,0,0}, nullptr);
}
int tgb_uniform1i(uint32_t loc,int32_t v) {
    std::lock_guard<std::mutex> lk(g_mu);
    return locked_call(V_U32_I32, SLOT_UNIFORM1I, {loc,i32bits(v),0,0}, nullptr);
}
int tgb_use_program(uint32_t p) {
    std::lock_guard<std::mutex> lk(g_mu);
    return locked_call(V_U32, SLOT_USE_PROGRAM, {p,0,0,0}, nullptr);
}
int tgb_bind_buffer(uint32_t t,uint32_t b) {
    std::lock_guard<std::mutex> lk(g_mu);
    return locked_call(V_U32_U32, SLOT_BIND_BUFFER, {t,b,0,0}, nullptr);
}
int tgb_draw_arrays(int32_t mode,int32_t first,int32_t count) {
    std::lock_guard<std::mutex> lk(g_mu);
    return locked_call(V_I32_I32_I32, SLOT_DRAW_ARRAYS,
                       {i32bits(mode),i32bits(first),i32bits(count),0}, nullptr);
}
int tgb_enable(uint32_t cap) {
    std::lock_guard<std::mutex> lk(g_mu);
    return locked_call(V_U32, SLOT_ENABLE, {cap,0,0,0}, nullptr);
}
int tgb_disable(uint32_t cap) {
    std::lock_guard<std::mutex> lk(g_mu);
    return locked_call(V_U32, SLOT_DISABLE, {cap,0,0,0}, nullptr);
}
int tgb_get_error(uint32_t* out) {
    if (!out) return TGB_ERR_STATE;
    std::lock_guard<std::mutex> lk(g_mu);
    uint64_t q=0;
    int rc = locked_call(R_U32_V, SLOT_GET_ERROR, {0,0,0,0}, &q);
    if (rc==TGB_OK) *out = static_cast<uint32_t>(q);
    return rc;
}
int tgb_map_buffer(uint32_t target,uint32_t access,uint64_t* out) {
    if (!out) return TGB_ERR_STATE;
    std::lock_guard<std::mutex> lk(g_mu);
    return locked_call(PTR_U32_U32, SLOT_MAP_BUFFER, {target,access,0,0}, out);
}

// ---- 逃生舱 ----

uint32_t tgb_register(const char* name, uint16_t sig) {
    if (!name || !*name) return UINT32_MAX;
    std::lock_guard<std::mutex> lk(g_mu);
    const std::string key = std::to_string(sig) + "|" + name;
    auto it = g_slots.find(key);
    if (it != g_slots.end()) return it->second;
    int rc = locked_ensure();
    if (rc != TGB_OK) return UINT32_MAX;
    uint32_t slot = g_client.register_ext(static_cast<GlSig>(sig), name);
    if (slot == UINT32_MAX) return slot;
    g_slots[key] = slot;
    return slot;
}

int tgb_call(uint16_t sig, uint32_t slot, const uint32_t args[4], uint64_t* out_reply) {
    std::array<uint32_t,4> a{};
    if (args) for(int i=0;i<4;++i) a[i]=args[i];
    std::lock_guard<std::mutex> lk(g_mu);
    return locked_call(sig, slot, a, out_reply);
}

// ---- batch ----

int tgb_batch_begin(void) {
    std::lock_guard<std::mutex> lk(g_mu);
    if (g_in_batch) return TGB_ERR_STATE;
    g_batch.clear(); g_in_batch = true;
    return TGB_OK;
}
int tgb_batch_call(uint16_t sig, uint32_t slot, const uint32_t args[4]) {
    std::array<uint32_t,4> a{};
    if (args) for(int i=0;i<4;++i) a[i]=args[i];
    std::lock_guard<std::mutex> lk(g_mu);
    if (!g_in_batch) return TGB_ERR_STATE;
    return locked_call(sig, slot, a, nullptr);
}
int tgb_batch_submit(void) {
    std::lock_guard<std::mutex> lk(g_mu);
    if (!g_in_batch) return TGB_ERR_STATE;
    int rc = locked_batch_submit();
    g_batch.clear(); g_in_batch = false;
    return rc;
}
void tgb_batch_abort(void) {
    std::lock_guard<std::mutex> lk(g_mu);
    g_batch.clear(); g_in_batch = false;
}

} // extern "C"
