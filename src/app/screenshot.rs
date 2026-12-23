//! Screenshot (C): the window, the permission, and taking the picture in the background.

use std::sync::mpsc::{Receiver, channel};

use eframe::egui;

use super::RustViewApp;
use crate::capture::{self, Outcome, ScreenshotOptions};
use crate::i18n::{t, t_args};
use crate::ui::dialogs::Answer;
use crate::ui::screenshot_dialog::ScreenshotDialog;
use crate::ui::toast::Toast;

/// A screenshot being taken on a background thread.
pub(super) struct Pending {
    rx: Receiver<Result<Outcome, String>>,
    clipboard: bool,
}

impl RustViewApp {
    /// C: opens the window.
    pub(super) fn screenshot_action(&mut self) {
        if !crate::platform::capture_available() || self.editing() || self.modal_busy() {
            return;
        }
        self.files.screenshot = Some(ScreenshotDialog::new(self.settings.screenshot.clone()));
    }

    /// The window's frame (called from `files_ui`).
    pub(super) fn screenshot_dialog_ui(&mut self, ctx: &egui::Context) {
        let palette = self.theme.palette;
        let Some(dialog) = self.files.screenshot.as_mut() else {
            return;
        };
        match dialog.show(ctx, &palette) {
            Answer::Open => {}
            Answer::Cancel => self.files.screenshot = None,
            Answer::Done(options) => {
                self.files.screenshot = None;
                self.settings.screenshot = options.clone();
                self.settings.save();
                self.start_capture(options);
            }
        }
    }

    fn start_capture(&mut self, opts: ScreenshotOptions) {
        let dir = opts
            .folder
            .clone()
            .filter(|d| d.is_dir())
            .or_else(crate::platform::desktop_dir);
        let Some(dir) = dir else {
            self.toast(Toast::error(t("screenshot.no_folder")));
            return;
        };
        if !crate::platform::screen_access() {
            crate::platform::request_screen_access();
            self.toast(Toast::error(t("screenshot.no_access")).with_screen_settings());
            return;
        }
        let date = capture::stamp(super::exif_date::now_local());
        let base = t_args("screenshot.file_name", &[("date", &date)]);
        let out = capture::unique_path(&dir, &base, opts.format.extension(), &|p| p.exists());
        if opts.hide_app {
            crate::platform::hide_app();
        }
        let (tx, rx) = channel();
        let hide = opts.hide_app;
        let task = opts.clone();
        std::thread::spawn(move || {
            if hide {
                std::thread::sleep(std::time::Duration::from_millis(350));
            }
            let result = capture::take(
                &task,
                &out,
                &|args| crate::platform::run_screencapture(args),
                &|p| std::fs::metadata(p).is_ok_and(|m| m.len() > 0),
            );
            if hide {
                crate::platform::unhide_app();
            }
            let _ = tx.send(result);
            crate::wake::wake();
        });
        self.capture = Some(Pending {
            rx,
            clipboard: opts.clipboard,
        });
    }

    /// A finished picture: open it in the viewer (it is a normal file).
    pub(super) fn poll_capture(&mut self, ctx: &egui::Context) {
        let Some(pending) = &self.capture else {
            return;
        };
        let Ok(result) = pending.rx.try_recv() else {
            return;
        };
        let clipboard = pending.clipboard;
        self.capture = None;
        match result {
            Ok(Outcome::Saved(path)) => {
                log::info!("screenshot: {}", path.display());
                if clipboard {
                    self.copy_image(path.clone(), ctx);
                }
                self.open_external(path.clone(), ctx);
                self.toast(Toast::info(t("screenshot.saved")).with_reveal(Some(path)));
            }
            Ok(Outcome::Cancelled) => log::info!("screenshot: cancelled"),
            Err(e) => {
                log::warn!("screenshot failed: {e}");
                self.toast(Toast::error(t("screenshot.failed")));
            }
        }
    }

    /// Developer action `screenshot-dialog`: opens the window, nothing is captured.
    #[cfg(feature = "dev-tools")]
    pub(super) fn dev_screenshot(&mut self, name: &str) -> bool {
        if name != "screenshot-dialog" {
            return false;
        }
        self.files.screenshot = Some(ScreenshotDialog::new(self.settings.screenshot.clone()));
        true
    }
}
