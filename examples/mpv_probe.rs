//! Probes loading libmpv at runtime (no link-time dependency).
//!
//! Run: cargo run --release --example mpv_probe

use std::ffi::{CStr, c_char, c_int, c_void};
use std::time::Instant;

use libloading::{Library, Symbol};

/// Places to look for libmpv, in order.
fn candidates() -> Vec<String> {
    let mut list = Vec::new();
    if cfg!(target_os = "macos") {
        list.push("/opt/homebrew/lib/libmpv.2.dylib".into());
        list.push("/usr/local/lib/libmpv.2.dylib".into());
        list.push("/opt/local/lib/libmpv.2.dylib".into());
    } else if cfg!(target_os = "windows") {
        list.push("libmpv-2.dll".into());
        list.push("mpv-2.dll".into());
    } else {
        list.push("libmpv.so.2".into());
        list.push("libmpv.so.1".into());
    }
    list
}

fn main() {
    let t = Instant::now();
    let Some((path, lib)) = candidates()
        .into_iter()
        .find_map(|p| unsafe { Library::new(&p) }.ok().map(|l| (p, l)))
    else {
        println!(
            "libmpv not found ({:.1} ms) -> app would show install hint",
            t.elapsed().as_secs_f64() * 1000.0
        );
        return;
    };
    let load_ms = t.elapsed().as_secs_f64() * 1000.0;

    unsafe {
        let version: Symbol<unsafe extern "C" fn() -> u64> =
            lib.get(b"mpv_client_api_version\0").unwrap();
        let create: Symbol<unsafe extern "C" fn() -> *mut c_void> =
            lib.get(b"mpv_create\0").unwrap();
        let set_option_string: Symbol<
            unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char) -> c_int,
        > = lib.get(b"mpv_set_option_string\0").unwrap();
        let initialize: Symbol<unsafe extern "C" fn(*mut c_void) -> c_int> =
            lib.get(b"mpv_initialize\0").unwrap();
        let get_property_string: Symbol<
            unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_char,
        > = lib.get(b"mpv_get_property_string\0").unwrap();
        let free: Symbol<unsafe extern "C" fn(*mut c_void)> = lib.get(b"mpv_free\0").unwrap();
        let destroy: Symbol<unsafe extern "C" fn(*mut c_void)> =
            lib.get(b"mpv_terminate_destroy\0").unwrap();
        // The render API is what embeds video into our OpenGL context.
        let has_render = lib
            .get::<unsafe extern "C" fn()>(b"mpv_render_context_create\0")
            .is_ok();

        let v = version();
        let t2 = Instant::now();
        let handle = create();
        assert!(!handle.is_null(), "mpv_create failed");
        set_option_string(handle, c"vo".as_ptr(), c"libmpv".as_ptr());
        let init = initialize(handle);
        let init_ms = t2.elapsed().as_secs_f64() * 1000.0;
        let raw = get_property_string(handle, c"mpv-version".as_ptr());
        let mpv_version = if raw.is_null() {
            "?".into()
        } else {
            CStr::from_ptr(raw).to_string_lossy().into_owned()
        };
        if !raw.is_null() {
            free(raw.cast());
        }
        destroy(handle);

        println!("loaded {path} in {load_ms:.1} ms");
        println!(
            "client API {}.{}, {mpv_version}, render API: {has_render}",
            v >> 16,
            v & 0xffff
        );
        println!("create + initialize: {init_ms:.1} ms (result {init})");
    }
}
