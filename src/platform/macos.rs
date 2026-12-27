//! macOS: receiving files from Finder ("Open With", double click, drop on the Dock icon).
//!
//! Finder does not pass files as arguments but sends an "open documents" Apple Event.
//! We install our own handler in `applicationWillFinishLaunching`, which is the point
//! Apple recommends: after AppKit's default handlers, before the launch event is dispatched.

use std::path::PathBuf;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject};
use objc2::{ClassType, define_class, msg_send, sel};
use objc2_foundation::{
    NSAppleEventDescriptor, NSInteger, NSNotification, NSNotificationCenter, NSString, NSURL,
};

const fn four_cc(code: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*code)
}
const K_CORE_EVENT_CLASS: u32 = four_cc(b"aevt");
const K_AE_OPEN_DOCUMENTS: u32 = four_cc(b"odoc");
const KEY_DIRECT_OBJECT: u32 = four_cc(b"----");

define_class!(
    // SAFETY: NSObject has no subclassing requirements and we implement no Drop.
    #[unsafe(super(NSObject))]
    #[name = "RustViewOpenHandler"]
    struct OpenHandler;

    impl OpenHandler {
        #[unsafe(method(willFinishLaunching:))]
        fn will_finish_launching(&self, _note: &NSNotification) {
            let manager: Retained<AnyObject> =
                unsafe { msg_send![objc2::class!(NSAppleEventManager), sharedAppleEventManager] };
            let handler: &AnyObject = self.as_ref();
            unsafe {
                let _: () = msg_send![
                    &*manager,
                    setEventHandler: handler,
                    andSelector: sel!(handleOpenDocuments:withReplyEvent:),
                    forEventClass: K_CORE_EVENT_CLASS,
                    andEventID: K_AE_OPEN_DOCUMENTS
                ];
            }
            log::info!("macOS open-documents handler installed");
        }

        #[unsafe(method(handleOpenDocuments:withReplyEvent:))]
        fn handle_open_documents(&self, event: &NSAppleEventDescriptor, _reply: &NSAppleEventDescriptor) {
            let files = files_from_event(event);
            log::info!("Apple Event odoc: {files:?}");
            crate::open_queue::push_all(files);
        }
    }
);

/// Reads the file list out of an "open documents" event.
fn files_from_event(event: &NSAppleEventDescriptor) -> Vec<PathBuf> {
    let direct: Option<Retained<NSAppleEventDescriptor>> =
        unsafe { msg_send![event, paramDescriptorForKeyword: KEY_DIRECT_OBJECT] };
    let Some(direct) = direct else {
        return Vec::new();
    };

    let count: NSInteger = unsafe { msg_send![&*direct, numberOfItems] };
    let items: Vec<Retained<NSAppleEventDescriptor>> = if count < 1 {
        vec![direct]
    } else {
        (1..=count)
            .filter_map(|i| unsafe { msg_send![&*direct, descriptorAtIndex: i] })
            .collect()
    };
    items.iter().filter_map(|d| descriptor_path(d)).collect()
}

fn descriptor_path(desc: &NSAppleEventDescriptor) -> Option<PathBuf> {
    let url: Option<Retained<NSURL>> = unsafe { msg_send![desc, fileURLValue] };
    let path: Option<Retained<NSString>> = unsafe { msg_send![&*url?, path] };
    Some(PathBuf::from(path?.to_string()))
}

/// Registers for `NSApplicationWillFinishLaunchingNotification`. Call before the event loop starts.
pub fn install_open_handler() {
    let handler: Retained<OpenHandler> = unsafe { msg_send![OpenHandler::class(), new] };
    let name = NSString::from_str("NSApplicationWillFinishLaunchingNotification");
    unsafe {
        NSNotificationCenter::defaultCenter().addObserver_selector_name_object(
            handler.as_ref(),
            sel!(willFinishLaunching:),
            Some(&name),
            None,
        );
    }
    std::mem::forget(handler);
}

/// Size of the main screen in physical pixels (points x backing scale).
pub fn screen_size_px() -> Option<[usize; 2]> {
    let screen: Option<Retained<AnyObject>> =
        unsafe { msg_send![objc2::class!(NSScreen), mainScreen] };
    let screen = screen?;
    let frame: objc2_foundation::NSRect = unsafe { msg_send![&*screen, frame] };
    let scale: f64 = unsafe { msg_send![&*screen, backingScaleFactor] };
    let w = (frame.size.width * scale).round() as usize;
    let h = (frame.size.height * scale).round() as usize;
    (w > 0 && h > 0).then_some([w, h])
}

/// The user's first preferred language, e.g. "hu-HU".
pub fn system_language() -> Option<String> {
    let languages: Option<Retained<AnyObject>> =
        unsafe { msg_send![objc2::class!(NSLocale), preferredLanguages] };
    let first: Option<Retained<NSString>> = unsafe { msg_send![&*languages?, firstObject] };
    Some(first?.to_string())
}

/// `NSEvent.keyRepeatDelay`: seconds until a held key starts repeating.
pub fn key_repeat_delay() -> f64 {
    unsafe { objc2::msg_send![objc2::class!(NSEvent), keyRepeatDelay] }
}

/// `--background`: the app starts without taking the focus from the frontmost app
/// (for automated checks while the user works elsewhere).
pub fn start_in_background(builder: &mut winit::event_loop::EventLoopBuilder<eframe::UserEvent>) {
    use winit::platform::macos::EventLoopBuilderExtMacOS;
    builder.with_activate_ignoring_other_apps(false);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn four_char_codes_match_apple_constants() {
        // Values from the Apple Event headers (AEDataModel.h / AppleEvents.h).
        assert_eq!(K_CORE_EVENT_CLASS, 0x6165_7674);
        assert_eq!(K_AE_OPEN_DOCUMENTS, 0x6f64_6f63);
        assert_eq!(KEY_DIRECT_OBJECT, 0x2d2d_2d2d);
    }
}

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOPMAssertionCreateWithName(
        assertion_type: *const std::ffi::c_void,
        level: u32,
        name: *const std::ffi::c_void,
        id: *mut u32,
    ) -> i32;
    fn IOPMAssertionRelease(id: u32) -> i32;
}

/// While alive, the display does not go to sleep and the screen saver does not start.
pub struct SleepGuard(u32);

impl SleepGuard {
    /// `reason` is shown in `pmset -g assertions`.
    pub fn new(reason: &str) -> Option<Self> {
        const ASSERTION_LEVEL_ON: u32 = 255;
        let kind = NSString::from_str("PreventUserIdleDisplaySleep");
        let name = NSString::from_str(reason);
        let mut id = 0u32;
        // SAFETY: both pointers are live NSStrings (valid CFStrings) for the call; `id` is a
        // valid out pointer.
        let result = unsafe {
            IOPMAssertionCreateWithName(
                (&*kind as *const NSString).cast(),
                ASSERTION_LEVEL_ON,
                (&*name as *const NSString).cast(),
                &mut id,
            )
        };
        (result == 0).then_some(Self(id))
    }
}

impl Drop for SleepGuard {
    fn drop(&mut self) {
        // SAFETY: `self.0` is an assertion id we created and have not released yet.
        unsafe { IOPMAssertionRelease(self.0) };
    }
}
