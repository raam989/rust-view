//! macOS: reading the clipboard (NSPasteboard): a copied file, or picture data with its
//! colour profile.

use std::ffi::c_void;
use std::path::PathBuf;

use objc2::msg_send;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::AnyObject;
use objc2_foundation::{NSString, NSUInteger, NSURL};

use super::ClipboardContent;

#[link(name = "AppKit", kind = "framework")]
unsafe extern "C" {}

// Uniform type identifiers (the values of NSPasteboardType...).
const FILE_URL: &str = "public.file-url";
const PNG: &str = "public.png";
const TIFF: &str = "public.tiff";

/// The general pasteboard. Main thread only.
pub fn content() -> ClipboardContent {
    autoreleasepool(|_| {
        let general: Option<Retained<AnyObject>> =
            unsafe { msg_send![objc2::class!(NSPasteboard), generalPasteboard] };
        general.map_or(ClipboardContent::Nothing, |p| read(&p))
    })
}

/// A file first: Finder also puts its icon and name next to a copied file.
fn read(pasteboard: &AnyObject) -> ClipboardContent {
    if let Some(urls) = file_urls(pasteboard) {
        return urls
            .iter()
            .filter_map(|url| file_path(url))
            .find(|p| can_open(p) && !p.is_dir())
            .map_or(ClipboardContent::Nothing, ClipboardContent::File);
    }
    [PNG, TIFF]
        .into_iter()
        .find_map(|kind| data(pasteboard, kind))
        .map_or(ClipboardContent::Nothing, ClipboardContent::Image)
}

/// The same files a drop opens: images, video, audio and the icons of EXE / DLL / ICL.
fn can_open(path: &std::path::Path) -> bool {
    crate::media::kind(path).is_some() || crate::decode::exe_icons::is_exe_path(path)
}

/// The file URLs of all items, or None if there is none.
fn file_urls(pasteboard: &AnyObject) -> Option<Vec<Retained<NSString>>> {
    let items: Option<Retained<AnyObject>> = unsafe { msg_send![pasteboard, pasteboardItems] };
    let items = items?;
    let count: NSUInteger = unsafe { msg_send![&*items, count] };
    let kind = NSString::from_str(FILE_URL);
    let urls: Vec<Retained<NSString>> = (0..count)
        .filter_map(|i| {
            let item: Retained<AnyObject> = unsafe { msg_send![&*items, objectAtIndex: i] };
            unsafe { msg_send![&*item, stringForType: &*kind] }
        })
        .collect();
    (!urls.is_empty()).then_some(urls)
}

/// The real path of a file URL, also of a file reference URL (file:///.file/id=...).
fn file_path(url: &NSString) -> Option<PathBuf> {
    let url: Option<Retained<NSURL>> =
        unsafe { msg_send![objc2::class!(NSURL), URLWithString: url] };
    let url: Option<Retained<NSURL>> = unsafe { msg_send![&*url?, filePathURL] };
    let path: Option<Retained<NSString>> = unsafe { msg_send![&*url?, path] };
    Some(PathBuf::from(path?.to_string()))
}

/// A copy of the data of type `kind`, if there is any.
fn data(pasteboard: &AnyObject, kind: &str) -> Option<Vec<u8>> {
    let kind = NSString::from_str(kind);
    let data: Option<Retained<AnyObject>> = unsafe { msg_send![pasteboard, dataForType: &*kind] };
    let data = data?;
    let len: NSUInteger = unsafe { msg_send![&*data, length] };
    let start: *const c_void = unsafe { msg_send![&*data, bytes] };
    if len == 0 || start.is_null() {
        return None;
    }
    // SAFETY: NSData holds `len` bytes at `bytes` and lives until the end of this function,
    // where they have been copied.
    Some(unsafe { std::slice::from_raw_parts(start.cast::<u8>(), len) }.to_vec())
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use objc2::runtime::Bool;
    use objc2_foundation::NSInteger;
    use unicode_normalization::UnicodeNormalization;

    use super::*;

    /// A pasteboard of our own: the tests never touch the user's clipboard.
    struct Private(Retained<AnyObject>);

    impl Private {
        fn new() -> Self {
            Private(unsafe { msg_send![objc2::class!(NSPasteboard), pasteboardWithUniqueName] })
        }

        /// Replaces the content: one item for each list of (type, data).
        fn write(&self, items: &[&[(&str, &[u8])]]) {
            let _: NSInteger = unsafe { msg_send![&*self.0, clearContents] };
            let array: Retained<AnyObject> =
                unsafe { msg_send![objc2::class!(NSMutableArray), array] };
            for types in items {
                let item: Retained<AnyObject> =
                    unsafe { msg_send![objc2::class!(NSPasteboardItem), new] };
                for (kind, bytes) in *types {
                    let ok: Bool = unsafe {
                        msg_send![
                            &*item,
                            setData: &*ns_data(bytes),
                            forType: &*NSString::from_str(kind)
                        ]
                    };
                    assert!(ok.as_bool(), "{kind}");
                }
                let _: () = unsafe { msg_send![&*array, addObject: &*item] };
            }
            let ok: Bool = unsafe { msg_send![&*self.0, writeObjects: &*array] };
            assert!(ok.as_bool());
        }
    }

    impl Drop for Private {
        fn drop(&mut self) {
            let _: () = unsafe { msg_send![&*self.0, releaseGlobally] };
        }
    }

    fn ns_data(bytes: &[u8]) -> Retained<AnyObject> {
        unsafe {
            msg_send![
                objc2::class!(NSData),
                dataWithBytes: bytes.as_ptr().cast::<c_void>(),
                length: bytes.len()
            ]
        }
    }

    fn url_of(path: &Path) -> Vec<u8> {
        let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
        let text: Retained<NSString> = unsafe { msg_send![&*url, absoluteString] };
        text.to_string().into_bytes()
    }

    #[test]
    fn a_file_wins_over_the_icon_and_the_name() {
        autoreleasepool(|_| {
            let board = Private::new();
            let url = url_of(Path::new("/tmp/kép egy.jpg"));
            assert!(url.starts_with(b"file:///"), "{url:?}");
            board.write(&[&[
                (FILE_URL, &url),
                (TIFF, b"icon"),
                ("public.utf8-plain-text", "kép egy.jpg".as_bytes()),
            ]]);
            let ClipboardContent::File(path) = read(&board.0) else {
                panic!("no file");
            };
            let composed: String = path.to_string_lossy().nfc().collect();
            assert_eq!(composed, "/tmp/kép egy.jpg");
        });
    }

    #[test]
    fn picture_data_png_before_tiff_then_nothing() {
        autoreleasepool(|_| {
            let board = Private::new();
            board.write(&[&[(TIFF, b"tiff bytes"), (PNG, b"png bytes")]]);
            assert_eq!(
                read(&board.0),
                ClipboardContent::Image(b"png bytes".to_vec())
            );
            board.write(&[&[(TIFF, b"tiff bytes")]]);
            assert_eq!(
                read(&board.0),
                ClipboardContent::Image(b"tiff bytes".to_vec())
            );
            board.write(&[&[("public.utf8-plain-text", b"just text")]]);
            assert_eq!(read(&board.0), ClipboardContent::Nothing);
        });
    }

    #[test]
    fn several_files_give_the_first_the_app_can_open() {
        autoreleasepool(|_| {
            let board = Private::new();
            let text = url_of(Path::new("/tmp/notes.txt"));
            let video = url_of(Path::new("/tmp/clip one.MP4"));
            let image = url_of(Path::new("/tmp/b.png"));
            board.write(&[
                &[(FILE_URL, &text), (TIFF, b"icon")],
                &[(FILE_URL, &video)],
                &[(FILE_URL, &image)],
            ]);
            assert_eq!(
                read(&board.0),
                ClipboardContent::File("/tmp/clip one.MP4".into())
            );
            // Only files we cannot open: not the icon either.
            board.write(&[&[(FILE_URL, &text), (TIFF, b"icon")]]);
            assert_eq!(read(&board.0), ClipboardContent::Nothing);
        });
    }

    #[test]
    fn program_files_open_for_their_icons() {
        autoreleasepool(|_| {
            let board = Private::new();
            for name in ["/tmp/Setup.EXE", "/tmp/a.dll", "/tmp/icons.icl"] {
                board.write(&[&[(FILE_URL, &url_of(Path::new(name))), (TIFF, b"icon")]]);
                assert_eq!(read(&board.0), ClipboardContent::File(name.into()));
            }
        });
    }

    #[test]
    fn a_file_reference_url_gives_the_real_path() {
        autoreleasepool(|_| {
            let dir = std::env::temp_dir().join(format!("rv clip {}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let file = dir.join("a b.jpg");
            std::fs::write(&file, b"x").unwrap();
            let url = NSURL::fileURLWithPath(&NSString::from_str(&file.to_string_lossy()));
            let reference: Option<Retained<NSURL>> = unsafe { msg_send![&*url, fileReferenceURL] };
            let text: Retained<NSString> =
                unsafe { msg_send![&*reference.unwrap(), absoluteString] };
            let text = text.to_string();
            assert!(text.contains("/.file/id="), "{text}");
            let board = Private::new();
            board.write(&[&[(FILE_URL, text.as_bytes())]]);
            let ClipboardContent::File(path) = read(&board.0) else {
                panic!("no file");
            };
            assert!(crate::platform::same_file(&path, &file), "{path:?}");
            assert!(!path.to_string_lossy().contains(".file/id="), "{path:?}");
            std::fs::remove_dir_all(&dir).unwrap();
        });
    }

    /// The TIFF macOS itself makes of a Display P3 picture keeps the profile.
    #[test]
    fn a_tiff_made_by_appkit_is_converted_like_the_file() {
        let file = crate::test_data().join("kepek/szinprofil/p3.png");
        // made by sips; a CI machine may not have it
        if !file.exists() && std::env::var_os("CI").is_some() {
            return;
        }
        autoreleasepool(|_| {
            let png = std::fs::read(&file).unwrap();
            let rep: Option<Retained<AnyObject>> = unsafe {
                msg_send![objc2::class!(NSBitmapImageRep), imageRepWithData: &*ns_data(&png)]
            };
            let tiff: Option<Retained<AnyObject>> =
                unsafe { msg_send![&*rep.unwrap(), TIFFRepresentation] };
            let board = Private::new();
            let tiff = tiff.unwrap();
            let kind = NSString::from_str(TIFF);
            let _: NSInteger = unsafe { msg_send![&*board.0, clearContents] };
            let ok: Bool = unsafe { msg_send![&*board.0, setData: &*tiff, forType: &*kind] };
            assert!(ok.as_bool());
            let ClipboardContent::Image(bytes) = read(&board.0) else {
                panic!("no picture");
            };
            assert!(
                bytes.starts_with(b"MM") || bytes.starts_with(b"II"),
                "not a TIFF"
            );
            let pasted = crate::decode::decode_bytes(bytes, None).unwrap();
            let opened = crate::decode::decode(&file, None).unwrap();
            assert_eq!(pasted.image.resolution(), opened.image.resolution());
            let worst = pasted
                .image
                .pixels()
                .iter()
                .zip(opened.image.pixels())
                .flat_map(|(a, b)| a.to_array().into_iter().zip(b.to_array()))
                .map(|(a, b)| a.abs_diff(b))
                .max();
            assert!(worst <= Some(1), "differs by {worst:?}");
        });
    }
}
