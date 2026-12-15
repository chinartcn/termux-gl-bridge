#!/usr/bin/env bash
# 在 PC 上用 cargo-ndk 交叉编译 libbridge.so，输出到 APK 的 jniLibs。
# 用法： bash tools/build-rust.sh <termux-app/app/src/main/jniLibs 绝对路径>
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
OUT="${1:-$ROOT/../termux-app/app/src/main/jniLibs}"
ABI="${ANDROID_ABI:-arm64-v8a}"
PLATFORM="${ANDROID_PLATFORM:-28}"

: "${ANDROID_NDK_HOME:?请先 export ANDROID_NDK_HOME=/path/to/android-ndk-rXX}"

# 前置（一次性）：
#   rustup target add aarch64-linux-android
#   cargo install cargo-ndk --locked

# ★ 单一真源：每次构建都重新生成 gl_table.h / glsig.h / gl_slots.rs / gl_table_rev.rs
python3 "$ROOT/tools/gen_gl_table.py"

cd "$ROOT/rust/bridge"
cargo ndk -t "$ABI" -P "$PLATFORM" -o "$OUT" build --release
echo "[ok] libbridge.so -> $OUT/$ABI/"
echo "[提醒] SDK 侧必须重新构建并同步部署（GL_TABLE_REV 会变）："
echo "        cd cpp && bash build.sh   # 或 bash build-cross.sh"
