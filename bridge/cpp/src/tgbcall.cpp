/* tgbcall：Shell 脚本用的极薄 CLI，本身不含协议逻辑，全调 SDK。
 * 用法见 tgbcall --help 或 docs/04-build.md。
 */
#include <tgb/tgb.h>
#include <tgb/glsig.h>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <string>
#include <vector>

static int usage() {
    std::fprintf(stderr,
        "tgbcall <cmd> [args...]  (BRIDGE_SOCKET 必须设置)\n"
        "  clear_color r g b a | clear mask | viewport x y w h\n"
        "  active_texture u | bind_texture target tex | uniform1i loc v\n"
        "  use_program p | bind_buffer t b | draw_arrays mode first count\n"
        "  enable cap | disable cap | get_error | map_buffer target access\n"
        "  extensions | rev | register <name> <sig> | call <sig> <slot> [4 args]\n"
        "  batch '<cmd>;<cmd>;...'  (支持 clear_color/clear/viewport/enable/disable)\n");
    return 2;
}

static uint32_t num(const char* s) { return (uint32_t)std::strtoul(s, nullptr, 0); }
static int32_t  inum(const char* s) { return (int32_t)std::strtol(s, nullptr, 0); }
static float    fnum(const char* s) { return std::strtof(s, nullptr); }

static int run_one(const std::vector<std::string>& t) {
    const std::string& c = t[0];
    auto need = [&](size_t n) { return t.size() >= n; };
    if (c=="clear_color" && need(5)) return tgb_clear_color(fnum(t[1].c_str()),fnum(t[2].c_str()),fnum(t[3].c_str()),fnum(t[4].c_str()));
    if (c=="clear" && need(2))        return tgb_clear(num(t[1].c_str()));
    if (c=="viewport" && need(5))     return tgb_viewport(inum(t[1].c_str()),inum(t[2].c_str()),inum(t[3].c_str()),inum(t[4].c_str()));
    if (c=="active_texture" && need(2)) return tgb_active_texture(num(t[1].c_str()));
    if (c=="bind_texture" && need(3)) return tgb_bind_texture(num(t[1].c_str()),num(t[2].c_str()));
    if (c=="uniform1i" && need(3))    return tgb_uniform1i(num(t[1].c_str()),inum(t[2].c_str()));
    if (c=="use_program" && need(2))  return tgb_use_program(num(t[1].c_str()));
    if (c=="bind_buffer" && need(3))  return tgb_bind_buffer(num(t[1].c_str()),num(t[2].c_str()));
    if (c=="draw_arrays" && need(4))  return tgb_draw_arrays(inum(t[1].c_str()),inum(t[2].c_str()),inum(t[3].c_str()));
    if (c=="enable" && need(2))       return tgb_enable(num(t[1].c_str()));
    if (c=="disable" && need(2))      return tgb_disable(num(t[1].c_str()));
    if (c=="get_error") {
        uint32_t e=0; int rc=tgb_get_error(&e);
        if (rc==TGB_OK) std::printf("0x%04X\n", e);
        return rc;
    }
    if (c=="map_buffer" && need(3)) {
        uint64_t p=0; int rc=tgb_map_buffer(num(t[1].c_str()),num(t[2].c_str()),&p);
        if (rc==TGB_OK) std::printf("0x%llX\n",(unsigned long long)p);
        return rc;
    }
    if (c=="extensions") { std::printf("%s\n", tgb_extensions()); return TGB_OK; }
    if (c=="rev") { std::printf("0x%08X base=%u\n", tgb_table_rev(), tgb_static_base()); return TGB_OK; }
    if (c=="register" && need(3)) {
        uint32_t s=tgb_register(t[1].c_str(),(uint16_t)num(t[2].c_str()));
        if (s==UINT32_MAX) return TGB_ERR_SLOT;
        std::printf("%u\n",s); return TGB_OK;
    }
    if (c=="call" && need(3)) {
        uint32_t a[4]={0,0,0,0};
        for (size_t i=3;i<t.size()&&i<7;++i) a[i-3]=num(t[i].c_str());
        return tgb_call((uint16_t)num(t[1].c_str()),num(t[2].c_str()),a,nullptr);
    }
    return usage();
}

int main(int argc, char** argv) {
    if (argc < 2) return usage();

    /* 入口统一握手：让 `tgbcall rev` 真的能当漂移检测用 */
    if (int rc = tgb_init(nullptr); rc != TGB_OK) {
        std::fprintf(stderr, "tgb_init failed: %d (检查 BRIDGE_SOCKET / GL_TABLE_REV)\n", rc);
        return -rc;
    }

    std::vector<std::string> t;
    for (int i=1;i<argc;++i) t.emplace_back(argv[i]);

    if (t[0]=="batch" && argc>=3) {
        std::string s=argv[2];
        if (int rc=tgb_batch_begin(); rc!=TGB_OK) return -rc;
        size_t start=0;
        while (start<=s.size()) {
            size_t e=s.find(';',start);
            std::string part=s.substr(start, e==std::string::npos?std::string::npos:e-start);
            std::vector<std::string> w; char* save=nullptr;
            for (char* p=strtok_r(const_cast<char*>(part.data())," \t",&save); p;
                 p=strtok_r(nullptr," \t",&save)) w.emplace_back(p);
            if (!w.empty()) {
                int rc=run_one(w);
                if (rc!=TGB_OK) {
                    tgb_batch_abort();
                    std::fprintf(stderr,"batch item failed: %d\n",rc);
                    return -rc;
                }
            }
            if (e==std::string::npos) break;
            start=e+1;
        }
        return -tgb_batch_submit();
    }
    return -run_one(t);
}
