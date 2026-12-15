#!/data/data/com.termux/files/usr/bin/bash
# 在 Termux 内编译 libtgb_client.so + tgbcall，并安装到 $PREFIX。
# 用法：bash build.sh [--prefix /path/to/prefix] [--no-install]
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(cd "$HERE/.." && pwd)"
PREFIX="${PREFIX:-/data/data/com.termux/files/usr}"
CXX="${CXX:-clang++}"
INSTALL=1
while [ $# -gt 0 ]; do
    case "$1" in
        --prefix) PREFIX="$2"; shift 2;;
        --no-install) INSTALL=0; shift;;
        *) echo "unknown arg: $1"; exit 2;;
    esac
done
BUILD="$HERE/build"

[ -f "$HERE/include/gl_table.h" ] || {
    echo "缺少生成物，先跑：python3 $ROOT/tools/gen_gl_table.py"; exit 1; }

mkdir -p "$BUILD" "$PREFIX/lib" "$PREFIX/include/tgb" \
         "$PREFIX/lib/pkgconfig" "$PREFIX/bin"

# 1) 帧层 + SDK 实现 → libtgb_client.so
"$CXX" -std=c++17 -O2 -fPIC -shared -Wall -Wextra \
    -I"$HERE/include" \
    "$HERE/src/tgb_client.cpp" "$HERE/src/bridge_client.cpp" \
    -o "$BUILD/libtgb_client.so"

# 2) CLI
"$CXX" -std=c++17 -O2 -Wall -Wextra \
    -I"$HERE/include" "$HERE/src/tgbcall.cpp" \
    -L"$BUILD" -ltgb_client -Wl,-rpath,"$PREFIX/lib" \
    -o "$BUILD/tgbcall"

# 3) 示例（可选，便于现场验收）
cc -std=c11 -O2 -Wall -Wextra \
    -I"$HERE/include" "$HERE/examples/example.c" \
    -L"$BUILD" -ltgb_client -Wl,-rpath,"$PREFIX/lib" \
    -o "$BUILD/example"

if [ "$INSTALL" = 1 ]; then
    cp "$BUILD/libtgb_client.so" "$PREFIX/lib/"
    cp "$BUILD/tgbcall" "$BUILD/example" "$PREFIX/bin/"
    cp "$HERE/include/tgb/tgb.h" "$HERE/include/tgb/glsig.h" "$PREFIX/include/tgb/"
    sed "s|@PREFIX@|$PREFIX|g" "$HERE/tgb.pc.in" > "$PREFIX/lib/pkgconfig/tgb.pc"
    echo "[ok] $PREFIX/lib/libtgb_client.so"
    echo "[ok] $PREFIX/bin/{tgbcall,example}"
    echo "[ok] $PREFIX/include/tgb/{tgb.h,glsig.h}"
    echo "[ok] $PREFIX/lib/pkgconfig/tgb.pc"
else
    echo "[ok] built in $BUILD (未安装)"
fi
echo
echo "运行前： export BRIDGE_SOCKET=\$PREFIX/tmp/bridge.sock"
echo "编译自己的程序： cc app.c \$(pkg-config --cflags --libs tgb)"
