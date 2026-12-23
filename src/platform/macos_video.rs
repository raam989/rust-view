//! macOS parts of video playback: where libmpv is, and OpenGL function lookup for mpv.

use std::ffi::{CStr, c_char, c_void};
use std::sync::OnceLock;

use libloading::Library;

/// Places to look for libmpv, in order: absolute paths only. A bare name would be resolved
/// on the system's own search paths, and could load a library from an unexpected place.
pub fn libmpv_candidates() -> Vec<String> {
    vec![
        "/opt/homebrew/lib/libmpv.2.dylib".into(),
        "/usr/local/lib/libmpv.2.dylib".into(),
        "/opt/local/lib/libmpv.2.dylib".into(),
    ]
}

/// Finds an OpenGL function by name, for mpv's renderer (called on the GL thread).
pub extern "C" fn gl_proc_address(_ctx: *mut c_void, name: *const c_char) -> *mut c_void {
    static OPENGL: OnceLock<Option<Library>> = OnceLock::new();
    let lib = OPENGL.get_or_init(|| {
        unsafe { Library::new("/System/Library/Frameworks/OpenGL.framework/OpenGL") }.ok()
    });
    let (Some(lib), false) = (lib, name.is_null()) else {
        return std::ptr::null_mut();
    };
    let name = unsafe { CStr::from_ptr(name) }.to_bytes_with_nul();
    unsafe { lib.get::<*mut c_void>(name) }
        .map(|s| *s)
        .unwrap_or(std::ptr::null_mut())
}

#[cfg(test)]
mod tests {
    #[test]
    fn libmpv_candidates_are_absolute() {
        let list = super::libmpv_candidates();
        assert!(!list.is_empty());
        for path in list {
            assert!(std::path::Path::new(&path).is_absolute(), "{path}");
        }
    }
}
