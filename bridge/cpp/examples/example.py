#!/usr/bin/env python3
"""Python 脚本用 ctypes 直调 SDK，零额外依赖、不用 pybind11。"""
import ctypes, os

l = ctypes.CDLL("libtgb_client.so")
l.tgb_clear_color.argtypes = [ctypes.c_float]*4
l.tgb_clear_color.restype  = ctypes.c_int
l.tgb_viewport.argtypes    = [ctypes.c_int]*4
l.tgb_viewport.restype     = ctypes.c_int
l.tgb_get_error.argtypes   = [ctypes.POINTER(ctypes.c_uint32)]
l.tgb_extensions.restype   = ctypes.c_char_p
l.tgb_table_rev.restype    = ctypes.c_uint32
l.tgb_register.argtypes    = [ctypes.c_char_p, ctypes.c_uint16]
l.tgb_register.restype     = ctypes.c_uint32
l.tgb_call.argtypes        = [ctypes.c_uint16, ctypes.c_uint32,
                              ctypes.POINTER(ctypes.c_uint32*4), ctypes.c_void_p]

assert os.environ.get("BRIDGE_SOCKET"), "先 export BRIDGE_SOCKET"

rc = l.tgb_clear_color(0.9, 0.3, 0.2, 1.0)
if rc == -2:
    raise SystemExit("GL_TABLE_REV 漂移：libbridge.so 与 libtgb_client.so 版本不同步")
assert rc == 0, f"tgb_clear_color rc={rc}"

l.tgb_viewport(0, 0, 1080, 1920)
e = ctypes.c_uint32(0)
l.tgb_get_error(ctypes.byref(e))
print("glGetError =", hex(e.value), "rev =", hex(l.tgb_table_rev()))
print("extensions:", l.tgb_extensions().decode()[:200])

# 逃生舱：运行时注册扩展，之后复用同一个 call 热路径
TGB_SIG_V_U32 = 1
slot = l.tgb_register(b"glBindVertexArrayOES", TGB_SIG_V_U32)
if slot != 0xFFFFFFFF:
    a = (ctypes.c_uint32*4)(0,0,0,0)
    l.tgb_call(TGB_SIG_V_U32, slot, ctypes.byref(a), None)
