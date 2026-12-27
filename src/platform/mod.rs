//! Platform specific code. Everything that differs between macOS, Windows and Linux lives here.

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::install_open_handler;
#[cfg(target_os = "macos")]
mod macos_capture;
#[cfg(target_os = "macos")]
mod macos_clipboard;
#[cfg(target_os = "macos")]
mod macos_default;
#[cfg(target_os = "macos")]
mod macos_file_menu;
#[cfg(target_os = "macos")]
mod macos_files;
#[cfg(target_os = "macos")]
mod macos_image;
#[cfg(target_os = "macos")]
mod macos_menu;
#[cfg(target_os = "macos")]
mod macos_print;
#[cfg(target_os = "macos")]
mod macos_video;

use crate::decode::{DecodeError, DecodedImage};

/// Decodes HEIC/HEIF or AVIF with the operating system's decoder. The result is upright
/// and sRGB. `format` is the name shown ("HEIC", "AVIF").
pub fn decode_with_system(
    bytes: &[u8],
    target: Option<[usize; 2]>,
    format: &'static str,
) -> Result<DecodedImage, DecodeError> {
    #[cfg(target_os = "macos")]
    return macos_image::decode(bytes, target, format);
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (bytes, target, format);
        Err(DecodeError::Unsupported)
    }
}

/// Places to look for libmpv, in order. Empty: video is not supported on this system yet.
/// In a `dev-tools` build `RUSTVIEW_LIBMPV=/path/to/libmpv` overrides the search (testing the
/// "mpv missing" screen with a wrong path). Released builds ignore it: an environment
/// variable must not make the app load any library.
pub fn libmpv_candidates() -> Vec<String> {
    #[cfg(feature = "dev-tools")]
    if let Ok(path) = std::env::var("RUSTVIEW_LIBMPV") {
        return vec![path];
    }
    #[cfg(target_os = "macos")]
    return macos_video::libmpv_candidates();
    #[cfg(not(target_os = "macos"))]
    Vec::new()
}

/// OpenGL function lookup for mpv's renderer (C callback). None where not done yet.
pub fn gl_proc_address()
-> Option<extern "C" fn(*mut std::ffi::c_void, *const std::ffi::c_char) -> *mut std::ffi::c_void> {
    #[cfg(target_os = "macos")]
    return Some(macos_video::gl_proc_address);
    #[cfg(not(target_os = "macos"))]
    None
}

/// The palette row of the system's own look (Windows, macOS or Linux flavour).
pub fn native_theme_key() -> &'static str {
    if cfg!(target_os = "windows") {
        "VD-win"
    } else if cfg!(target_os = "macos") {
        "VD-mac"
    } else {
        "VD-linux"
    }
}

/// The text key of the hint on how to install mpv on this system.
pub fn mpv_install_hint_key() -> &'static str {
    if cfg!(target_os = "macos") {
        "video.install_mac"
    } else if cfg!(target_os = "windows") {
        "video.install_windows"
    } else {
        "video.install_linux"
    }
}

/// Starts a helper program (`open`, `explorer`, `xdg-open`) and reaps it in a detached thread.
fn spawn_and_reap(mut command: std::process::Command, what: &str) {
    match command.spawn() {
        Ok(mut child) => {
            std::thread::spawn(move || {
                let _ = child.wait();
            });
        }
        Err(e) => log::warn!("{what} failed: {e}"),
    }
}

/// A helper program started in the background must not open a console window (Windows).
#[cfg_attr(not(target_os = "windows"), allow(unused_variables))]
pub fn hide_console(command: &mut std::process::Command) {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
}

/// Translated texts of the application menu.
pub struct AppMenuTexts {
    pub about: String,
    pub hide: String,
    pub hide_others: String,
    pub show_all: String,
    pub services: String,
    pub quit: String,
    pub settings: String,
    /// The Help menu's title and its one item ("Rust-View Help  ⌘?").
    pub help_menu: String,
    pub help: String,
    /// The Window menu's title and its one item ("Always on top").
    pub window_menu: String,
    pub always_on_top: String,
}

/// The system has a menu bar with a File menu of ours (macOS; not in tests).
pub fn has_file_menu() -> bool {
    cfg!(target_os = "macos") && !cfg!(test)
}

/// Builds the File menu (after the application menu) from `items`. Main thread, after
/// `localize_app_menu`. Only macOS has one.
#[cfg_attr(not(target_os = "macos"), allow(unused_variables))]
pub fn set_file_menu(title: &str, items: &[crate::places::MenuItem]) {
    #[cfg(target_os = "macos")]
    macos_file_menu::set(title, items);
}

/// What was chosen in the File menu, once.
pub fn take_file_menu_command() -> Option<crate::places::Command> {
    #[cfg(target_os = "macos")]
    return macos_file_menu::take_command();
    #[cfg(not(target_os = "macos"))]
    None
}

/// True once after the File menu was opened.
pub fn take_file_menu_opened() -> bool {
    #[cfg(target_os = "macos")]
    return macos_file_menu::take_opened();
    #[cfg(not(target_os = "macos"))]
    false
}

/// Developer check: the File menu as the system holds it, one line per item.
#[cfg(feature = "dev-tools")]
pub fn dump_file_menu() -> String {
    #[cfg(target_os = "macos")]
    return macos_file_menu::dump();
    #[cfg(not(target_os = "macos"))]
    String::new()
}

/// Developer check: tells the app the File menu is opening, as the system does.
#[cfg(feature = "dev-tools")]
pub fn open_file_menu_check() {
    #[cfg(target_os = "macos")]
    macos_file_menu::open_check();
}

/// Developer check: chooses a line of the File menu (indices, submenu by submenu).
#[cfg(feature = "dev-tools")]
#[cfg_attr(not(target_os = "macos"), allow(unused_variables))]
pub fn pick_file_menu(line: &[usize]) {
    #[cfg(target_os = "macos")]
    macos_file_menu::pick(line);
}

/// Puts the application menu (About, Hide, Quit) into the app's language and hooks up the
/// About item. Main thread, after the window exists. Only macOS has such a menu.
#[cfg_attr(not(target_os = "macos"), allow(unused_variables))]
pub fn localize_app_menu(texts: &AppMenuTexts) {
    #[cfg(target_os = "macos")]
    macos_menu::localize_app_menu(texts);
}

/// Seconds until a held key starts repeating (the system's setting; 0 if not known).
pub fn key_repeat_delay() -> f64 {
    #[cfg(target_os = "macos")]
    return macos::key_repeat_delay();
    #[cfg(not(target_os = "macos"))]
    0.0
}

/// Keeps the macOS menu bar (and Dock) away while the window is full screen, and gives them
/// back afterwards. Called every frame; it only acts when something has to change. True: the
/// window is still on its way in or out, call again soon.
#[cfg_attr(not(target_os = "macos"), allow(unused_variables))]
pub fn sync_menu_bar(fullscreen: bool) -> bool {
    if cfg!(test) {
        return false;
    }
    #[cfg(target_os = "macos")]
    return macos_menu::sync_menu_bar(fullscreen);
    #[cfg(not(target_os = "macos"))]
    false
}

/// True once after the user chose "About Rust-View" in the application menu (macOS).
pub fn take_about_request() -> bool {
    #[cfg(target_os = "macos")]
    return macos_menu::take_about_request();
    #[cfg(not(target_os = "macos"))]
    false
}

/// True once after the user chose the Help item in the Help menu (macOS).
pub fn take_help_request() -> bool {
    #[cfg(target_os = "macos")]
    return macos_menu::take_help_request();
    #[cfg(not(target_os = "macos"))]
    false
}

/// True once after the user chose "Always on top" in the Window menu (macOS).
pub fn take_always_on_top_request() -> bool {
    #[cfg(target_os = "macos")]
    return macos_menu::take_always_on_top_request();
    #[cfg(not(target_os = "macos"))]
    false
}

/// Shows the state of "Always on top" as a check mark in the Window menu (macOS). Main thread.
#[cfg_attr(not(target_os = "macos"), allow(unused_variables))]
pub fn set_always_on_top_check(on: bool) {
    #[cfg(target_os = "macos")]
    macos_menu::set_always_on_top_check(on);
}

/// True once after the user chose "Settings…" in the application menu (macOS).
pub fn take_settings_request() -> bool {
    #[cfg(target_os = "macos")]
    return macos_menu::take_settings_request();
    #[cfg(not(target_os = "macos"))]
    false
}

/// The running app's bundle id (macOS, only from an installed .app). Without it the app
/// cannot set itself as the default for file types, and the Settings hide that part.
pub fn own_bundle_id() -> Option<String> {
    #[cfg(target_os = "macos")]
    return macos_default::own_bundle_id();
    #[cfg(not(target_os = "macos"))]
    None
}

/// Default apps can be read and set here (macOS 12+; elsewhere not yet).
pub fn default_apps_supported() -> bool {
    #[cfg(target_os = "macos")]
    return macos_default::supported();
    #[cfg(not(target_os = "macos"))]
    false
}

/// The system's type for a file extension ("jpg" → "public.jpeg").
#[cfg_attr(not(target_os = "macos"), allow(unused_variables))]
pub fn content_type(ext: &str) -> Option<String> {
    #[cfg(target_os = "macos")]
    return macos_default::content_type(ext);
    #[cfg(not(target_os = "macos"))]
    None
}

/// The bundle id of the default app for a system type.
#[cfg_attr(not(target_os = "macos"), allow(unused_variables))]
pub fn default_handler(content_type: &str) -> Option<String> {
    #[cfg(target_os = "macos")]
    return macos_default::default_handler(content_type);
    #[cfg(not(target_os = "macos"))]
    None
}

/// Makes `bundle_id` the default app for a system type. True on success.
#[cfg_attr(not(target_os = "macos"), allow(unused_variables))]
pub fn set_default_handler(content_type: &str, bundle_id: &str) -> bool {
    #[cfg(target_os = "macos")]
    return macos_default::set_default_handler(content_type, bundle_id);
    #[cfg(not(target_os = "macos"))]
    false
}

/// The display name of an installed app from its bundle id ("com.apple.Preview" → "Preview").
#[cfg_attr(not(target_os = "macos"), allow(unused_variables))]
pub fn app_name(bundle_id: &str) -> Option<String> {
    #[cfg(target_os = "macos")]
    return macos_default::app_name(bundle_id);
    #[cfg(not(target_os = "macos"))]
    None
}

/// Opens a file with the system's default app for its type (e.g. QuickTime for a video),
/// or a web address in the default browser.
pub fn open_external(target: impl AsRef<std::ffi::OsStr>) {
    #[cfg(target_os = "macos")]
    let mut command = std::process::Command::new("open");
    #[cfg(target_os = "windows")]
    let mut command = std::process::Command::new("explorer");
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let mut command = std::process::Command::new("xdg-open");
    command.arg(target);
    spawn_and_reap(command, "open with default app");
}

/// Copies the extended attributes (Finder tags) and ACL of `from` onto `to`, so a file
/// replaced through a temporary one keeps them. Only macOS has it; elsewhere nothing to do.
pub fn copy_attributes(from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
    #[cfg(target_os = "macos")]
    return macos_files::copy_attributes(from, to);
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (from, to);
        Ok(())
    }
}

/// True if the content of `path` is only in the cloud (iCloud "optimise storage"): reading
/// it would download it. Follows symlinks; false if there is no such file.
pub fn is_dataless(path: &std::path::Path) -> bool {
    #[cfg(target_os = "macos")]
    {
        use std::os::macos::fs::MetadataExt;
        const SF_DATALESS: u32 = 0x4000_0000;
        std::fs::metadata(path).is_ok_and(|m| m.st_flags() & SF_DATALESS != 0)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = path;
        false
    }
}

/// Moves `path` to the Trash / Recycle Bin. Returns where it went if it can be put back
/// from there (macOS), None if not (undo is then not offered).
pub fn trash(path: &std::path::Path) -> std::io::Result<Option<PathBuf>> {
    #[cfg(target_os = "macos")]
    return macos_files::trash(path);
    #[cfg(not(target_os = "macos"))]
    trash::delete(path)
        .map(|()| None)
        .map_err(|e| std::io::Error::other(e.to_string()))
}

/// Whether a trashed file can be put back from within the app (`trash` then says where
/// it went).
pub fn trash_can_undo() -> bool {
    cfg!(target_os = "macos")
}

/// Shows `path` selected in the file manager (Finder, Explorer; on Linux its folder).
pub fn reveal(path: &std::path::Path) {
    #[cfg(target_os = "macos")]
    let command = {
        let mut c = std::process::Command::new("open");
        c.arg("-R").arg(path);
        c
    };
    #[cfg(target_os = "windows")]
    let command = {
        let mut arg = std::ffi::OsString::from("/select,");
        arg.push(path);
        let mut c = std::process::Command::new("explorer");
        c.arg(arg);
        c
    };
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let command = {
        let mut c = std::process::Command::new("xdg-open");
        c.arg(path.parent().unwrap_or(path));
        c
    };
    spawn_and_reap(command, "reveal in file manager");
}

/// The text key of the "show in file manager" menu item.
pub fn reveal_key() -> &'static str {
    if cfg!(target_os = "macos") {
        "files.reveal_mac"
    } else if cfg!(target_os = "windows") {
        "files.reveal_windows"
    } else {
        "files.reveal_linux"
    }
}

/// What the clipboard holds, as far as the app can open it.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClipboardContent {
    /// A copied file the app can open (image, video, audio, EXE / DLL / ICL).
    File(std::path::PathBuf),
    /// Picture data, still encoded (PNG or TIFF) with its colour profile.
    Image(Vec<u8>),
    Nothing,
}

/// Reads the system clipboard. Main thread only. Not yet on Windows and Linux.
pub fn clipboard_content() -> ClipboardContent {
    #[cfg(target_os = "macos")]
    return macos_clipboard::content();
    #[cfg(not(target_os = "macos"))]
    ClipboardContent::Nothing
}

/// True if both paths are the same file on disk (e.g. "a.jpg" and "A.jpg" on a
/// case-insensitive disk).
pub fn same_file(a: &std::path::Path, b: &std::path::Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        match (std::fs::metadata(a), std::fs::metadata(b)) {
            (Ok(x), Ok(y)) => x.dev() == y.dev() && x.ino() == y.ino(),
            _ => false,
        }
    }
    #[cfg(not(unix))]
    {
        a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
    }
}

/// An identity of an existing file that is the same for every name of it (hard links,
/// case-insensitive spellings): device and inode.
pub type FileKey = (u64, u64);

/// The `FileKey` of `path`, or None if it does not exist.
pub fn file_key(path: &std::path::Path) -> Option<FileKey> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let m = std::fs::metadata(path).ok()?;
        Some((m.dev(), m.ino()))
    }
    #[cfg(not(unix))]
    {
        use std::hash::{Hash, Hasher};
        std::fs::metadata(path).ok()?;
        let mut h = std::collections::hash_map::DefaultHasher::new();
        path.to_string_lossy().to_lowercase().hash(&mut h);
        Some((0, h.finish()))
    }
}

/// Screen size in physical pixels, used to decode large JPEGs at a reduced size.
/// Falls back to 4K when unknown, which is safe (only costs some speed).
pub fn screen_size_px() -> Option<[usize; 2]> {
    #[cfg(target_os = "macos")]
    let size = macos::screen_size_px();
    #[cfg(not(target_os = "macos"))]
    let size = None;
    Some(size.unwrap_or([3840, 2160]))
}

/// Developer option `--background`: start without taking the keyboard focus.
pub fn background_event_loop() -> Option<eframe::EventLoopBuilderHook> {
    #[cfg(target_os = "macos")]
    {
        Some(Box::new(macos::start_in_background))
    }
    #[cfg(not(target_os = "macos"))]
    None
}

#[cfg(not(target_os = "macos"))]
/// Only macOS delivers files through events; elsewhere they arrive as arguments.
pub fn install_open_handler() {}

use std::path::PathBuf;

/// The OS language as a code like "hu-HU" or "de_DE.UTF-8"; "en" if unknown.
pub fn system_language() -> String {
    #[cfg(target_os = "macos")]
    let lang = macos::system_language();
    #[cfg(not(target_os = "macos"))]
    let lang = ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .filter_map(|v| std::env::var(v).ok())
        .find(|v| !v.is_empty() && v != "C" && v != "POSIX");
    lang.unwrap_or_else(|| "en".to_owned())
}

/// Folder for settings.json.
pub fn config_dir() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        home().map(|h| h.join("Library/Application Support/Rust-View"))
    }
    #[cfg(target_os = "windows")]
    {
        std::env::current_exe()
            .ok()?
            .parent()
            .map(|p| p.join("data"))
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| home().map(|h| h.join(".config")))
            .map(|p| p.join("rust-view"))
    }
}

/// Folder for caches that can be rebuilt (thumbnails): the OS cache folder, so the system
/// or a cleaner may delete it freely.
pub fn cache_dir() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        home().map(|h| h.join("Library/Caches/Rust-View"))
    }
    #[cfg(target_os = "windows")]
    {
        std::env::current_exe()
            .ok()?
            .parent()
            .map(|p| p.join("data").join("cache"))
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .or_else(|| home().map(|h| h.join(".cache")))
            .map(|p| p.join("rust-view"))
    }
}

/// Folder for the log file.
pub fn log_dir() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        home().map(|h| h.join("Library/Logs/Rust-View"))
    }
    #[cfg(target_os = "windows")]
    {
        std::env::current_exe()
            .ok()?
            .parent()
            .map(|p| p.join("data").join("logs"))
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::env::var_os("XDG_STATE_HOME")
            .map(PathBuf::from)
            .or_else(|| home().map(|h| h.join(".local/state")))
            .map(|p| p.join("rust-view"))
    }
}

#[cfg(unix)]
fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

/// Seconds that local time is ahead of UTC at the instant `unix_secs` (daylight saving
/// included). Windows: 0 for now (the dates are then treated as UTC).
pub fn local_offset(unix_secs: i64) -> i64 {
    #[cfg(unix)]
    {
        use std::ffi::{c_char, c_int, c_long};
        #[repr(C)]
        struct Tm {
            fields: [c_int; 9],
            gmtoff: c_long,
            zone: *const c_char,
        }
        unsafe extern "C" {
            fn localtime_r(time: *const c_long, out: *mut Tm) -> *mut Tm;
        }
        let time = unix_secs as c_long;
        let mut tm = Tm {
            fields: [0; 9],
            gmtoff: 0,
            zone: std::ptr::null(),
        };
        // SAFETY: both pointers are valid for the call; `Tm` matches the C `struct tm`.
        let ok = unsafe { !localtime_r(&time, &mut tm).is_null() };
        if ok { tm.gmtoff as i64 } else { 0 }
    }
    #[cfg(not(unix))]
    {
        let _ = unix_secs;
        0
    }
}

/// Wall clock seconds (the local date and time counted as if they were UTC) to Unix time.
pub fn local_to_unix(wall_secs: i64) -> i64 {
    let guess = wall_secs - local_offset(wall_secs);
    wall_secs - local_offset(guess)
}

/// Keeps the display awake while alive (slideshow). Only macOS for now; elsewhere it does
/// nothing.
pub struct AwakeGuard {
    #[cfg(target_os = "macos")]
    _guard: Option<macos::SleepGuard>,
}

impl AwakeGuard {
    pub fn new(reason: &str) -> Self {
        #[cfg(target_os = "macos")]
        {
            let guard = macos::SleepGuard::new(reason);
            if guard.is_none() {
                log::warn!("could not prevent display sleep");
            }
            Self { _guard: guard }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = reason;
            Self {}
        }
    }
}

/// Opening the picture on the clipboard (⌘V) works on this system.
pub fn clipboard_available() -> bool {
    cfg!(target_os = "macos")
}

/// Screenshots (C) are available on this system.
pub fn capture_available() -> bool {
    cfg!(target_os = "macos")
}

/// The app may record the screen. True where no permission is needed.
pub fn screen_access() -> bool {
    #[cfg(target_os = "macos")]
    return macos_capture::has_access();
    #[cfg(not(target_os = "macos"))]
    true
}

/// Asks for the screen recording permission (macOS shows its prompt once).
pub fn request_screen_access() {
    #[cfg(target_os = "macos")]
    {
        macos_capture::request_access();
    }
}

/// Opens the system settings page where the screen recording permission is given.
pub fn open_screen_access_settings() {
    #[cfg(target_os = "macos")]
    open_external("x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture");
}

/// Hides the app (main thread). Pair with `unhide_app`.
pub fn hide_app() {
    #[cfg(target_os = "macos")]
    macos_capture::hide_app();
}

/// Brings the app back after `hide_app`; callable from any thread.
pub fn unhide_app() {
    #[cfg(target_os = "macos")]
    macos_capture::unhide_app();
}

/// Runs the system screenshot tool with `args` and waits for it.
pub fn run_screencapture(args: &[String]) -> std::io::Result<()> {
    #[cfg(target_os = "macos")]
    return macos_capture::run_screencapture(args);
    #[cfg(not(target_os = "macos"))]
    {
        let _ = args;
        Err(std::io::Error::other("screenshots are not available here"))
    }
}

/// The Desktop folder.
pub fn desktop_dir() -> Option<PathBuf> {
    #[cfg(unix)]
    return home().map(|h| h.join("Desktop")).filter(|d| d.is_dir());
    #[cfg(not(unix))]
    None
}

/// Printing is available on this system.
pub fn print_available() -> bool {
    cfg!(target_os = "macos")
}

/// The printable area (points) of the default paper, for the print window's note.
pub fn print_area(landscape: bool) -> Option<(f32, f32)> {
    #[cfg(target_os = "macos")]
    return Some(macos_print::default_area(landscape));
    #[cfg(not(target_os = "macos"))]
    {
        let _ = landscape;
        None
    }
}

/// Prints the picture (PNG bytes) with the system's print window (modal, main thread), or,
/// with `save_to`, saves it as a PDF without any window (developer check).
pub fn print_image(
    png: Vec<u8>,
    size: (u32, u32),
    dpi: Option<f32>,
    options: crate::print::layout::PrintOptions,
    save_to: Option<&std::path::Path>,
) -> Result<bool, String> {
    #[cfg(target_os = "macos")]
    return macos_print::print(png, size, dpi, options, save_to);
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (png, size, dpi, options, save_to);
        Err("printing is not available here".into())
    }
}

/// The volume a path is on, by its text alone: `/Volumes/NAME` on macOS, the drive on
/// Windows, otherwise the system disk. The disk is not asked (it may hang).
pub fn volume_of(path: &std::path::Path) -> PathBuf {
    use std::path::Component;
    let mut parts = path.components();
    match parts.next() {
        Some(Component::Prefix(prefix)) => PathBuf::from(prefix.as_os_str()),
        Some(Component::RootDir) if cfg!(target_os = "macos") => {
            match (parts.next(), parts.next()) {
                (Some(Component::Normal(v)), Some(name)) if v == "Volumes" => {
                    std::path::Path::new("/Volumes").join(name)
                }
                _ => PathBuf::from("/"),
            }
        }
        _ => PathBuf::from("/"),
    }
}

/// A folder the system shows as one file (an app, a photo library): not a folder of
/// pictures. Asks the system, so call it from a background thread.
#[cfg_attr(not(target_os = "macos"), allow(unused_variables))]
pub fn is_package(path: &std::path::Path) -> bool {
    #[cfg(target_os = "macos")]
    return macos_files::is_package(path);
    #[cfg(not(target_os = "macos"))]
    false
}
