//! macOS screenshot support: permission check, hiding the app, running `screencapture`.

use std::ffi::c_void;

use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_core_graphics::{CGPreflightScreenCaptureAccess, CGRequestScreenCaptureAccess};

/// The app may record the screen (Screen Recording permission).
pub fn has_access() -> bool {
    CGPreflightScreenCaptureAccess()
}

/// Asks the system for the permission (shows its prompt the first time).
pub fn request_access() -> bool {
    CGRequestScreenCaptureAccess()
}

fn shared_app() -> Option<Retained<AnyObject>> {
    unsafe { msg_send![objc2::class!(NSApplication), sharedApplication] }
}

/// Hides the app (like ⌘H). Main thread only.
pub fn hide_app() {
    if let Some(app) = shared_app() {
        let nil: *const AnyObject = std::ptr::null();
        let _: () = unsafe { msg_send![&*app, hide: nil] };
    }
}

extern "C" fn unhide_now(_: *mut c_void) {
    if let Some(app) = shared_app() {
        let nil: *const AnyObject = std::ptr::null();
        let _: () = unsafe { msg_send![&*app, unhide: nil] };
    }
}

unsafe extern "C" {
    static _dispatch_main_q: c_void;
    fn dispatch_async_f(
        queue: *const c_void,
        context: *mut c_void,
        work: extern "C" fn(*mut c_void),
    );
}

/// Brings the app back, from any thread.
pub fn unhide_app() {
    // SAFETY: the main queue is a global object; `unhide_now` ignores its context.
    unsafe {
        dispatch_async_f(
            std::ptr::addr_of!(_dispatch_main_q),
            std::ptr::null_mut(),
            unhide_now,
        )
    };
}

/// Runs `/usr/sbin/screencapture` and waits for it.
pub fn run_screencapture(args: &[String]) -> std::io::Result<()> {
    std::process::Command::new("/usr/sbin/screencapture")
        .args(args)
        .status()
        .map(|_| ())
}
