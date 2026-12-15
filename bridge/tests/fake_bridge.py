#!/usr/bin/env python3
"""无设备自测：模拟桥的 SOCK_SEQPACKET 服务端，验证 SDK/CLI 的协议编码。

用法：
  python3 tests/fake_bridge.py /tmp/tgb-test.sock &
  BRIDGE_SOCKET=/tmp/tgb-test.sock ./cpp/build/example
  BRIDGE_SOCKET=/tmp/tgb-test.sock ./cpp/build/tgbcall batch "..."

会打印收到的每一帧（opcode/sig/slot/len），并对 GET_CAPS / QUERY_EXTENSIONS /
REGISTER_EXT / CALL_EXT(带返回值) 给出合法应答。
"""
import os
import socket
import struct
import sys
import threading

MAGIC, VER = 0x4252, 1
HDR = struct.Struct('<HHIHHII')  # 20B
OP = dict(CALL_EXT=0x0100, BATCH=0x0101, GET_CAPS=0xFF00, CAPS=0xFF01,
          QUERY_EXTENSIONS=0xFF02, EXTENSIONS=0xFF03, REGISTER_EXT=0xFF04,
          REGISTERED=0xFF05, REPLY=0xFF06)

# 必须与 tools/gen_gl_table.py 的输出一致
sys.path.insert(0, os.path.join(os.path.dirname(__file__), '..', 'tools'))
REV = None
BASE = None
for line in open(os.path.join(os.path.dirname(__file__), '..',
                              'cpp', 'include', 'gl_table.h')):
    if 'GL_TABLE_REV =' in line:
        REV = int(line.split('=')[1].strip().rstrip('u;'), 16)
    if 'GL_STATIC_BASE =' in line:
        BASE = int(line.split('=')[1].strip().rstrip('u;'))
assert REV is not None and BASE is not None, "先跑 tools/gen_gl_table.py"

def hdr(op, sig, slot, seq, ln):
    return HDR.pack(MAGIC, VER, ln, op, sig, slot, seq)

def serve_client(c, idx):
    print(f"[client {idx}] connected", flush=True)
    try:
        while True:
            d = c.recv(65536)
            if not d or len(d) < 20:
                break
            magic, ver, ln, op, sig, slot, seq = HDR.unpack_from(d)
            payload = d[20:]
            name = next((k for k, v in OP.items() if v == op), hex(op))
            extra = ''
            if op == OP['BATCH']:
                extra = f" items={ln // 24}"
            print(f"[client {idx}] {name:18s} sig={sig:<3d} slot={slot:<4d} len={ln}{extra}", flush=True)
            assert magic == MAGIC and ver == VER and ln == len(payload)

            if op == OP['GET_CAPS']:
                c.send(hdr(OP['CAPS'], sig, slot, seq, 16)
                       + struct.pack('<IIII', BASE, REV, 0x00030002, 0))
            elif op == OP['QUERY_EXTENSIONS']:
                s = b'GL_OES_vertex_array_object GL_EXT_map_buffer_range '
                c.send(hdr(OP['EXTENSIONS'], sig, slot, seq, len(s)) + s)
            elif op == OP['REGISTER_EXT']:
                nm = payload[2:].split(b'\0')[0].decode(errors='replace')
                print(f"           register name={nm} sig={struct.unpack_from('<H', payload)[0]}", flush=True)
                c.send(hdr(OP['REGISTERED'], sig, slot, seq, 5)
                       + b'\x01' + struct.pack('<I', BASE))
            elif op == OP['CALL_EXT'] and sig == 5:  # R_U32_V (glGetError)
                c.send(hdr(OP['REPLY'], sig, slot, seq, 4) + struct.pack('<I', 0))
            elif op == OP['CALL_EXT'] and sig == 6:  # PTR_U32_U32
                c.send(hdr(OP['REPLY'], sig, slot, seq, 8) + struct.pack('<Q', 0))
    except (ConnectionResetError, BrokenPipeError, OSError):
        pass
    finally:
        print(f"[client {idx}] closed", flush=True)
        c.close()

def main():
    path = sys.argv[1] if len(sys.argv) > 1 else '/tmp/tgb-test.sock'
    try: os.unlink(path)
    except FileNotFoundError: pass
    s = socket.socket(socket.AF_UNIX, socket.SOCK_SEQPACKET)
    s.bind(path); s.listen(16)
    print(f"fake bridge on {path}  REV=0x{REV:08X} BASE={BASE}", flush=True)
    i = 0
    while True:
        c, _ = s.accept()
        i += 1
        threading.Thread(target=serve_client, args=(c, i), daemon=True).start()

if __name__ == '__main__':
    main()
