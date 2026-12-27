//! macOS file operations: moving to the Trash with a way back.

use std::ffi::{CString, c_char, c_int, c_void};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use objc2_foundation::{NSFileManager, NSString, NSURL};

/// Moves `path` to the Trash and returns where it went (for undo).
pub fn trash(path: &Path) -> std::io::Result<Option<PathBuf>> {
    let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
    let manager = NSFileManager::defaultManager();
    let mut resulting = None;
    manager
        .trashItemAtURL_resultingItemURL_error(&url, Some(&mut resulting))
        .map_err(|e| std::io::Error::other(e.localizedDescription().to_string()))?;
    Ok(resulting
        .and_then(|u| u.path())
        .map(|p| PathBuf::from(p.to_string())))
}

const COPYFILE_ACL: u32 = 1 << 0;
const COPYFILE_XATTR: u32 = 1 << 2;

unsafe extern "C" {
    fn copyfile(from: *const c_char, to: *const c_char, state: *mut c_void, flags: u32) -> c_int;
}

/// Copies the extended attributes (Finder tags, quarantine, comments...) and the ACL of
/// `from` onto `to`. The content, permissions and dates of `to` stay as they are.
pub fn copy_attributes(from: &Path, to: &Path) -> std::io::Result<()> {
    let cstr = |p: &Path| {
        CString::new(p.as_os_str().as_bytes())
            .map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidInput))
    };
    let (from, to) = (cstr(from)?, cstr(to)?);
    // SAFETY: both are valid NUL-terminated strings that outlive the call; a null state
    // is allowed by copyfile(3).
    let rc = unsafe {
        copyfile(
            from.as_ptr(),
            to.as_ptr(),
            std::ptr::null_mut(),
            COPYFILE_ACL | COPYFILE_XATTR,
        )
    };
    if rc == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

/// Whether the Finder shows this folder as one file.
pub fn is_package(path: &Path) -> bool {
    let path = NSString::from_str(&path.to_string_lossy());
    objc2::rc::autoreleasepool(|_| {
        // SAFETY: NSWorkspace may be used from any thread; the selector takes a path and
        // returns a BOOL.
        unsafe {
            let workspace: *mut objc2::runtime::AnyObject =
                objc2::msg_send![objc2::class!(NSWorkspace), sharedWorkspace];
            objc2::msg_send![workspace, isFilePackageAtPath: &*path]
        }
    })
}
