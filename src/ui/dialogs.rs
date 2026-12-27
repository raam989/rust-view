//! Small modal windows: rename, and the question when a lossless rotation is not perfect.

use std::path::PathBuf;

use eframe::egui::{self, RichText, text::CCursor, text::CCursorRange};

use crate::i18n::{t, t_args, t_count};
use crate::theme::Palette;

/// What a dialog asks the app to do this frame.
pub enum Answer<T> {
    /// Still open.
    Open,
    Cancel,
    Done(T),
}

pub struct RenameDialog {
    pub path: PathBuf,
    text: String,
    /// Error text of the last attempt (e.g. "already exists").
    pub error: Option<String>,
    /// First frame: focus the field and select the name without the extension.
    fresh: bool,
}

impl RenameDialog {
    pub fn new(path: PathBuf) -> Self {
        let text = crate::files::name_of(&path);
        Self {
            path,
            text,
            error: None,
            fresh: true,
        }
    }

    /// Returns the new name when confirmed.
    pub fn show(&mut self, ctx: &egui::Context, palette: &Palette) -> Answer<String> {
        let mut answer = Answer::Open;
        let modal = egui::Modal::new(egui::Id::unique("rename")).show(ctx, |ui| {
            ui.set_width(380.0);
            ui.label(RichText::new(t("files.rename_title")));
            ui.add_space(8.0);
            let output = egui::TextEdit::singleline(&mut self.text)
                .desired_width(f32::INFINITY)
                .show(ui);
            if self.fresh {
                self.fresh = false;
                let stem = self
                    .text
                    .rsplit_once('.')
                    .map_or(self.text.as_str(), |(s, _)| s);
                let end = stem.chars().count();
                let mut state = output.state.clone();
                state
                    .cursor
                    .set_char_range(Some(CCursorRange::two(CCursor::new(0), CCursor::new(end))));
                state.store(ui.ctx(), output.response.id);
                output.response.request_focus();
            }
            let enter =
                output.response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if let Some(error) = &self.error {
                ui.add_space(4.0);
                ui.label(RichText::new(error).color(palette.danger));
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let ok = egui::Button::new(
                        RichText::new(t("files.rename_ok")).color(palette.accent_fg),
                    )
                    .fill(palette.accent);
                    if ui.add(ok).clicked() || enter {
                        answer = Answer::Done(self.text.clone());
                    }
                    if ui.button(t("files.cancel")).clicked() {
                        answer = Answer::Cancel;
                    }
                });
            });
        });
        if modal.should_close() && matches!(answer, Answer::Open) {
            answer = Answer::Cancel;
        }
        answer
    }
}

/// The choice when a JPEG cannot be turned perfectly losslessly.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotPerfectChoice {
    Trim,
    Reencode,
}

/// Asks whether to trim the edge or re-encode.
pub fn not_perfect(
    ctx: &egui::Context,
    palette: &Palette,
    name: &str,
    cmyk: bool,
) -> Answer<NotPerfectChoice> {
    let mut answer = Answer::Open;
    let modal = egui::Modal::new(egui::Id::unique("not_perfect")).show(ctx, |ui| {
        ui.set_width(420.0);
        ui.label(RichText::new(t_args(
            "files.not_perfect_title",
            &[("name", name)],
        )));
        ui.add_space(6.0);
        ui.label(t("files.not_perfect_text"));
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let trim =
                    egui::Button::new(RichText::new(t("files.trim")).color(palette.accent_fg))
                        .fill(palette.accent);
                if ui.add(trim).on_hover_text(t("files.trim_hint")).clicked() {
                    answer = Answer::Done(NotPerfectChoice::Trim);
                }
                if ui
                    .add_enabled(!cmyk, egui::Button::new(t("files.reencode")))
                    .on_hover_text(t("files.reencode_hint"))
                    .clicked()
                {
                    answer = Answer::Done(NotPerfectChoice::Reencode);
                }
                if ui.button(t("files.cancel")).clicked() {
                    answer = Answer::Cancel;
                }
            });
        });
    });
    if modal.should_close() && matches!(answer, Answer::Open) {
        answer = Answer::Cancel;
    }
    answer
}

/// The window of "move the pictures marked for the Trash": while the marks are still being
/// read (`count`: None), then the question. No key confirms it: Enter must not delete.
pub fn trash_rejected(ctx: &egui::Context, palette: &Palette, count: Option<usize>) -> Answer<()> {
    let mut answer = Answer::Open;
    let modal = egui::Modal::new(egui::Id::unique("trash_rejected")).show(ctx, |ui| {
        ui.set_width(420.0);
        match count {
            None => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(t("marks.purge_reading"));
                });
            }
            Some(n) => {
                ui.label(RichText::new(t_count("marks.purge_title", n, &[])));
                ui.add_space(6.0);
                ui.label(t("marks.purge_text"));
                ui.label(t(if crate::platform::trash_can_undo() {
                    "marks.purge_undo"
                } else {
                    "marks.purge_no_undo"
                }));
            }
        }
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let destructive = RichText::new(t("files.trash")).color(palette.danger);
                if count.is_some() && ui.button(destructive).clicked() {
                    answer = Answer::Done(());
                }
                if ui.button(t("files.cancel")).clicked() {
                    answer = Answer::Cancel;
                }
            });
        });
    });
    if modal.should_close() && matches!(answer, Answer::Open) {
        answer = Answer::Cancel;
    }
    answer
}
