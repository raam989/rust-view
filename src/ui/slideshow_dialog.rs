//! The slideshow window (W): time per image, order, loop, full screen, file name, videos.

use eframe::egui::{self, RichText};

use super::dialogs::Answer;
use crate::i18n::t;
use crate::slideshow::options::{MAX_INTERVAL, MIN_INTERVAL};
use crate::slideshow::{Order, SlideshowOptions, VideoMode};
use crate::theme::Palette;

pub struct SlideshowDialog {
    pub options: SlideshowOptions,
    /// How many files the slideshow will show (for the header line).
    pub count: usize,
}

impl SlideshowDialog {
    pub fn new(options: SlideshowOptions, count: usize) -> Self {
        Self {
            options: options.sanitized(),
            count,
        }
    }

    pub fn show(&mut self, ctx: &egui::Context, palette: &Palette) -> Answer<SlideshowOptions> {
        let mut answer = Answer::Open;
        let width = (ctx.content_rect().width() - 60.0).clamp(280.0, 400.0);
        let modal = egui::Modal::new(egui::Id::unique("slideshow_dialog")).show(ctx, |ui| {
            ui.set_width(width);
            ui.label(RichText::new(t("slideshow.title")));
            ui.label(
                RichText::new(crate::i18n::t_count("slideshow.count", self.count, &[]))
                    .size(11.0)
                    .color(palette.grey),
            );
            ui.add_space(8.0);
            let o = &mut self.options;
            ui.horizontal(|ui| {
                ui.label(t("slideshow.interval"));
                ui.add(
                    egui::DragValue::new(&mut o.interval)
                        .range(MIN_INTERVAL..=MAX_INTERVAL)
                        .speed(0.1)
                        .max_decimals(1)
                        .suffix(" s"),
                );
            });
            ui.add_space(4.0);
            ui.label(
                RichText::new(t("slideshow.order"))
                    .size(11.0)
                    .color(palette.grey),
            );
            ui.horizontal(|ui| {
                ui.selectable_value(&mut o.order, Order::Sorted, t("slideshow.order_sorted"));
                ui.selectable_value(&mut o.order, Order::Random, t("slideshow.order_random"));
            });
            ui.add_space(4.0);
            ui.checkbox(&mut o.looping, t("slideshow.loop"));
            ui.checkbox(&mut o.fullscreen, t("slideshow.fullscreen"));
            ui.checkbox(&mut o.show_name, t("slideshow.show_name"));
            ui.add_space(4.0);
            ui.label(
                RichText::new(t("slideshow.videos"))
                    .size(11.0)
                    .color(palette.grey),
            );
            ui.horizontal(|ui| {
                ui.selectable_value(
                    &mut o.videos,
                    VideoMode::PlayToEnd,
                    t("slideshow.videos_play"),
                );
                ui.selectable_value(&mut o.videos, VideoMode::Skip, t("slideshow.videos_skip"));
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let ok = egui::Button::new(
                        RichText::new(t("slideshow.start")).color(palette.accent_fg),
                    )
                    .fill(palette.accent);
                    if ui.add(ok).clicked() || ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        answer = Answer::Done(self.options.sanitized());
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
