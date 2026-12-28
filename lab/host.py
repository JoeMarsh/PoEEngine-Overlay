"""Persistent stdio child. Run Preview in a disposable copy with its own DLL."""
import ctypes as c
import os
from pathlib import Path
import sys
import struct

HERE = Path(__file__).resolve().parent
native = "--native" in sys.argv
output = os.fdopen(os.dup(sys.stdout.fileno()), "wb")
os.dup2(sys.stderr.fileno(), sys.stdout.fileno())
preview = HERE.parent / ".local/headless"
os.chdir(preview / "src")
folder = os.add_dll_directory(str(preview / "runtime"))
os.environ["LUA_PATH"] = "./?.lua;../runtime/lua/?.lua;../runtime/lua/?/init.lua"
os.environ["LUA_CPATH"] = "../runtime/?.dll"
dll = c.CDLL(str(preview / "runtime/lua51.dll"))
ptr, string, num = c.c_void_p, c.c_char_p, c.c_int


def bind(name, result, *args):
    fn = getattr(dll, name)
    fn.restype, fn.argtypes = result, args
    return fn


state = bind("luaL_newstate", ptr)()
bind("luaL_openlibs", None, ptr)(state)
call = bind("lua_pcall", num, ptr, num, num, num)
read = bind("lua_tolstring", string, ptr, num, ptr)
push = bind("lua_pushlstring", None, ptr, string, c.c_size_t)
get = bind("lua_getfield", None, ptr, num, string)
clear = bind("lua_settop", None, ptr, num)
load = bind("luaL_loadfile", num, ptr, string)
if load(state, os.fsencode(HERE / "compare.lua")) or call(state, 0, 0, 0):
    raise RuntimeError(read(state, -1, None))
def messages():
    if not native:
        yield from sys.stdin.buffer
        return
    while header := sys.stdin.buffer.read(4):
        size, = struct.unpack("<I", header)
        if size > 8388608:
            return
        yield sys.stdin.buffer.read(size)


for line in messages():
    get(state, -10002, b"compareJson")
    push(state, line, len(line))
    if call(state, 1, 1, 0):
        raise RuntimeError(read(state, -1, None))
    data = read(state, -1, None)
    output.write(struct.pack("<I", len(data)) + data if native else b"@pob " + data + b"\n")
    output.flush()
    clear(state, 0)
