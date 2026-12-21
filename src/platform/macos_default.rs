//! macOS: which app opens a file type by default (Launch Services).
//!
//! Everything goes through NSWorkspace and UTType (macOS 12+): the old Launch Services C
//! functions are ignored (setting) or out of date (reading) on current macOS. No new crate:
//! plain msg_send.
//!
//! Setting is asynchronous: macOS first asks the user in its own dialog (one per type), and
//! the change lands only after they agree. So the caller reads the state again later.

use std::ffi::c_void;

use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject};
use objc2_foundation::{NSString, NSURL};

type CFStringRef = *const c_void;

#[link(name = "UniformTypeIdentifiers", kind = "framework")]
unsafe extern "C" {}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFBundleGetMainBundle() -> *const c_void;
    fn CFBundleGetIdentifier(bundle: *const c_void) -> CFStringRef;
}

/// The running app's bundle id, or None when it does not run from an .app bundle.
pub fn own_bundle_id() -> Option<String> {
    // SAFETY: plain CoreFoundation getters; the identifier follows the Get rule (not owned),
    // so it is copied into a String without releasing it.
    unsafe {
        let bundle = CFBundleGetMainBundle();
        if bundle.is_null() {
            return None;
        }
        let id = CFBundleGetIdentifier(bundle);
        if id.is_null() {
            return None;
        }
        Some((*(id as *const NSString)).to_string())
    }
}

/// The system can read and set default apps by content type (macOS 12+). On older systems
/// these NSWorkspace methods are missing, and calling them would abort the app.
pub fn supported() -> bool {
    let Some(workspace) = workspace() else {
        return false;
    };
    // SAFETY: respondsToSelector: is an NSObject method; the workspace is never nil.
    unsafe {
        let read: bool = msg_send![
            workspace,
            respondsToSelector: objc2::sel!(URLForApplicationToOpenContentType:)
        ];
        let set: bool = msg_send![
            workspace,
            respondsToSelector: objc2::sel!(setDefaultApplicationAtURL:toOpenContentType:completionHandler:)
        ];
        read && set && AnyClass::get(c"UTType").is_some()
    }
}

fn workspace() -> Option<*mut AnyObject> {
    let class = AnyClass::get(c"NSWorkspace")?;
    // SAFETY: sharedWorkspace is a documented class method and never returns nil.
    Some(unsafe { msg_send![class, sharedWorkspace] })
}

/// The system's type identifier for a file extension ("jpg" → "public.jpeg"). Unknown
/// extensions get a made-up "dyn." identifier.
pub fn content_type(ext: &str) -> Option<String> {
    let class = AnyClass::get(c"UTType")?;
    let ext = NSString::from_str(ext);
    // SAFETY: documented UTType methods; the type is autoreleased (or nil) and only used
    // within this call, the identifier is retained by `Retained`.
    unsafe {
        let kind: *mut AnyObject = msg_send![class, typeWithFilenameExtension: &*ext];
        if kind.is_null() {
            return None;
        }
        let id: Option<Retained<NSString>> = msg_send![kind, identifier];
        id.map(|s| s.to_string())
    }
}

/// The UTType object for an identifier (autoreleased), or null.
fn ut_type(content_type: &str) -> *mut AnyObject {
    let Some(class) = AnyClass::get(c"UTType") else {
        return std::ptr::null_mut();
    };
    let id = NSString::from_str(content_type);
    // SAFETY: documented class method; returns an autoreleased UTType or nil.
    unsafe { msg_send![class, typeWithIdentifier: &*id] }
}

/// The bundle id of the app that opens this type by default, if any.
pub fn default_handler(content_type: &str) -> Option<String> {
    let workspace = workspace()?;
    let kind = ut_type(content_type);
    if kind.is_null() {
        return None;
    }
    let bundle_class = AnyClass::get(c"NSBundle")?;
    // SAFETY: documented NSWorkspace/NSBundle methods; nil results are handled by Option.
    unsafe {
        let url: Option<Retained<NSURL>> =
            msg_send![workspace, URLForApplicationToOpenContentType: kind];
        let url = url?;
        let bundle: *mut AnyObject = msg_send![bundle_class, bundleWithURL: &*url];
        if bundle.is_null() {
            return None;
        }
        let id: Option<Retained<NSString>> = msg_send![bundle, bundleIdentifier];
        id.map(|s| s.to_string())
    }
}

/// The location of an installed app from its bundle id.
fn app_url(bundle_id: &str) -> Option<Retained<NSURL>> {
    let workspace = workspace()?;
    let id = NSString::from_str(bundle_id);
    // SAFETY: documented NSWorkspace method; an autoreleased NSURL or nil.
    unsafe { msg_send![workspace, URLForApplicationWithBundleIdentifier: &*id] }
}

/// Asks the system to make `bundle_id` the default app for this type. True when the request
/// went out; macOS asks the user first, so the change lands later (or not at all).
pub fn set_default_handler(content_type: &str, bundle_id: &str) -> bool {
    let Some(workspace) = workspace() else {
        return false;
    };
    let Some(app) = app_url(bundle_id) else {
        log::warn!("default app: {bundle_id} is not installed");
        return false;
    };
    let kind = ut_type(content_type);
    if kind.is_null() {
        return false;
    }
    let none: *mut AnyObject = std::ptr::null_mut();
    // SAFETY: documented method (macOS 12+); the completion handler is nullable.
    unsafe {
        let _: () = msg_send![
            workspace,
            setDefaultApplicationAtURL: &*app,
            toOpenContentType: kind,
            completionHandler: none
        ];
    }
    true
}

/// The name of an installed app, from its bundle id ("com.apple.Preview" → "Preview").
pub fn app_name(bundle_id: &str) -> Option<String> {
    let path = app_url(bundle_id)?.path()?.to_string();
    let name = std::path::Path::new(&path)
        .file_stem()?
        .to_string_lossy()
        .into_owned();
    Some(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extensions_map_to_system_types() {
        assert_eq!(content_type("jpg").as_deref(), Some("public.jpeg"));
        assert_eq!(content_type("png").as_deref(), Some("public.png"));
        assert!(
            content_type("nincs-ilyen-kiterjesztes")
                .unwrap()
                .starts_with("dyn.")
        );
        assert_eq!(app_name("com.apple.Preview").as_deref(), Some("Preview"));
        assert!(supported());
    }
}
