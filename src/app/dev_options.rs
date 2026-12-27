//! Developer options from the command line (`--screenshot`, `--action`...). The type is always
//! there, but only a `dev-tools` build can fill it: in a released build it stays empty.

use std::path::PathBuf;

/// Developer options for checking the UI without a human (see `--screenshot`).
#[derive(Default)]
pub struct DevOptions {
    pub screenshot: Option<PathBuf>,
    pub open_settings: bool,
    /// `--window-size WxH` (points).
    pub window_size: Option<[f32; 2]>,
    /// Actions to run once the first image is on screen (`--action`).
    pub actions: Vec<String>,
    /// Stands in for the clipboard in a developer run (the user's is never read then).
    #[cfg(feature = "dev-tools")]
    pub clipboard: Option<crate::platform::ClipboardContent>,
    /// `context-menu`: the viewer's menu is drawn at a fixed place.
    #[cfg(feature = "dev-tools")]
    pub menu_demo: bool,
    /// `places-menu:…`: which list of the context menu is drawn.
    #[cfg_attr(not(feature = "dev-tools"), allow(dead_code))]
    pub places_demo: Option<String>,
    /// Time of the last action (the screenshot waits for dialogs to fade in).
    #[cfg(feature = "dev-tools")]
    pub last_action: Option<std::time::Instant>,
}

impl DevOptions {
    /// Any developer option is on (`--screenshot`, `--action`, `--settings`): such a run never
    /// writes the user's settings.
    pub fn is_dev_run(&self) -> bool {
        self.screenshot.is_some() || !self.actions.is_empty() || self.open_settings
    }
}
