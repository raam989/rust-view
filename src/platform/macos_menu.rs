//! macOS: the application menu ("About Rust-View", Hide, Quit) in the app's language;
//! its About item opens the app's own About window (ui/about_window.rs).
//!
//! winit builds the menu at launch with the process name ("rust-view") and English titles.
//! We do not rebuild it, only rename its items (found by their action) and point the About
//! item at our own handler, which asks the UI to open the About window.
//! Two menus of our own are added: Window ("Always on top") and Help.

use std::sync::atomic::{AtomicBool, Ordering};

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, Sel};
use objc2::{ClassType, define_class, msg_send, sel};
use objc2_foundation::{NSInteger, NSString, NSUInteger};

use super::AppMenuTexts;

static SETTINGS_REQUESTED: AtomicBool = AtomicBool::new(false);
static HELP_REQUESTED: AtomicBool = AtomicBool::new(false);
static ABOUT_REQUESTED: AtomicBool = AtomicBool::new(false);
static ON_TOP_REQUESTED: AtomicBool = AtomicBool::new(false);
const SETTINGS_TAG: NSInteger = 0x5256_5345;
const HELP_MENU_TAG: NSInteger = 0x5256_484D;
const HELP_ITEM_TAG: NSInteger = 0x5256_4849;
const WINDOW_MENU_TAG: NSInteger = 0x5256_574D;
const ON_TOP_ITEM_TAG: NSInteger = 0x5256_5749;

// NSApplicationPresentationOptions (AppKit, NSApplication.h).
const HIDE_DOCK: NSUInteger = 1 << 1;
const HIDE_MENU_BAR: NSUInteger = 1 << 3;
const FULL_SCREEN: NSUInteger = 1 << 10;

/// What the window should do about the menu bar now.
#[derive(Debug, PartialEq)]
enum MenuBar {
    Leave,
    /// The system has not finished entering or leaving full screen.
    Wait,
    Set(NSUInteger),
}

fn menu_bar_step(fullscreen: bool, options: NSUInteger) -> MenuBar {
    let system_full = options & FULL_SCREEN != 0;
    let hidden = options & HIDE_MENU_BAR != 0;
    if fullscreen != system_full {
        MenuBar::Wait
    } else if fullscreen && !hidden {
        MenuBar::Set(FULL_SCREEN | HIDE_DOCK | HIDE_MENU_BAR)
    } else if !fullscreen && hidden {
        MenuBar::Set(0)
    } else {
        MenuBar::Leave
    }
}

/// See `platform::sync_menu_bar`. Main thread.
pub fn sync_menu_bar(fullscreen: bool) -> bool {
    let app: Option<Retained<AnyObject>> =
        unsafe { msg_send![objc2::class!(NSApplication), sharedApplication] };
    let Some(app) = app else { return false };
    let options: NSUInteger = unsafe { msg_send![&*app, presentationOptions] };
    match menu_bar_step(fullscreen, options) {
        MenuBar::Leave => false,
        MenuBar::Wait => true,
        MenuBar::Set(new) => {
            log::info!("menu bar: presentation options {options:#x} -> {new:#x}");
            let _: () = unsafe { msg_send![&*app, setPresentationOptions: new] };
            false
        }
    }
}

/// True once after the user chose "About Rust-View".
pub fn take_about_request() -> bool {
    ABOUT_REQUESTED.swap(false, Ordering::Relaxed)
}

/// True once after the user chose the Help item.
pub fn take_help_request() -> bool {
    HELP_REQUESTED.swap(false, Ordering::Relaxed)
}

/// True once after the user chose "Always on top" in the Window menu.
pub fn take_always_on_top_request() -> bool {
    ON_TOP_REQUESTED.swap(false, Ordering::Relaxed)
}

/// Sets the check mark of "Always on top". Main thread; does nothing before the menu is made.
pub fn set_always_on_top_check(on: bool) {
    let app: Retained<AnyObject> =
        unsafe { msg_send![objc2::class!(NSApplication), sharedApplication] };
    let main_menu: Option<Retained<AnyObject>> = unsafe { msg_send![&*app, mainMenu] };
    let Some(main_menu) = main_menu else {
        return;
    };
    let top: Option<Retained<AnyObject>> =
        unsafe { msg_send![&*main_menu, itemWithTag: WINDOW_MENU_TAG] };
    let menu: Option<Retained<AnyObject>> = top.and_then(|t| unsafe { msg_send![&*t, submenu] });
    let item: Option<Retained<AnyObject>> =
        menu.and_then(|m| unsafe { msg_send![&*m, itemWithTag: ON_TOP_ITEM_TAG] });
    if let Some(item) = item {
        // NSControlStateValue: on = 1, off = 0.
        let state = NSInteger::from(on);
        let _: () = unsafe { msg_send![&*item, setState: state] };
    }
}

/// True once after the user chose "Settings…" in the application menu.
pub fn take_settings_request() -> bool {
    SETTINGS_REQUESTED.swap(false, Ordering::Relaxed)
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements and we implement no Drop.
    #[unsafe(super(NSObject))]
    #[name = "RustViewAboutHandler"]
    struct AboutHandler;

    impl AboutHandler {
        #[unsafe(method(showAbout:))]
        fn show_about(&self, _sender: Option<&AnyObject>) {
            ABOUT_REQUESTED.store(true, Ordering::Relaxed);
            crate::wake::wake();
        }

        #[unsafe(method(openSettings:))]
        fn open_settings(&self, _sender: Option<&AnyObject>) {
            SETTINGS_REQUESTED.store(true, Ordering::Relaxed);
            crate::wake::wake();
        }

        #[unsafe(method(openHelp:))]
        fn open_help(&self, _sender: Option<&AnyObject>) {
            HELP_REQUESTED.store(true, Ordering::Relaxed);
            crate::wake::wake();
        }

        #[unsafe(method(toggleAlwaysOnTop:))]
        fn toggle_always_on_top(&self, _sender: Option<&AnyObject>) {
            ON_TOP_REQUESTED.store(true, Ordering::Relaxed);
            crate::wake::wake();
        }
    }
);

/// Renames the application menu items and hooks up the About panel. Main thread only;
/// call after winit built the menu (from the first frame) and again when the language changes.
pub fn localize_app_menu(texts: &AppMenuTexts) {
    let app: Retained<AnyObject> =
        unsafe { msg_send![objc2::class!(NSApplication), sharedApplication] };
    let main_menu: Option<Retained<AnyObject>> = unsafe { msg_send![&*app, mainMenu] };
    let Some(main_menu) = main_menu else {
        return;
    };
    let app_item: Option<Retained<AnyObject>> =
        unsafe { msg_send![&*main_menu, itemAtIndex: 0 as NSInteger] };
    let Some(app_menu) = app_item.and_then(|i| unsafe { msg_send![&*i, submenu] }) else {
        return;
    };
    let app_menu: Retained<AnyObject> = app_menu;

    let count: NSInteger = unsafe { msg_send![&*app_menu, numberOfItems] };
    let mut renamed = 0;
    for index in 0..count {
        let item: Retained<AnyObject> = unsafe { msg_send![&*app_menu, itemAtIndex: index] };
        let action: Option<Sel> = unsafe { msg_send![&*item, action] };
        let has_submenu: bool = unsafe { msg_send![&*item, hasSubmenu] };
        let title = match action {
            Some(a) if a == sel!(orderFrontStandardAboutPanel:) || a == sel!(showAbout:) => {
                hook_about(&item);
                &texts.about
            }
            Some(a) if a == sel!(openSettings:) => &texts.settings,
            Some(a) if a == sel!(hide:) => &texts.hide,
            Some(a) if a == sel!(hideOtherApplications:) => &texts.hide_others,
            Some(a) if a == sel!(unhideAllApplications:) => &texts.show_all,
            Some(a) if a == sel!(terminate:) => &texts.quit,
            _ if has_submenu => &texts.services,
            _ => continue,
        };
        let title = NSString::from_str(title);
        unsafe {
            let _: () = msg_send![&*item, setTitle: &*title];
        }
        renamed += 1;
    }
    log::info!("app menu localized: {renamed} items");
    add_settings_item(&app_menu, &texts.settings);
    help_menu(&app, &main_menu, &texts.help_menu, &texts.help);
    window_menu(&main_menu, &texts.window_menu, &texts.always_on_top);
}

/// The Window menu before Help with one checkable item, "Always on top". Made once; later
/// calls only rename it (language change). Call after `help_menu`.
fn window_menu(main_menu: &AnyObject, menu_title: &str, item_title: &str) {
    let menu_title = NSString::from_str(menu_title);
    let item_title = NSString::from_str(item_title);
    let existing: Option<Retained<AnyObject>> =
        unsafe { msg_send![main_menu, itemWithTag: WINDOW_MENU_TAG] };
    if let Some(top) = existing {
        unsafe {
            let _: () = msg_send![&*top, setTitle: &*menu_title];
            let menu: Option<Retained<AnyObject>> = msg_send![&*top, submenu];
            if let Some(menu) = menu {
                let _: () = msg_send![&*menu, setTitle: &*menu_title];
                let item: Option<Retained<AnyObject>> =
                    msg_send![&*menu, itemWithTag: ON_TOP_ITEM_TAG];
                if let Some(item) = item {
                    let _: () = msg_send![&*item, setTitle: &*item_title];
                }
            }
        }
        return;
    }
    let handler: Retained<AboutHandler> = unsafe { msg_send![AboutHandler::class(), new] };
    unsafe {
        let menu: Retained<AnyObject> = msg_send![objc2::class!(NSMenu), new];
        let _: () = msg_send![&*menu, setTitle: &*menu_title];
        let item: Retained<AnyObject> = msg_send![objc2::class!(NSMenuItem), new];
        let _: () = msg_send![&*item, setTitle: &*item_title];
        let _: () = msg_send![&*item, setTarget: &*handler];
        let _: () = msg_send![&*item, setAction: sel!(toggleAlwaysOnTop:)];
        let _: () = msg_send![&*item, setTag: ON_TOP_ITEM_TAG];
        let _: () = msg_send![&*menu, addItem: &*item];
        let top: Retained<AnyObject> = msg_send![objc2::class!(NSMenuItem), new];
        let _: () = msg_send![&*top, setTitle: &*menu_title];
        let _: () = msg_send![&*top, setTag: WINDOW_MENU_TAG];
        let _: () = msg_send![&*top, setSubmenu: &*menu];
        let help: NSInteger = msg_send![main_menu, indexOfItemWithTag: HELP_MENU_TAG];
        if help >= 0 {
            let _: () = msg_send![main_menu, insertItem: &*top, atIndex: help];
        } else {
            let _: () = msg_send![main_menu, addItem: &*top];
        }
    }
    std::mem::forget(handler);
}

/// The Help menu at the end of the menu bar with one item, "Rust-View Help  ⌘?". Made once;
/// later calls only rename it (language change). Being the app's help menu, macOS adds its
/// search field to it.
fn help_menu(app: &AnyObject, main_menu: &AnyObject, menu_title: &str, item_title: &str) {
    let menu_title = NSString::from_str(menu_title);
    let item_title = NSString::from_str(item_title);
    let existing: Option<Retained<AnyObject>> =
        unsafe { msg_send![main_menu, itemWithTag: HELP_MENU_TAG] };
    if let Some(top) = existing {
        unsafe {
            let _: () = msg_send![&*top, setTitle: &*menu_title];
            let menu: Option<Retained<AnyObject>> = msg_send![&*top, submenu];
            if let Some(menu) = menu {
                let _: () = msg_send![&*menu, setTitle: &*menu_title];
                let item: Option<Retained<AnyObject>> =
                    msg_send![&*menu, itemWithTag: HELP_ITEM_TAG];
                if let Some(item) = item {
                    let _: () = msg_send![&*item, setTitle: &*item_title];
                }
            }
        }
        return;
    }
    let handler: Retained<AboutHandler> = unsafe { msg_send![AboutHandler::class(), new] };
    let key = NSString::from_str("?");
    unsafe {
        let menu: Retained<AnyObject> = msg_send![objc2::class!(NSMenu), new];
        let _: () = msg_send![&*menu, setTitle: &*menu_title];
        let item: Retained<AnyObject> = msg_send![objc2::class!(NSMenuItem), new];
        let _: () = msg_send![&*item, setTitle: &*item_title];
        let _: () = msg_send![&*item, setKeyEquivalent: &*key];
        let _: () = msg_send![&*item, setTarget: &*handler];
        let _: () = msg_send![&*item, setAction: sel!(openHelp:)];
        let _: () = msg_send![&*item, setTag: HELP_ITEM_TAG];
        let _: () = msg_send![&*menu, addItem: &*item];
        let top: Retained<AnyObject> = msg_send![objc2::class!(NSMenuItem), new];
        let _: () = msg_send![&*top, setTitle: &*menu_title];
        let _: () = msg_send![&*top, setTag: HELP_MENU_TAG];
        let _: () = msg_send![&*top, setSubmenu: &*menu];
        let _: () = msg_send![main_menu, addItem: &*top];
        let _: () = msg_send![app, setHelpMenu: &*menu];
    }
    std::mem::forget(handler);
}

/// "Settings…  ⌘," after About and a separator, the usual place on a Mac (once).
fn add_settings_item(app_menu: &AnyObject, title: &str) {
    let existing: Option<Retained<AnyObject>> =
        unsafe { msg_send![app_menu, itemWithTag: SETTINGS_TAG] };
    if existing.is_some() {
        return;
    }
    let title = NSString::from_str(title);
    let key = NSString::from_str(",");
    let handler: Retained<AboutHandler> = unsafe { msg_send![AboutHandler::class(), new] };
    unsafe {
        let item: Retained<AnyObject> = msg_send![objc2::class!(NSMenuItem), new];
        let _: () = msg_send![&*item, setTitle: &*title];
        let _: () = msg_send![&*item, setKeyEquivalent: &*key];
        let _: () = msg_send![&*item, setTarget: &*handler];
        let _: () = msg_send![&*item, setAction: sel!(openSettings:)];
        let _: () = msg_send![&*item, setTag: SETTINGS_TAG];
        let separator: Retained<AnyObject> = msg_send![objc2::class!(NSMenuItem), separatorItem];
        let _: () = msg_send![app_menu, insertItem: &*separator, atIndex: 1 as NSInteger];
        let _: () = msg_send![app_menu, insertItem: &*item, atIndex: 2 as NSInteger];
    }
    std::mem::forget(handler);
}

/// Points the About item at our handler (once; the handler lives as long as the app).
fn hook_about(item: &AnyObject) {
    let action: Option<Sel> = unsafe { msg_send![item, action] };
    if action == Some(sel!(showAbout:)) {
        return;
    }
    let handler: Retained<AboutHandler> = unsafe { msg_send![AboutHandler::class(), new] };
    unsafe {
        let _: () = msg_send![item, setTarget: &*handler];
        let _: () = msg_send![item, setAction: sel!(showAbout:)];
    }
    std::mem::forget(handler);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_bar_is_hidden_only_in_full_screen() {
        let auto_hide = FULL_SCREEN | 1 | (1 << 2);
        let hidden = FULL_SCREEN | HIDE_DOCK | HIDE_MENU_BAR;
        assert_eq!(menu_bar_step(false, 0), MenuBar::Leave);
        // Entering: wait for the system, then hide it once.
        assert_eq!(menu_bar_step(true, 0), MenuBar::Wait);
        assert_eq!(menu_bar_step(true, auto_hide), MenuBar::Set(hidden));
        assert_eq!(menu_bar_step(true, hidden), MenuBar::Leave);
        // Leaving: the same, and nothing stays hidden.
        assert_eq!(menu_bar_step(false, hidden), MenuBar::Wait);
        let left_over = HIDE_DOCK | HIDE_MENU_BAR;
        assert_eq!(menu_bar_step(false, left_over), MenuBar::Set(0));
    }
}
