//! The print window (⌘P): size on the page. Paper, orientation and preview are in the
//! system's own print window that opens next.

use std::sync::Arc;

use eframe::egui::{self, RichText};

use super::dialogs::Answer;
use crate::i18n::t;
use crate::print::PrintImage;
use crate::print::layout::{self, PrintOptions, ScaleMode};
use crate::theme::Palette;

pub struct PrintDialog {
    pub image: Arc<PrintImage>,
    pub options: PrintOptions,
    /// Printable area of the default paper in the picture's orientation (for the note).
    area: Option<(f32, f32)>,
}

impl PrintDialog {
    pub fn new(image: Arc<PrintImage>, options: PrintOptions) -> Self {
        let area = crate::platform::print_area(image.width > image.height);
        Self {
            image,
            options: options.sanitized(),
            area,
        }
    }

    /// True if the chosen size does not fit the (default) page: it will be scaled down.
    fn too_large(&self) -> bool {
        self.area.is_some_and(|area| {
            layout::place(
                area,
                (self.image.width, self.image.height),
                self.image.dpi,
                self.options,
            )
            .is_some_and(|p| p.shrunk)
        })
    }

    pub fn show(&mut self, ctx: &egui::Context, palette: &Palette) -> Answer<PrintOptions> {
        let mut answer = Answer::Open;
        let width = (ctx.content_rect().width() - 60.0).clamp(280.0, 400.0);
        let too_large = self.too_large();
        let modal = egui::Modal::new(egui::Id::unique("print_dialog")).show(ctx, |ui| {
            ui.set_width(width);
            ui.label(RichText::new(t("print.title")));
            let dpi = self
                .image
                .dpi
                .map_or_else(|| t("print.no_dpi"), |d| format!("{d:.0} dpi"));
            ui.label(
                RichText::new(format!(
                    "{} × {} px · {dpi}",
                    self.image.width, self.image.height
                ))
                .size(11.0)
                .color(palette.grey),
            );
            ui.add_space(8.0);
            let o = &mut self.options;
            ui.selectable_value(&mut o.mode, ScaleMode::Fit, t("print.fit"));
            ui.selectable_value(&mut o.mode, ScaleMode::Actual, t("print.actual"));
            ui.horizontal(|ui| {
                ui.selectable_value(&mut o.mode, ScaleMode::Percent, t("print.percent"));
                ui.add_enabled(
                    o.mode == ScaleMode::Percent,
                    egui::DragValue::new(&mut o.percent)
                        .range(1.0..=1000.0)
                        .speed(1.0)
                        .max_decimals(0)
                        .suffix(" %"),
                );
            });
            ui.add_space(4.0);
            ui.checkbox(&mut o.center, t("print.center"));
            if too_large {
                ui.add_space(4.0);
                ui.label(RichText::new(t("print.too_large")).color(palette.grey));
            }
            ui.add_space(8.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let ok = egui::Button::new(RichText::new(t("print.next")).color(palette.accent_fg))
                    .fill(palette.accent);
                if ui.add(ok).clicked() || ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    answer = Answer::Done(self.options.sanitized());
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
