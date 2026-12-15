/* 编译： cc example.c $(pkg-config --cflags --libs tgb) -o example
 * 运行： export BRIDGE_SOCKET=$PREFIX/tmp/bridge.sock; ./example
 * 注意：没有桥接细节 —— 没有帧、没有 seq、没有 socket、没有 sig/slot。 */
#include <tgb/tgb.h>
#include <stdio.h>

int main(void) {
    if (tgb_clear_color(0.15f, 0.42f, 0.85f, 1.0f) != TGB_OK) {
        fprintf(stderr, "桥不可用（或 GL_TABLE_REV 漂移）\n");
        return 1;
    }
    tgb_viewport(0, 0, 1080, 1920);

    /* 一组调用原子提交，避免别的脚本在中间插帧 */
    tgb_batch_begin();
    tgb_enable(TGB_GL_BLEND);
    tgb_bind_texture(TGB_GL_TEXTURE_2D, 7);
    tgb_clear(TGB_GL_COLOR_BUFFER_BIT);
    tgb_batch_submit();

    uint32_t err = 0;
    if (tgb_get_error(&err) == TGB_OK) printf("glGetError = 0x%04X\n", err);
    printf("table_rev=0x%08X static_base=%u\n", tgb_table_rev(), tgb_static_base());
    return 0;
}
