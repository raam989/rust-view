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
