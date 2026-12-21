//! macOS: the application menu ("About Rust-View", Hide, Quit) in the app's language;
//! its About item opens the app's own About window (ui/about_window.rs).
//!
//! winit builds the menu at launch with the process name ("rust-view") and English titles.
//! We do not rebuild it, only rename its items (found by their action) and point the About
//! item at our own handler, which asks the UI to open the About window.

use std::sync::atomic::{AtomicBool, Ordering};

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, Sel};
use objc2::{ClassType, define_class, msg_send, sel};
use objc2_foundation::{NSInteger, NSString};

use super::AppMenuTexts;

static SETTINGS_REQUESTED: AtomicBool = AtomicBool::new(false);
static HELP_REQUESTED: AtomicBool = AtomicBool::new(false);
static ABOUT_REQUESTED: AtomicBool = AtomicBool::new(false);
const SETTINGS_TAG: NSInteger = 0x5256_5345;
const HELP_MENU_TAG: NSInteger = 0x5256_484D;
const HELP_ITEM_TAG: NSInteger = 0x5256_4849;

/// True once after the user chose "About Rust-View".
pub fn take_about_request() -> bool {
    ABOUT_REQUESTED.swap(false, Ordering::Relaxed)
}

/// True once after the user chose the Help item.
pub fn take_help_request() -> bool {
    HELP_REQUESTED.swap(false, Ordering::Relaxed)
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
