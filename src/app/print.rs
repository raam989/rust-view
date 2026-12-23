//! Printing (⌘P): load the picture, our size window, then the system's print window.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};

use eframe::egui;

use super::RustViewApp;
use crate::i18n::t;
use crate::print::layout::PrintOptions;
use crate::print::{self, PrintImage};
use crate::ui::dialogs::Answer;
use crate::ui::print_dialog::PrintDialog;
use crate::ui::toast::Toast;

/// A picture being loaded for printing (decoded on a background thread).
pub(super) struct Loading {
    rx: Receiver<Result<PrintImage, String>>,
}

/// The size window was confirmed: the system's print window opens at the end of the frame.
pub(super) struct Ready {
    image: Arc<PrintImage>,
    options: PrintOptions,
}

impl RustViewApp {
    /// ⌘P in the viewer: the shown picture (with the editor's changes, if it is open).
    pub(super) fn print_action(&mut self, path: Option<PathBuf>, ctx: &egui::Context) {
        if !crate::platform::print_available() || self.modal_busy() {
            return;
        }
        if let Some(editor) = self.edit.editor.as_ref() {
            let Some(pixels) = editor.current().filter(|_| editor.ready()) else {
                return;
            };
            let dpi = editor
                .original
                .as_deref()
                .and_then(|b| print::dpi_from_exif(b));
            self.open_print_dialog(PrintImage::from_pixels(&pixels, dpi));
            return;
        }
        let Some(path) = path
            .or_else(|| self.wanted.clone())
            .filter(|p| !crate::media::is_playable(p))
        else {
            return;
        };
        let turn = self.files.view_turn(&path).unwrap_or_default();
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(print::load(&path, turn));
            ctx.request_repaint();
        });
        self.print_loading = Some(Loading { rx });
    }

    fn open_print_dialog(&mut self, image: PrintImage) {
        self.files.print = Some(PrintDialog::new(Arc::new(image), self.settings.print));
    }

    /// The size window's frame, the loading result and the pending print (from `files_ui`).
    pub(super) fn print_ui(&mut self, ctx: &egui::Context) {
        if let Some(loading) = &self.print_loading
            && let Ok(result) = loading.rx.try_recv()
        {
            self.print_loading = None;
            match result {
                Ok(image) => self.open_print_dialog(image),
                Err(e) => {
                    log::warn!("print: cannot load the picture: {e}");
                    self.toast(Toast::error(t("print.failed")));
                }
            }
        }
        let palette = self.theme.palette;
        if let Some(dialog) = self.files.print.as_mut() {
            match dialog.show(ctx, &palette) {
                Answer::Open => {}
                Answer::Cancel => self.files.print = None,
                Answer::Done(options) => {
                    if let Some(d) = self.files.print.take() {
                        self.settings.print = options;
                        self.settings.save();
                        self.print_ready = Some(Ready {
                            image: d.image,
                            options,
                        });
                    }
                }
            }
        }
    }

    /// End of the frame: runs the system's print window (modal, like the file dialogs).
    pub(super) fn run_pending_print(&mut self) {
        let Some(job) = self.print_ready.take() else {
            return;
        };
        if let Err(e) = run_print(&job.image, job.options, None) {
            log::warn!("print failed: {e}");
            self.toast(Toast::error(t("print.failed")));
        }
    }

    /// Developer actions: `print-dialog` (opens our window), `print-pdf:FILE` (the same
    /// print operation without any window, saved as a PDF; never opens the print panel).
    #[cfg(feature = "dev-tools")]
    pub(super) fn dev_print(&mut self, name: &str) -> bool {
        let pdf = name.strip_prefix("print-pdf:");
        if name != "print-dialog" && pdf.is_none() {
            return false;
        }
        let Some(path) = self
            .wanted
            .clone()
            .filter(|p| !crate::media::is_playable(p))
        else {
            return true;
        };
        let turn = self.files.view_turn(&path).unwrap_or_default();
        match print::load(&path, turn) {
            Ok(image) => match pdf {
                Some(file) => {
                    let r = run_print(&image, self.settings.print, Some(Path::new(file)));
                    log::info!("print-pdf {file}: {r:?}");
                }
                None => self.open_print_dialog(image),
            },
            Err(e) => log::warn!("print-pdf: {e}"),
        }
        true
    }
}

fn run_print(
    image: &PrintImage,
    options: PrintOptions,
    save_to: Option<&Path>,
) -> Result<bool, String> {
    let png = image.to_png()?;
    crate::platform::print_image(
        png,
        (image.width, image.height),
        image.dpi,
        options,
        save_to,
    )
}
