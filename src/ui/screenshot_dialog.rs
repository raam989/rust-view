//! The screenshot window (C): what to capture, wait, hide the app, format, folder.

use eframe::egui::{self, RichText};

use super::dialogs::Answer;
use crate::capture::{DELAYS, Format, Mode, ScreenshotOptions};
use crate::i18n::{t, t_args};
use crate::theme::Palette;

pub struct ScreenshotDialog {
    pub options: ScreenshotOptions,
}

impl ScreenshotDialog {
    pub fn new(options: ScreenshotOptions) -> Self {
        Self {
            options: options.sanitized(),
        }
    }

    pub fn show(&mut self, ctx: &egui::Context, palette: &Palette) -> Answer<ScreenshotOptions> {
        let mut answer = Answer::Open;
        let width = (ctx.content_rect().width() - 60.0).clamp(280.0, 420.0);
        let modal = egui::Modal::new(egui::Id::unique("screenshot_dialog")).show(ctx, |ui| {
            ui.set_width(width);
            ui.label(RichText::new(t("screenshot.title")));
            ui.add_space(8.0);
            let o = &mut self.options;
            let small = |text: String| RichText::new(text).size(11.0).color(palette.grey);
            ui.label(small(t("screenshot.mode")));
            ui.horizontal(|ui| {
                ui.selectable_value(&mut o.mode, Mode::Full, t("screenshot.mode_full"));
                ui.selectable_value(&mut o.mode, Mode::Window, t("screenshot.mode_window"));
                ui.selectable_value(&mut o.mode, Mode::Area, t("screenshot.mode_area"));
            });
            ui.add_space(4.0);
            ui.label(small(t("screenshot.delay")));
            ui.horizontal(|ui| {
                for d in DELAYS {
                    let text = if d == 0 {
                        t("screenshot.delay_none")
                    } else {
                        t_args("screenshot.delay_seconds", &[("count", &d.to_string())])
                    };
                    ui.selectable_value(&mut o.delay, d, text);
                }
            });
            ui.add_space(4.0);
            ui.checkbox(&mut o.hide_app, t("screenshot.hide"));
            ui.checkbox(&mut o.clipboard, t("screenshot.clipboard"));
            ui.add_space(4.0);
            ui.label(small(t("screenshot.format")));
            ui.horizontal(|ui| {
                ui.selectable_value(&mut o.format, Format::Png, "PNG");
                ui.selectable_value(&mut o.format, Format::Jpg, "JPEG");
            });
            ui.add_space(4.0);
            ui.label(small(t("screenshot.folder")));
            ui.horizontal(|ui| {
                if ui.button(t("screenshot.choose")).clicked() {
                    let mut dialog = rfd::FileDialog::new().set_title(t("files.pick_folder"));
                    if let Some(dir) = o.folder.as_ref().filter(|d| d.is_dir()) {
                        dialog = dialog.set_directory(dir);
                    } else if let Some(dir) = crate::platform::desktop_dir() {
                        dialog = dialog.set_directory(dir);
                    }
                    if let Some(dir) = dialog.pick_folder() {
                        o.folder = Some(dir);
                    }
                }
                let shown = match &o.folder {
                    Some(dir) => dir.to_string_lossy().into_owned(),
                    None => t("screenshot.folder_desktop"),
                };
                ui.add(egui::Label::new(shown).truncate());
            });
            ui.add_space(8.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let ok = egui::Button::new(
                    RichText::new(t("screenshot.start")).color(palette.accent_fg),
                )
                .fill(palette.accent);
                if ui.add(ok).clicked() || ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    answer = Answer::Done(self.options.clone().sanitized());
                }
                if ui.button(t("files.cancel")).clicked() {
                    answer = Answer::Cancel;
                }
            });
        });
        if modal.should_close() && matches!(answer, Answer::Open) {
            answer = Answer::Cancel;
        }
        answer
    }
}
