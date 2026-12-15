/*
 * libtgb_client：Termux GL Bridge 客户端 SDK（C ABI，脚本/程序通用）
 * 部署：$PREFIX/include/tgb/tgb.h + $PREFIX/lib/libtgb_client.so
 *
 * 调用方不碰 FrameHeader / seq / iovec / sendmsg / sig / slot。
 * 连接、握手、GL_TABLE_REV 漂移检测、扩展 slot 缓存、fork 重连全在库内。
 */
#ifndef TGB_TGB_H
#define TGB_TGB_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* 返回值：0 成功；负值为错误码 */
#define TGB_OK            0
#define TGB_ERR_CONNECT  -1   /* BRIDGE_SOCKET 未设 / 连不上 / 路径过长 */
#define TGB_ERR_REV      -2   /* GL_TABLE_REV 或 GL_STATIC_BASE 漂移，必须停 */
#define TGB_ERR_SLOT     -3   /* register 失败或 slot 非法 */
#define TGB_ERR_IO       -4   /* 收发帧失败 / 超时 */
#define TGB_ERR_STATE    -5   /* batch 状态机用错 / 参数为 NULL */

/* ---- 生命周期（可选；首次调用任意函数会懒连接） ---- */
/* path=NULL 时读环境变量 BRIDGE_SOCKET；显式调用可覆盖 */
int      tgb_init(const char *socket_path);
void     tgb_shutdown(void);
int      tgb_is_ready(void);

/* 只读查询：库内缓存，不产生网络往返；字符串勿 free */
uint32_t tgb_table_rev(void);
uint32_t tgb_static_base(void);
const char *tgb_extensions(void);

/* ---- 高层语义 API（推荐） ---- */
int      tgb_clear_color(float r, float g, float b, float a);
int      tgb_clear(uint32_t mask);
int      tgb_viewport(int x, int y, int w, int h);
int      tgb_active_texture(uint32_t unit);
int      tgb_bind_texture(uint32_t target, uint32_t texture);
int      tgb_uniform1i(uint32_t location, int32_t v);
int      tgb_use_program(uint32_t program);
int      tgb_bind_buffer(uint32_t target, uint32_t buffer);
int      tgb_draw_arrays(int32_t mode, int32_t first, int32_t count);
int      tgb_enable(uint32_t cap);
int      tgb_disable(uint32_t cap);

/* 带返回值的入口：库内同步等 REPLY 帧 */
int      tgb_get_error(uint32_t *out_err);
int      tgb_map_buffer(uint32_t target, uint32_t access, uint64_t *out_ptr_bits);

/* ---- 逃生舱：动态扩展与任意 call ---- */
/* 幂等 + 库内缓存 (sig,name)→slot；返回 UINT32_MAX 表示失败 */
uint32_t tgb_register(const char *gl_name, uint16_t sig);
/* sig 见 glsig.h（生成物）；out_reply 为 NULL 表示不等 REPLY */
int      tgb_call(uint16_t sig, uint32_t slot,
                  const uint32_t args[4], uint64_t *out_reply);

/* ---- 批量：一组调用塞进一条帧，桥侧原子执行完再 present ---- */
int      tgb_batch_begin(void);
int      tgb_batch_call(uint16_t sig, uint32_t slot, const uint32_t args[4]);
int      tgb_batch_submit(void);
void     tgb_batch_abort(void);

/* 常用 GL 常量（避免调用方引 GLES 头） */
#define TGB_GL_COLOR_BUFFER_BIT   0x00004000u
#define TGB_GL_DEPTH_BUFFER_BIT   0x00000100u
#define TGB_GL_TEXTURE_2D         0x0DE1u
#define TGB_GL_ARRAY_BUFFER        0x8892u
#define TGB_GL_TRIANGLES          0x0004u
#define TGB_GL_TEXTURE0           0x84C0u
#define TGB_GL_BLEND              0x0BE2u

#ifdef __cplusplus
}
#endif
#endif /* TGB_TGB_H */
