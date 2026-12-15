#!/data/data/com.termux/files/usr/bin/bash
# Shell 脚本走 tgbcall（它本身也只是 SDK 的一个调用方）
set -euo pipefail
export BRIDGE_SOCKET="${BRIDGE_SOCKET:-$PREFIX/tmp/bridge.sock}"

tgbcall rev                                  # 顺带做漂移检测
tgbcall clear_color 0.15 0.42 0.85 1.0
tgbcall viewport 0 0 1080 1920

# 一组调用一条帧原子提交
tgbcall batch "clear_color 0.9 0.3 0.2 1.0; viewport 0 0 1080 1920; clear 0x4000"

tgbcall get_error
tgbcall extensions | tr ' ' '\n' | grep -i vertex_array | head -5 || true

slot=$(tgbcall register glBindVertexArrayOES 1)   # 1 = TGB_SIG_V_U32
if [ "$slot" != "" ]; then
    tgbcall call 1 "$slot" 0 0 0 0
fi
