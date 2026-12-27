//! Dialogs of the editor: unsaved changes, first overwrite, JPEG options, resize.

use eframe::egui::{self, RichText};

use super::dialogs::Answer;
use crate::i18n::{t, t_args};
use crate::theme::Palette;

fn accent_button(text: String, palette: &Palette) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text).color(palette.accent_fg)).fill(palette.accent)
}

/// Buttons in a right-aligned row.
fn button_row(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    ui.add_space(10.0);
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), add);
    });
}

fn finish<T>(modal: egui::ModalResponse<()>, answer: Answer<T>) -> Answer<T> {
    if modal.should_close() && matches!(answer, Answer::Open) {
        Answer::Cancel
    } else {
        answer
    }
}

/// The answer to "save the changes?".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnsavedChoice {
    Save,
    Discard,
}

/// Asks what to do with unsaved changes of `name`.
pub fn unsaved(ctx: &egui::Context, palette: &Palette, name: &str) -> Answer<UnsavedChoice> {
    let mut answer = Answer::Open;
    let modal = egui::Modal::new(egui::Id::unique("unsaved")).show(ctx, |ui| {
        ui.set_width(400.0);
        ui.label(RichText::new(t_args(
            "edit.unsaved_title",
            &[("name", name)],
        )));
        ui.add_space(6.0);
        ui.label(t("edit.unsaved_text"));
        button_row(ui, |ui| {
            if ui.add(accent_button(t("edit.save"), palette)).clicked()
                || ui.input(|i| i.key_pressed(egui::Key::Enter))
            {
                answer = Answer::Done(UnsavedChoice::Save);
            }
            if ui.button(t("edit.discard")).clicked() {
                answer = Answer::Done(UnsavedChoice::Discard);
            }
            if ui.button(t("files.cancel")).clicked() {
                answer = Answer::Cancel;
            }
        });
    });
    finish(modal, answer)
}

/// The first ⌘S over an original file.
pub struct OverwriteDialog {
    pub backup: bool,
    pub dont_ask: bool,
}

impl OverwriteDialog {
    /// Returns Done(()) when confirmed; read `backup` and `dont_ask` then.
    pub fn show(&mut self, ctx: &egui::Context, palette: &Palette, name: &str) -> Answer<()> {
        let mut answer = Answer::Open;
        let modal = egui::Modal::new(egui::Id::unique("overwrite")).show(ctx, |ui| {
            ui.set_width(420.0);
            ui.label(RichText::new(t_args(
                "edit.overwrite_title",
                &[("name", name)],
            )));
            ui.add_space(6.0);
            ui.label(t("edit.overwrite_text"));
            ui.add_space(8.0);
            ui.checkbox(&mut self.backup, t("edit.backup"))
                .on_hover_text(t("edit.backup_hint"));
            ui.checkbox(&mut self.dont_ask, t("edit.dont_ask"));
            button_row(ui, |ui| {
                if ui
                    .add(accent_button(t("edit.overwrite"), palette))
                    .clicked()
                    || ui.input(|i| i.key_pressed(egui::Key::Enter))
                {
                    answer = Answer::Done(());
                }
                if ui.button(t("files.cancel")).clicked() {
                    answer = Answer::Cancel;
                }
            });
        });
        finish(modal, answer)
    }
}

/// JPEG options for "Save as".
pub struct JpegDialog {
    pub quality: u8,
    pub keep_exif: bool,
    /// The original is a JPEG (EXIF can be carried over).
    pub has_exif: bool,
}

impl JpegDialog {
    pub fn show(&mut self, ctx: &egui::Context, palette: &Palette, name: &str) -> Answer<()> {
        let mut answer = Answer::Open;
        let modal = egui::Modal::new(egui::Id::unique("jpeg_options")).show(ctx, |ui| {
            ui.set_width(400.0);
            ui.label(RichText::new(t_args("edit.jpeg_title", &[("name", name)])));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.label(t("edit.quality"));
                crate::theme::with_rails(ui, |ui| {
                    ui.add(egui::Slider::new(&mut self.quality, 1..=100))
                });
            });
            ui.label(
                RichText::new(t("edit.quality_hint"))
                    .small()
                    .color(palette.grey),
            );
            ui.add_space(4.0);
            ui.add_enabled(
                self.has_exif,
                egui::Checkbox::new(&mut self.keep_exif, t("edit.keep_exif")),
            );
            button_row(ui, |ui| {
                if ui.add(accent_button(t("edit.save"), palette)).clicked()
                    || ui.input(|i| i.key_pressed(egui::Key::Enter))
                {
                    answer = Answer::Done(());
                }
                if ui.button(t("files.cancel")).clicked() {
                    answer = Answer::Cancel;
                }
            });
        });
        finish(modal, answer)
    }
}

/// Resize: new size in pixels or percent, proportions kept if wanted.
pub struct ResizeDialog {
    original: [usize; 2],
    width: usize,
    height: usize,
    percent: f32,
    in_percent: bool,
    keep: bool,
}

impl ResizeDialog {
    pub fn new(original: [usize; 2]) -> Self {
        Self {
            original,
            width: original[0],
            height: original[1],
            percent: 100.0,
            in_percent: false,
            keep: true,
        }
    }

    /// Done((width, height)) when confirmed.
    pub fn show(&mut self, ctx: &egui::Context, palette: &Palette) -> Answer<(usize, usize)> {
        let mut answer = Answer::Open;
        let [ow, oh] = self.original;
        let modal = egui::Modal::new(egui::Id::unique("resize")).show(ctx, |ui| {
            ui.set_width(360.0);
            ui.label(RichText::new(t("edit.resize_title")));
            ui.label(
                RichText::new(t_args(
                    "edit.resize_now",
                    &[("w", &ow.to_string()), ("h", &oh.to_string())],
                ))
                .color(palette.grey),
            );
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.in_percent, false, t("edit.unit_px"));
                ui.selectable_value(&mut self.in_percent, true, "%");
            });
            ui.add_space(4.0);
            if self.in_percent {
                ui.horizontal(|ui| {
                    ui.label(t("edit.scale"));
                    if ui
                        .add(
                            egui::DragValue::new(&mut self.percent)
                                .range(1.0..=1000.0)
                                .suffix(" %"),
                        )
                        .changed()
                    {
                        self.width = ((ow as f32 * self.percent / 100.0).round() as usize).max(1);
                        self.height = ((oh as f32 * self.percent / 100.0).round() as usize).max(1);
                    }
                });
            } else {
                egui::Grid::new("resize_px").num_columns(2).show(ui, |ui| {
                    ui.label(t("edit.width"));
                    if ui
                        .add(
                            egui::DragValue::new(&mut self.width)
                                .range(1..=65535)
                                .suffix(" px"),
                        )
                        .changed()
                        && self.keep
                    {
                        self.height =
                            ((self.width as f64 * oh as f64 / ow as f64).round() as usize).max(1);
                    }
                    ui.end_row();
                    ui.label(t("edit.height"));
                    if ui
                        .add(
                            egui::DragValue::new(&mut self.height)
                                .range(1..=65535)
                                .suffix(" px"),
                        )
                        .changed()
                        && self.keep
                    {
                        self.width =
                            ((self.height as f64 * ow as f64 / oh as f64).round() as usize).max(1);
                    }
                    ui.end_row();
                });
                ui.checkbox(&mut self.keep, t("edit.keep_ratio"));
            }
            ui.add_space(4.0);
            ui.label(
                RichText::new(t_args(
                    "edit.resize_result",
                    &[
                        ("w", &self.width.to_string()),
                        ("h", &self.height.to_string()),
                    ],
                ))
                .small()
                .color(palette.grey),
            );
            let too_large = self.width.saturating_mul(self.height) > crate::decode::MAX_PIXELS;
            if too_large {
                ui.label(
                    RichText::new(t_args(
                        "edit.resize_too_large",
                        &[("mp", &(crate::decode::MAX_PIXELS / 1_000_000).to_string())],
                    ))
                    .small()
                    .color(palette.danger),
                );
            }
            button_row(ui, |ui| {
                let changed = [self.width, self.height] != self.original;
                if ui
                    .add_enabled(
                        changed && !too_large,
                        accent_button(t("edit.apply"), palette),
                    )
                    .clicked()
                {
                    answer = Answer::Done((self.width, self.height));
                }
                if ui.button(t("files.cancel")).clicked() {
                    answer = Answer::Cancel;
                }
            });
        });
        finish(modal, answer)
    }
}
