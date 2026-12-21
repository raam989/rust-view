//! macOS printing: an `NSView` that draws the picture, run through `NSPrintOperation`.
//!
//! No `objc2-app-kit` crate: the classes are used through `msg_send!`, the same way as in
//! `macos.rs`. The view class is made at run time (`ClassBuilder`) because the picture's
//! place depends on the paper the user picks in the system's window, so it is worked out when
//! AppKit asks the view about its pages.

use std::ffi::c_void;
use std::path::Path;
use std::sync::{Mutex, OnceLock};

use objc2::rc::{Allocated, Retained};
use objc2::runtime::{AnyClass, AnyObject, Bool, ClassBuilder, Sel};
use objc2::{msg_send, sel};
use objc2_foundation::{NSPoint, NSRange, NSRect, NSSize, NSString};

use crate::print::layout::{self, PrintOptions};

/// Space kept free around the picture, in points (about 1 cm).
const MARGIN: f64 = 28.0;

/// The picture being printed (the view reads it when drawing).
struct Job {
    png: Vec<u8>,
    size: (u32, u32),
    dpi: Option<f32>,
    options: PrintOptions,
}

static JOB: Mutex<Option<Job>> = Mutex::new(None);

thread_local! {
    static IMAGE: std::cell::RefCell<Option<Retained<AnyObject>>> =
        const { std::cell::RefCell::new(None) };
}

fn printable(paper: NSSize) -> NSSize {
    NSSize {
        width: (paper.width - 2.0 * MARGIN).max(1.0),
        height: (paper.height - 2.0 * MARGIN).max(1.0),
    }
}

/// The current print operation's paper (points), orientation included.
fn current_paper() -> Option<NSSize> {
    let op: Option<Retained<AnyObject>> =
        unsafe { msg_send![objc2::class!(NSPrintOperation), currentOperation] };
    let info: Retained<AnyObject> = unsafe { msg_send![&*op?, printInfo] };
    Some(unsafe { msg_send![&*info, paperSize] })
}

extern "C-unwind" fn knows_page_range(this: &AnyObject, _: Sel, range: *mut NSRange) -> Bool {
    if let Some(paper) = current_paper() {
        let _: () = unsafe { msg_send![this, setFrameSize: printable(paper)] };
    }
    if !range.is_null() {
        // SAFETY: AppKit passes a valid out pointer.
        unsafe { *range = NSRange::new(1, 1) };
    }
    Bool::YES
}

extern "C-unwind" fn rect_for_page(this: &AnyObject, _: Sel, _page: isize) -> NSRect {
    unsafe { msg_send![this, bounds] }
}

extern "C-unwind" fn draw_rect(this: &AnyObject, _: Sel, _dirty: NSRect) {
    let bounds: NSRect = unsafe { msg_send![this, bounds] };
    let guard = JOB.lock().unwrap_or_else(|e| e.into_inner());
    let Some(job) = guard.as_ref() else { return };
    let area = (bounds.size.width as f32, bounds.size.height as f32);
    let Some(p) = layout::place(area, job.size, job.dpi, job.options) else {
        return;
    };
    let rect = NSRect {
        origin: NSPoint {
            x: f64::from(p.x),
            y: bounds.size.height - f64::from(p.y) - f64::from(p.h),
        },
        size: NSSize {
            width: f64::from(p.w),
            height: f64::from(p.h),
        },
    };
    let cached = IMAGE.with(|c| c.borrow().clone());
    let Some(image) = cached.or_else(|| ns_image(&job.png)) else {
        return;
    };
    let zero = NSRect {
        origin: NSPoint { x: 0.0, y: 0.0 },
        size: NSSize {
            width: 0.0,
            height: 0.0,
        },
    };
    const SOURCE_OVER: usize = 2;
    let _: () = unsafe {
        msg_send![&*image, drawInRect: rect, fromRect: zero, operation: SOURCE_OVER, fraction: 1.0f64]
    };
}

fn ns_image(png: &[u8]) -> Option<Retained<AnyObject>> {
    let data: Retained<AnyObject> = unsafe {
        msg_send![objc2::class!(NSData), dataWithBytes: png.as_ptr().cast::<c_void>(), length: png.len()]
    };
    let alloc: Allocated<AnyObject> = unsafe { msg_send![objc2::class!(NSImage), alloc] };
    unsafe { msg_send![alloc, initWithData: &*data] }
}

fn view_class() -> Option<&'static AnyClass> {
    static CLASS: OnceLock<Option<&'static AnyClass>> = OnceLock::new();
    *CLASS.get_or_init(|| {
        let superclass = AnyClass::get(c"NSView")?;
        let mut builder = ClassBuilder::new(c"RustViewPrintView", superclass)?;
        // SAFETY: the signatures match the NSView methods they override.
        unsafe {
            builder.add_method(
                sel!(knowsPageRange:),
                knows_page_range as extern "C-unwind" fn(_, _, _) -> _,
            );
            builder.add_method(
                sel!(rectForPage:),
                rect_for_page as extern "C-unwind" fn(_, _, _) -> _,
            );
            builder.add_method(sel!(drawRect:), draw_rect as extern "C-unwind" fn(_, _, _));
        }
        Some(builder.register())
    })
}

fn new_print_info(landscape: bool) -> Retained<AnyObject> {
    let shared: Retained<AnyObject> =
        unsafe { msg_send![objc2::class!(NSPrintInfo), sharedPrintInfo] };
    let info: Retained<AnyObject> = unsafe { msg_send![&*shared, copy] };
    // NSPaperOrientationPortrait = 0, Landscape = 1.
    let orientation: isize = isize::from(landscape);
    let _: () = unsafe { msg_send![&*info, setOrientation: orientation] };
    let _: () = unsafe { msg_send![&*info, setLeftMargin: MARGIN] };
    let _: () = unsafe { msg_send![&*info, setRightMargin: MARGIN] };
    let _: () = unsafe { msg_send![&*info, setTopMargin: MARGIN] };
    let _: () = unsafe { msg_send![&*info, setBottomMargin: MARGIN] };
    info
}

/// The printable area (width, height in points) of the default paper, for the preview note.
pub fn default_area(landscape: bool) -> (f32, f32) {
    let info = new_print_info(landscape);
    let paper: NSSize = unsafe { msg_send![&*info, paperSize] };
    let a = printable(paper);
    (a.width as f32, a.height as f32)
}

/// Runs the print operation. `save_to`: no window, the result goes to this PDF (for checks);
/// else the system's print window opens (modal) and the user decides.
/// Returns whether something was printed / saved. Main thread only.
pub fn print(
    png: Vec<u8>,
    size: (u32, u32),
    dpi: Option<f32>,
    options: PrintOptions,
    save_to: Option<&Path>,
) -> Result<bool, String> {
    let class = view_class().ok_or("cannot make the print view")?;
    IMAGE.with(|c| *c.borrow_mut() = ns_image(&png));
    *JOB.lock().unwrap_or_else(|e| e.into_inner()) = Some(Job {
        png,
        size,
        dpi,
        options,
    });
    let info = new_print_info(size.0 > size.1);
    if let Some(path) = save_to {
        let disposition = NSString::from_str("NSPrintSaveJob");
        let _: () = unsafe { msg_send![&*info, setJobDisposition: &*disposition] };
        let url: Retained<AnyObject> = unsafe {
            msg_send![objc2::class!(NSURL), fileURLWithPath: &*NSString::from_str(&path.to_string_lossy())]
        };
        let dict: Retained<AnyObject> = unsafe { msg_send![&*info, dictionary] };
        let key = NSString::from_str("NSJobSavingURL");
        let _: () = unsafe { msg_send![&*dict, setObject: &*url, forKey: &*key] };
    }
    let frame = NSRect {
        origin: NSPoint { x: 0.0, y: 0.0 },
        size: NSSize {
            width: 100.0,
            height: 100.0,
        },
    };
    let alloc: Allocated<AnyObject> = unsafe { msg_send![class, alloc] };
    let view: Retained<AnyObject> = unsafe { msg_send![alloc, initWithFrame: frame] };
    let op: Retained<AnyObject> = unsafe {
        msg_send![objc2::class!(NSPrintOperation), printOperationWithView: &*view, printInfo: &*info]
    };
    let panels = Bool::new(save_to.is_none());
    let _: () = unsafe { msg_send![&*op, setShowsPrintPanel: panels] };
    let _: () = unsafe { msg_send![&*op, setShowsProgressPanel: panels] };
    let ok: Bool = unsafe { msg_send![&*op, runOperation] };
    *JOB.lock().unwrap_or_else(|e| e.into_inner()) = None;
    IMAGE.with(|c| *c.borrow_mut() = None);
    Ok(ok.as_bool())
}
