//! Dedicated local LuaJIT process. Only packaged scripts are loaded. The parent
//! exchanges bounded UTF-8 JSON lines and kills this process on timeout.
#[cfg(windows)]
fn main() -> std::io::Result<()> {
    use std::{
        ffi::{c_char, c_int, c_void},
        io::{self, BufRead, Read, Write},
        ptr,
    };
    use windows_sys::Win32::System::LibraryLoader::{
        GetProcAddress, LoadLibraryW, SetDefaultDllDirectories,
        LOAD_LIBRARY_SEARCH_APPLICATION_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32,
    };
    type State = *mut c_void;
    let exe = std::env::current_exe()?;
    let src = exe.parent().unwrap().join("../src");
    if !src.join("compare.lua").is_file() {
        return Err(io::Error::other("Missing PoB2 runtime"));
    }
    std::env::set_current_dir(src)?;
    std::env::set_var(
        "LUA_PATH",
        "./?.lua;../runtime/lua/?.lua;../runtime/lua/?/init.lua",
    );
    std::env::set_var("LUA_CPATH", "../runtime/?.dll");
    std::env::remove_var("CI");
    // All FFI definitions follow the bundled x64 Lua 5.1 ABI. The module
    // stays loaded for the life of this single-threaded helper.
    unsafe {
        if SetDefaultDllDirectories(
            LOAD_LIBRARY_SEARCH_APPLICATION_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        let name: Vec<u16> = "lua51.dll\0".encode_utf16().collect();
        let module = LoadLibraryW(name.as_ptr());
        if module.is_null() {
            return Err(io::Error::last_os_error());
        }
        macro_rules! bind {
            ($name:ident, $ty:ty) => {{
                let symbol = GetProcAddress(module, concat!(stringify!($name), "\0").as_ptr())
                    .ok_or_else(io::Error::last_os_error)?;
                std::mem::transmute::<unsafe extern "system" fn() -> isize, $ty>(symbol)
            }};
        }
        let open = bind!(luaL_newstate, unsafe extern "C" fn() -> State);
        let libs = bind!(luaL_openlibs, unsafe extern "C" fn(State));
        let load = bind!(
            luaL_loadfile,
            unsafe extern "C" fn(State, *const c_char) -> c_int
        );
        let call = bind!(
            lua_pcall,
            unsafe extern "C" fn(State, c_int, c_int, c_int) -> c_int
        );
        let get = bind!(
            lua_getfield,
            unsafe extern "C" fn(State, c_int, *const c_char)
        );
        let push = bind!(
            lua_pushlstring,
            unsafe extern "C" fn(State, *const c_char, usize)
        );
        let string = bind!(
            lua_tolstring,
            unsafe extern "C" fn(State, c_int, *mut usize) -> *const u8
        );
        let clear = bind!(lua_settop, unsafe extern "C" fn(State, c_int));
        let close = bind!(lua_close, unsafe extern "C" fn(State));
        let state = open();
        if state.is_null() {
            return Err(io::Error::other("Lua allocation failed"));
        }
        libs(state);
        if load(state, c"compare.lua".as_ptr()) != 0 || call(state, 0, 0, 0) != 0 {
            return Err(io::Error::other("PoB2 initialization failed"));
        }
        let mut input = io::stdin().lock();
        let mut output = io::stdout().lock();
        let mut buf = Vec::new();
        loop {
            buf.clear();
            if input.by_ref().take(8 << 20).read_until(b'\n', &mut buf)? == 0 {
                break;
            }
            if buf.last() != Some(&b'\n') {
                break;
            }
            get(state, -10002, c"compareJson".as_ptr());
            push(state, buf.as_ptr().cast(), buf.len());
            if call(state, 1, 1, 0) != 0 {
                break;
            }
            let mut size = 0;
            let data = string(state, -1, &mut size);
            if data == ptr::null() || size > 1024 * 1024 {
                break;
            }
            output.write_all(b"@pob ")?;
            output.write_all(std::slice::from_raw_parts(data, size))?;
            output.write_all(b"\n")?;
            output.flush()?;
            clear(state, 0);
        }
        close(state);
    }
    Ok(())
}

#[cfg(not(windows))]
fn main() {
    panic!("PoB2 worker requires Windows x64");
}
