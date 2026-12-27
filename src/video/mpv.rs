//! A minimal binding to libmpv, loaded at run time (no link-time dependency).
//!
//! Only the calls the player needs. The layouts follow `mpv/client.h` and `mpv/render.h`
//! (client API 2.x).

use std::ffi::{CStr, CString, c_char, c_double, c_int, c_void};
use std::sync::Arc;

use libloading::Library;

pub const FORMAT_FLAG: c_int = 3;
pub const FORMAT_INT64: c_int = 4;
pub const FORMAT_DOUBLE: c_int = 5;

pub const EVENT_NONE: c_int = 0;
pub const EVENT_SHUTDOWN: c_int = 1;
pub const EVENT_END_FILE: c_int = 7;
pub const EVENT_FILE_LOADED: c_int = 8;
pub const EVENT_PROPERTY_CHANGE: c_int = 22;

pub const END_FILE_REASON_ERROR: c_int = 4;

const RENDER_PARAM_INVALID: c_int = 0;
const RENDER_PARAM_API_TYPE: c_int = 1;
const RENDER_PARAM_OPENGL_INIT_PARAMS: c_int = 2;
const RENDER_PARAM_OPENGL_FBO: c_int = 3;
const RENDER_PARAM_FLIP_Y: c_int = 4;
const RENDER_UPDATE_FRAME: u64 = 1;

#[repr(C)]
pub struct RawEvent {
    pub event_id: c_int,
    pub error: c_int,
    pub reply_userdata: u64,
    pub data: *mut c_void,
}

#[repr(C)]
pub struct RawEventProperty {
    pub name: *const c_char,
    pub format: c_int,
    pub data: *mut c_void,
}

#[repr(C)]
pub struct RawEventEndFile {
    pub reason: c_int,
    pub error: c_int,
}

#[repr(C)]
struct RenderParam {
    kind: c_int,
    data: *mut c_void,
}

#[repr(C)]
struct OpenGlInitParams {
    get_proc_address: extern "C" fn(*mut c_void, *const c_char) -> *mut c_void,
    get_proc_address_ctx: *mut c_void,
}

#[repr(C)]
struct OpenGlFbo {
    fbo: c_int,
    w: c_int,
    h: c_int,
    internal_format: c_int,
}

type Handle = c_void;
type RenderContext = c_void;
type Callback = extern "C" fn(*mut c_void);

/// The libmpv functions we use, looked up once.
struct Api {
    create: unsafe extern "C" fn() -> *mut Handle,
    initialize: unsafe extern "C" fn(*mut Handle) -> c_int,
    terminate_destroy: unsafe extern "C" fn(*mut Handle),
    set_option_string: unsafe extern "C" fn(*mut Handle, *const c_char, *const c_char) -> c_int,
    command: unsafe extern "C" fn(*mut Handle, *mut *const c_char) -> c_int,
    set_property: unsafe extern "C" fn(*mut Handle, *const c_char, c_int, *mut c_void) -> c_int,
    observe_property: unsafe extern "C" fn(*mut Handle, u64, *const c_char, c_int) -> c_int,
    unobserve_property: unsafe extern "C" fn(*mut Handle, u64) -> c_int,
    wait_event: unsafe extern "C" fn(*mut Handle, c_double) -> *mut RawEvent,
    set_wakeup_callback: unsafe extern "C" fn(*mut Handle, Callback, *mut c_void),
    error_string: unsafe extern "C" fn(c_int) -> *const c_char,
    render_context_create:
        unsafe extern "C" fn(*mut *mut RenderContext, *mut Handle, *mut RenderParam) -> c_int,
    render_context_set_update_callback:
        unsafe extern "C" fn(*mut RenderContext, Callback, *mut c_void),
    render_context_update: unsafe extern "C" fn(*mut RenderContext) -> u64,
    render_context_render: unsafe extern "C" fn(*mut RenderContext, *mut RenderParam) -> c_int,
    render_context_free: unsafe extern "C" fn(*mut RenderContext),
    // Keeps the library loaded while the function pointers above are in use.
    _lib: Library,
}

impl Api {
    fn load(lib: Library) -> Result<Self, String> {
        unsafe fn sym<T: Copy>(lib: &Library, name: &[u8]) -> Result<T, String> {
            unsafe { lib.get::<T>(name) }
                .map(|s| *s)
                .map_err(|e| format!("{}: {e}", String::from_utf8_lossy(name)))
        }
        unsafe {
            Ok(Self {
                create: sym(&lib, b"mpv_create\0")?,
                initialize: sym(&lib, b"mpv_initialize\0")?,
                terminate_destroy: sym(&lib, b"mpv_terminate_destroy\0")?,
                set_option_string: sym(&lib, b"mpv_set_option_string\0")?,
                command: sym(&lib, b"mpv_command\0")?,
                set_property: sym(&lib, b"mpv_set_property\0")?,
                observe_property: sym(&lib, b"mpv_observe_property\0")?,
                unobserve_property: sym(&lib, b"mpv_unobserve_property\0")?,
                wait_event: sym(&lib, b"mpv_wait_event\0")?,
                set_wakeup_callback: sym(&lib, b"mpv_set_wakeup_callback\0")?,
                error_string: sym(&lib, b"mpv_error_string\0")?,
                render_context_create: sym(&lib, b"mpv_render_context_create\0")?,
                render_context_set_update_callback: sym(
                    &lib,
                    b"mpv_render_context_set_update_callback\0",
                )?,
                render_context_update: sym(&lib, b"mpv_render_context_update\0")?,
                render_context_render: sym(&lib, b"mpv_render_context_render\0")?,
                render_context_free: sym(&lib, b"mpv_render_context_free\0")?,
                _lib: lib,
            })
        }
    }

    fn error(&self, code: c_int) -> String {
        let text = unsafe { CStr::from_ptr((self.error_string)(code)) };
        format!("{} ({code})", text.to_string_lossy())
    }
}

/// One mpv player instance. Its methods may be called from any thread (libmpv is
/// thread safe), except the render context, which belongs to the GL thread.
pub struct Mpv {
    api: Arc<Api>,
    handle: *mut Handle,
}

// SAFETY: the mpv client API is thread safe for every function used here
// (see "Thread safety" in client.h); the handle is only destroyed in Drop.
unsafe impl Send for Mpv {}
unsafe impl Sync for Mpv {}

/// A property change or other event, copied out of mpv's memory.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    FileLoaded,
    /// The file ended; `error` is set if it could not be played.
    EndFile {
        error: Option<String>,
    },
    Double(String, f64),
    Int(String, i64),
    Flag(String, bool),
    /// The property has no value now (e.g. duration before loading).
    Unset(String),
    Shutdown,
}

impl Mpv {
    /// Loads libmpv from the first path that works and creates an initialized player.
    /// `options` are set before initialization (name, value).
    pub fn load(candidates: &[String], options: &[(&str, &str)]) -> Result<Self, String> {
        let (path, lib) = candidates
            .iter()
            .find_map(|p| Some((p, unsafe { Library::new(p) }.ok()?)))
            .ok_or_else(|| format!("libmpv not found (tried {})", candidates.join(", ")))?;
        log::info!("libmpv loaded from {path}");
        let api = Arc::new(Api::load(lib)?);
        let handle = unsafe { (api.create)() };
        if handle.is_null() {
            return Err("mpv_create failed".into());
        }
        let mpv = Self { api, handle };
        for (name, value) in options {
            mpv.set_option(name, value)?;
        }
        let rc = unsafe { (mpv.api.initialize)(mpv.handle) };
        if rc < 0 {
            return Err(format!("mpv_initialize: {}", mpv.api.error(rc)));
        }
        Ok(mpv)
    }

    fn set_option(&self, name: &str, value: &str) -> Result<(), String> {
        let (n, v) = (cstr(name), cstr(value));
        let rc = unsafe { (self.api.set_option_string)(self.handle, n.as_ptr(), v.as_ptr()) };
        if rc < 0 {
            return Err(format!("option {name}={value}: {}", self.api.error(rc)));
        }
        Ok(())
    }

    /// Runs an mpv command, e.g. `["loadfile", path]`.
    pub fn command(&self, args: &[&str]) -> Result<(), String> {
        let owned: Vec<CString> = args.iter().map(|a| cstr(a)).collect();
        let mut ptrs: Vec<*const c_char> = owned.iter().map(|c| c.as_ptr()).collect();
        ptrs.push(std::ptr::null());
        let rc = unsafe { (self.api.command)(self.handle, ptrs.as_mut_ptr()) };
        if rc < 0 {
            return Err(format!("{args:?}: {}", self.api.error(rc)));
        }
        Ok(())
    }

    pub fn set_flag(&self, name: &str, value: bool) {
        let mut v: c_int = value.into();
        self.set(name, FORMAT_FLAG, (&raw mut v).cast());
    }

    pub fn set_double(&self, name: &str, value: f64) {
        let mut v: c_double = value;
        self.set(name, FORMAT_DOUBLE, (&raw mut v).cast());
    }

    fn set(&self, name: &str, format: c_int, data: *mut c_void) {
        let n = cstr(name);
        let rc = unsafe { (self.api.set_property)(self.handle, n.as_ptr(), format, data) };
        if rc < 0 {
            log::warn!("mpv set {name}: {}", self.api.error(rc));
        }
    }

    /// Reports changes of `name` as events (format: `FORMAT_DOUBLE`, `FORMAT_FLAG`...).
    pub fn observe(&self, name: &str, format: c_int) {
        let n = cstr(name);
        unsafe { (self.api.observe_property)(self.handle, 0, n.as_ptr(), format) };
    }

    /// Observes these properties afresh: mpv reports the present value of each once more,
    /// even if it has not changed.
    pub fn observe_again(&self, properties: &[(&str, c_int)]) {
        const GROUP: u64 = 1;
        unsafe { (self.api.unobserve_property)(self.handle, GROUP) };
        for (name, format) in properties {
            let n = cstr(name);
            unsafe { (self.api.observe_property)(self.handle, GROUP, n.as_ptr(), *format) };
        }
    }

    /// `callback` runs on an mpv thread whenever new events are waiting.
    pub fn set_wakeup_callback(&self, callback: Callback) {
        unsafe { (self.api.set_wakeup_callback)(self.handle, callback, std::ptr::null_mut()) };
    }

    /// The next waiting event, without blocking. None when there is none.
    pub fn poll_event(&self) -> Option<Event> {
        loop {
            // SAFETY: the returned event stays valid until the next wait_event call.
            let raw = unsafe { &*(self.api.wait_event)(self.handle, 0.0) };
            let event = match raw.event_id {
                EVENT_NONE => return None,
                EVENT_SHUTDOWN => Event::Shutdown,
                EVENT_FILE_LOADED => Event::FileLoaded,
                EVENT_END_FILE => {
                    let end = unsafe { &*(raw.data as *const RawEventEndFile) };
                    let error =
                        (end.reason == END_FILE_REASON_ERROR).then(|| self.api.error(end.error));
                    Event::EndFile { error }
                }
                EVENT_PROPERTY_CHANGE => {
                    let p = unsafe { &*(raw.data as *const RawEventProperty) };
                    let name = unsafe { CStr::from_ptr(p.name) }
                        .to_string_lossy()
                        .into_owned();
                    if p.data.is_null() {
                        Event::Unset(name)
                    } else {
                        // SAFETY: `format` says what `data` points to.
                        match p.format {
                            FORMAT_DOUBLE => {
                                Event::Double(name, unsafe { *(p.data as *const f64) })
                            }
                            FORMAT_INT64 => Event::Int(name, unsafe { *(p.data as *const i64) }),
                            FORMAT_FLAG => {
                                Event::Flag(name, unsafe { *(p.data as *const c_int) } != 0)
                            }
                            _ => Event::Unset(name),
                        }
                    }
                }
                _ => continue, // events we do not use
            };
            return Some(event);
        }
    }

    /// Creates the OpenGL render context. Call on the GL thread with the context current.
    /// `get_proc_address` finds OpenGL functions by name.
    pub fn create_render_context(
        &self,
        get_proc_address: extern "C" fn(*mut c_void, *const c_char) -> *mut c_void,
        update: Callback,
    ) -> Result<Renderer, String> {
        let mut api_type = *b"opengl\0";
        let mut init = OpenGlInitParams {
            get_proc_address,
            get_proc_address_ctx: std::ptr::null_mut(),
        };
        let mut params = [
            RenderParam {
                kind: RENDER_PARAM_API_TYPE,
                data: api_type.as_mut_ptr().cast(),
            },
            RenderParam {
                kind: RENDER_PARAM_OPENGL_INIT_PARAMS,
                data: (&raw mut init).cast(),
            },
            RenderParam {
                kind: RENDER_PARAM_INVALID,
                data: std::ptr::null_mut(),
            },
        ];
        let mut ctx: *mut RenderContext = std::ptr::null_mut();
        let rc = unsafe {
            (self.api.render_context_create)(&raw mut ctx, self.handle, params.as_mut_ptr())
        };
        if rc < 0 || ctx.is_null() {
            return Err(format!("mpv_render_context_create: {}", self.api.error(rc)));
        }
        unsafe { (self.api.render_context_set_update_callback)(ctx, update, std::ptr::null_mut()) };
        Ok(Renderer {
            api: Arc::clone(&self.api),
            ctx,
        })
    }
}

impl Drop for Mpv {
    fn drop(&mut self) {
        unsafe { (self.api.terminate_destroy)(self.handle) };
    }
}

/// The OpenGL render context. Must only be used (and dropped) on the GL thread,
/// and dropped before the `Mpv` it came from.
pub struct Renderer {
    api: Arc<Api>,
    ctx: *mut RenderContext,
}

// SAFETY: moved between threads only inside a Mutex, and only used from the GL thread
// (egui's paint callback). The pointer itself carries no thread affinity.
unsafe impl Send for Renderer {}

impl Renderer {
    /// True if mpv has a new video frame to render.
    pub fn has_new_frame(&self) -> bool {
        unsafe { (self.api.render_context_update)(self.ctx) & RENDER_UPDATE_FRAME != 0 }
    }

    /// Renders the current frame into the framebuffer object `fbo` of size `w` x `h`.
    pub fn render(&self, fbo: u32, w: i32, h: i32) {
        let mut target = OpenGlFbo {
            fbo: fbo as c_int,
            w,
            h,
            internal_format: 0,
        };
        let mut flip: c_int = 1;
        let mut params = [
            RenderParam {
                kind: RENDER_PARAM_OPENGL_FBO,
                data: (&raw mut target).cast(),
            },
            RenderParam {
                kind: RENDER_PARAM_FLIP_Y,
                data: (&raw mut flip).cast(),
            },
            RenderParam {
                kind: RENDER_PARAM_INVALID,
                data: std::ptr::null_mut(),
            },
        ];
        let rc = unsafe { (self.api.render_context_render)(self.ctx, params.as_mut_ptr()) };
        if rc < 0 {
            log::warn!("mpv render: {}", self.api.error(rc));
        }
    }
}

impl Drop for Renderer {
    fn drop(&mut self) {
        unsafe { (self.api.render_context_free)(self.ctx) };
    }
}

/// A C string; interior NUL bytes (impossible in paths from the OS) are dropped.
fn cstr(s: &str) -> CString {
    CString::new(s.replace('\0', "")).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn c_strings_never_fail() {
        assert_eq!(cstr("a\0b").as_bytes(), b"ab");
        assert_eq!(cstr("árvíztűrő").to_str().unwrap(), "árvíztűrő");
    }

    #[test]
    fn struct_layouts_match_the_c_header() {
        // mpv_event: int, int, uint64_t, void* -> 24 bytes on 64-bit.
        assert_eq!(std::mem::size_of::<RawEvent>(), 24);
        assert_eq!(std::mem::size_of::<RenderParam>(), 16);
        assert_eq!(std::mem::size_of::<OpenGlFbo>(), 16);
    }
}
