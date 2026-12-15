#!/usr/bin/env bash
# 在 PC 上用 Android NDK 交叉编译客户端（产出可直接 push 到 Termux）。
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(cd "$HERE/.." && pwd)"
: "${ANDROID_NDK_HOME:?请先 export ANDROID_NDK_HOME=/path/to/android-ndk-rXX}"
API="${ANDROID_PLATFORM:-28}"
ABI="${ANDROID_ABI:-arm64-v8a}"
OUT="${OUT:-$HERE/build/android-$ABI}"

case "$ABI" in
    arm64-v8a)   TRIPLE=aarch64-linux-android;;
    armeabi-v7a) TRIPLE=armv7a-linux-androideabi;;
    x86_64)      TRIPLE=x86_64-linux-android;;
    x86)         TRIPLE=i686-linux-android;;
    *) echo "unsupported ABI: $ABI"; exit 2;;
esac

HOST="$(uname -s | tr 'A-Z' 'a-z')-x86_64"
[ -d "$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/$HOST" ] || HOST="linux-x86_64"
BIN="$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/$HOST/bin"
CXX="$BIN/${TRIPLE}${API}-clang++"
CC="$BIN/${TRIPLE}${API}-clang"
[ -x "$CXX" ] || { echo "找不到 $CXX（检查 API=$API / NDK 版本）"; exit 1; }

mkdir -p "$OUT"

"$CXX" -std=c++17 -O2 -fPIC -shared -Wall -Wextra \
    -I"$HERE/include" \
    "$HERE/src/tgb_client.cpp" "$HERE/src/bridge_client.cpp" \
    -o "$OUT/libtgb_client.so"

"$CXX" -std=c++17 -O2 -Wall -Wextra \
    -I"$HERE/include" "$HERE/src/tgbcall.cpp" \
    -L"$OUT" -ltgb_client \
    -Wl,-rpath,/data/data/com.termux/files/usr/lib \
    -o "$OUT/tgbcall"

"$CC" -std=c11 -O2 -Wall -Wextra \
    -I"$HERE/include" "$HERE/examples/example.c" \
    -L"$OUT" -ltgb_client \
    -Wl,-rpath,/data/data/com.termux/files/usr/lib \
    -o "$OUT/example"

echo "[ok] $OUT -> libtgb_client.so / tgbcall / example"
echo "部署："
echo "  adb push $OUT/libtgb_client.so /sdcard/"
echo "  # Termux 内: cp /sdcard/libtgb_client.so \$PREFIX/lib/"
echo "  # 其余同理放 \$PREFIX/bin/，头文件放 \$PREFIX/include/tgb/"
echo "注意：交叉产物 interpreter 为 /system/bin/linker64，靠 termux-exec 执行。"
