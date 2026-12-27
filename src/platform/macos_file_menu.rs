//! macOS: the File menu (Open, Open folder, recent and favourite folders). The app hands
//! over what is in it (places.rs); this file only turns that into NSMenu items.
//! Everything here runs on the main thread.

use std::cell::OnceCell;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject};
use objc2::{ClassType, define_class, msg_send, sel};
use objc2_foundation::{NSInteger, NSString};

use crate::places::{Command, MenuItem};

const FILE_MENU_TAG: NSInteger = 0x5256_464D;

static COMMANDS: Mutex<Vec<Command>> = Mutex::new(Vec::new());
static PICKED: Mutex<Option<Command>> = Mutex::new(None);
static OPENED: AtomicBool = AtomicBool::new(false);

define_class!(
    // SAFETY: NSObject has no subclassing requirements and we implement no Drop.
    #[unsafe(super(NSObject))]
    #[name = "RustViewFileMenuHandler"]
    struct Handler;

    impl Handler {
        #[unsafe(method(pickFileItem:))]
        fn pick_file_item(&self, sender: &AnyObject) {
            let tag: NSInteger = unsafe { msg_send![sender, tag] };
            let command = COMMANDS
                .lock()
                .ok()
                .and_then(|c| c.get(usize::try_from(tag).ok()?).cloned());
            if let (Some(command), Ok(mut picked)) = (command, PICKED.lock()) {
                *picked = Some(command);
                crate::wake::wake();
            }
        }

        // Not menuNeedsUpdate: — that one is also sent when a shortcut is looked up.
        #[unsafe(method(menuWillOpen:))]
        fn menu_will_open(&self, _menu: &AnyObject) {
            OPENED.store(true, Ordering::Relaxed);
            crate::wake::wake();
        }
    }
);

thread_local! {
    static HANDLER: OnceCell<Retained<Handler>> = const { OnceCell::new() };
}

pub fn take_command() -> Option<Command> {
    PICKED.lock().ok()?.take()
}

pub fn take_opened() -> bool {
    OPENED.swap(false, Ordering::Relaxed)
}

fn main_menu() -> Option<Retained<AnyObject>> {
    let app: Retained<AnyObject> =
        unsafe { msg_send![objc2::class!(NSApplication), sharedApplication] };
    unsafe { msg_send![&*app, mainMenu] }
}

fn file_item(main_menu: &AnyObject) -> Option<Retained<AnyObject>> {
    unsafe { msg_send![main_menu, itemWithTag: FILE_MENU_TAG] }
}

fn new_menu(title: &str) -> Retained<AnyObject> {
    let title = NSString::from_str(title);
    unsafe {
        let menu: Retained<AnyObject> = msg_send![objc2::class!(NSMenu), new];
        let _: () = msg_send![&*menu, setTitle: &*title];
        // We say what is enabled.
        let _: () = msg_send![&*menu, setAutoenablesItems: false];
        menu
    }
}

fn new_item(title: &str) -> Retained<AnyObject> {
    let title = NSString::from_str(title);
    unsafe {
        let item: Retained<AnyObject> = msg_send![objc2::class!(NSMenuItem), new];
        let _: () = msg_send![&*item, setTitle: &*title];
        item
    }
}

/// Makes the menu the first time, then only refills it.
pub fn set(title: &str, items: &[MenuItem]) {
    let Some(main_menu) = main_menu() else {
        return;
    };
    HANDLER.with(|cell| {
        let handler = cell.get_or_init(|| unsafe { msg_send![Handler::class(), new] });
        let top = file_item(&main_menu).unwrap_or_else(|| {
            let top = new_item(title);
            let menu = new_menu(title);
            unsafe {
                let _: () = msg_send![&*menu, setDelegate: &**handler];
                let _: () = msg_send![&*top, setTag: FILE_MENU_TAG];
                let _: () = msg_send![&*top, setSubmenu: &*menu];
                // After the application menu.
                let _: () = msg_send![&*main_menu, insertItem: &*top, atIndex: 1 as NSInteger];
            }
            top
        });
        let text = NSString::from_str(title);
        let menu: Option<Retained<AnyObject>> = unsafe {
            let _: () = msg_send![&*top, setTitle: &*text];
            msg_send![&*top, submenu]
        };
        let (Some(menu), Ok(mut commands)) = (menu, COMMANDS.lock()) else {
            return;
        };
        unsafe {
            let _: () = msg_send![&*menu, setTitle: &*text];
            // The items (and their submenus) are released with this.
            let _: () = msg_send![&*menu, removeAllItems];
        }
        commands.clear();
        fill(&menu, items, handler, &mut commands);
        log::info!("file menu: {} commands", commands.len());
    });
}

fn fill(menu: &AnyObject, items: &[MenuItem], handler: &Handler, commands: &mut Vec<Command>) {
    for entry in items {
        let item = match entry {
            MenuItem::Separator => unsafe { msg_send![objc2::class!(NSMenuItem), separatorItem] },
            MenuItem::Submenu { title, items } => {
                let item = new_item(title);
                let submenu = new_menu(title);
                fill(&submenu, items, handler, commands);
                unsafe {
                    let _: () = msg_send![&*item, setSubmenu: &*submenu];
                }
                item
            }
            MenuItem::Item(line) => {
                let title = if line.detail.is_empty() {
                    line.title.clone()
                } else {
                    format!("{}  —  {}", line.title, line.detail)
                };
                let item = new_item(&title);
                let tag = commands.len() as NSInteger;
                commands.push(line.command.clone());
                unsafe {
                    let _: () = msg_send![&*item, setTarget: handler];
                    let _: () = msg_send![&*item, setAction: sel!(pickFileItem:)];
                    let _: () = msg_send![&*item, setTag: tag];
                    let _: () = msg_send![&*item, setEnabled: line.enabled];
                    if let Some(on) = line.checked {
                        let _: () = msg_send![&*item, setState: NSInteger::from(on)];
                    }
                    if !line.tip.is_empty() {
                        let tip = NSString::from_str(&line.tip);
                        let _: () = msg_send![&*item, setToolTip: &*tip];
                    }
                    if line.command == Command::OpenDialog {
                        // ⌘O (the command key is the default modifier).
                        let key = NSString::from_str("o");
                        let _: () = msg_send![&*item, setKeyEquivalent: &*key];
                    }
                }
                item
            }
        };
        let item: Retained<AnyObject> = item;
        unsafe {
            let _: () = msg_send![menu, addItem: &*item];
        }
    }
}

#[cfg(feature = "dev-tools")]
fn file_submenu() -> Option<Retained<AnyObject>> {
    let top = file_item(&*main_menu()?)?;
    unsafe { msg_send![&*top, submenu] }
}

#[cfg(feature = "dev-tools")]
pub fn dump() -> String {
    fn walk(menu: &AnyObject, depth: usize, out: &mut String) {
        let count: NSInteger = unsafe { msg_send![menu, numberOfItems] };
        for i in 0..count {
            let item: Retained<AnyObject> = unsafe { msg_send![menu, itemAtIndex: i] };
            let separator: bool = unsafe { msg_send![&*item, isSeparatorItem] };
            let title: Retained<NSString> = unsafe { msg_send![&*item, title] };
            let key: Retained<NSString> = unsafe { msg_send![&*item, keyEquivalent] };
            let enabled: bool = unsafe { msg_send![&*item, isEnabled] };
            let state: NSInteger = unsafe { msg_send![&*item, state] };
            let pad = "  ".repeat(depth);
            if separator {
                out.push_str(&format!("{pad}{i} -\n"));
                continue;
            }
            out.push_str(&format!(
                "{pad}{i} {title} [enabled {enabled}, state {state}, key '{key}']\n"
            ));
            let sub: Option<Retained<AnyObject>> = unsafe { msg_send![&*item, submenu] };
            if let Some(sub) = sub {
                walk(&sub, depth + 1, out);
            }
        }
    }
    let mut out = String::new();
    if let Some(menu) = file_submenu() {
        walk(&menu, 0, &mut out);
    }
    out
}

/// What AppKit does when the menu is about to open.
#[cfg(feature = "dev-tools")]
pub fn open_check() {
    let Some(menu) = file_submenu() else {
        return;
    };
    let delegate: Option<Retained<AnyObject>> = unsafe { msg_send![&*menu, delegate] };
    if let Some(delegate) = delegate {
        let _: () = unsafe { msg_send![&*delegate, menuWillOpen: &*menu] };
    }
}

#[cfg(feature = "dev-tools")]
pub fn pick(line: &[usize]) {
    let Some(mut menu) = file_submenu() else {
        return;
    };
    let Some((last, path)) = line.split_last() else {
        return;
    };
    for &i in path {
        let count: NSInteger = unsafe { msg_send![&*menu, numberOfItems] };
        if i as NSInteger >= count {
            return;
        }
        let item: Retained<AnyObject> = unsafe { msg_send![&*menu, itemAtIndex: i as NSInteger] };
        let sub: Option<Retained<AnyObject>> = unsafe { msg_send![&*item, submenu] };
        let Some(sub) = sub else {
            return;
        };
        menu = sub;
    }
    let count: NSInteger = unsafe { msg_send![&*menu, numberOfItems] };
    if (*last as NSInteger) < count {
        let _: () = unsafe { msg_send![&*menu, performActionForItemAtIndex: *last as NSInteger] };
    }
}
