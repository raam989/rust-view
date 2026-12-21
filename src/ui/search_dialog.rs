//! The file search window (⌘F): what to look for, and the running search with its live count.

use std::path::PathBuf;
use std::sync::atomic::Ordering;

use eframe::egui::{self, RichText};

use super::dialogs::Answer;
use crate::i18n::{t, t_count};
use crate::search::options::{KindChoice, SearchSettings, SizeUnit, parse_day, parse_size};
use crate::search::{self, Finished, Msg};
use crate::theme::Palette;

/// A finished search that found something.
pub struct Outcome {
    pub results: Vec<PathBuf>,
    pub limit_reached: bool,
    pub root: PathBuf,
}

pub struct SearchDialog {
    pub root: PathBuf,
    pub s: SearchSettings,
    run: Option<search::Running>,
    found: Vec<PathBuf>,
    /// The last search ended without a result (or was stopped).
    ended: Option<Finished>,
    /// First frame: the name field gets the focus.
    fresh: bool,
    /// A search was started at least once (the choices are worth remembering).
    pub started: bool,
}

impl SearchDialog {
    pub fn new(root: PathBuf, s: SearchSettings) -> Self {
        Self {
            root,
            s,
            run: None,
            found: Vec::new(),
            ended: None,
            fresh: true,
            started: false,
        }
    }

    pub fn start(&mut self) {
        if self.run.is_some() {
            return;
        }
        if let Some(q) = self.s.query(self.root.clone()) {
            self.found.clear();
            self.ended = None;
            self.started = true;
            self.run = Some(search::spawn(q));
        }
    }

    fn cancel(&mut self) {
        if let Some(run) = &self.run {
            run.cancel.store(true, Ordering::Relaxed);
        }
    }

    /// Takes what the search thread sent; a finished search with results ends the window.
    fn poll(&mut self) -> Option<Outcome> {
        let run = self.run.as_ref()?;
        while let Ok(msg) = run.rx.try_recv() {
            match msg {
                Msg::Found(v) => self.found.extend(v),
                Msg::Done(f) => {
                    self.run = None;
                    if !f.cancelled && !self.found.is_empty() {
                        return Some(Outcome {
                            results: std::mem::take(&mut self.found),
                            limit_reached: f.limit_reached,
                            root: self.root.clone(),
                        });
                    }
                    self.ended = Some(f);
                    return None;
                }
            }
        }
        None
    }

    pub fn show(&mut self, ctx: &egui::Context, palette: &Palette) -> Answer<Outcome> {
        if let Some(outcome) = self.poll() {
            return Answer::Done(outcome);
        }
        let running = self.run.is_some();
        if running {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        let width = (ctx.content_rect().width() - 60.0).clamp(300.0, 480.0);
        let mut answer = Answer::Open;
        let (mut start, mut stop) = (false, false);
        let modal = egui::Modal::new(egui::Id::unique("search_dialog")).show(ctx, |ui| {
            ui.set_width(width);
            ui.label(RichText::new(t("search.title")));
            ui.add_space(6.0);
            ui.add_enabled_ui(!running, |ui| {
                self.fields(ui, palette, &mut start);
            });
            ui.add_space(8.0);
            if running {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(t_count("search.searching", self.found.len(), &[]));
                });
            } else if let Some(f) = &self.ended {
                let text = if f.cancelled {
                    t_count("search.stopped", f.found, &[])
                } else {
                    t("search.no_results")
                };
                ui.label(RichText::new(text).color(palette.grey));
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if running {
                        if ui.button(t("files.cancel")).clicked() {
                            stop = true;
                        }
                        return;
                    }
                    let ok = egui::Button::new(
                        RichText::new(t("search.start")).color(palette.accent_fg),
                    )
                    .fill(palette.accent);
                    let valid = self.s.query(self.root.clone()).is_some();
                    if ui.add_enabled(valid, ok).clicked() {
                        start = true;
                    }
                    if ui.button(t("files.cancel")).clicked() {
                        answer = Answer::Cancel;
                    }
                });
            });
        });
        if start {
            self.start();
        }
        if stop {
            self.cancel();
        }
        if modal.should_close() && matches!(answer, Answer::Open) {
            if running {
                self.cancel();
            } else {
                answer = Answer::Cancel;
            }
        }
        if matches!(answer, Answer::Cancel) {
            self.cancel();
        }
        answer
    }

    fn fields(&mut self, ui: &mut egui::Ui, palette: &Palette, start: &mut bool) {
        ui.label(
            RichText::new(t("search.folder"))
                .size(11.0)
                .color(palette.grey),
        );
        ui.horizontal(|ui| {
            if ui.button(t("search.choose")).clicked() {
                let dialog = rfd::FileDialog::new()
                    .set_title(t("files.pick_folder"))
                    .set_directory(&self.root);
                if let Some(dir) = dialog.pick_folder() {
                    self.root = dir;
                }
            }
            ui.add(egui::Label::new(self.root.to_string_lossy().into_owned()).truncate());
        });
        ui.checkbox(&mut self.s.subfolders, t("search.subfolders"));
        ui.add_space(4.0);
        ui.label(
            RichText::new(t("search.name"))
                .size(11.0)
                .color(palette.grey),
        );
        let name = ui.add(
            egui::TextEdit::singleline(&mut self.s.name)
                .desired_width(f32::INFINITY)
                .hint_text(t("search.name_hint")),
        );
        if std::mem::take(&mut self.fresh) {
            name.request_focus();
        }
        if name.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            *start = true;
        }
        ui.label(
            RichText::new(t("search.name_help"))
                .size(11.0)
                .color(palette.grey),
        );
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label(t("search.kind"));
            egui::ComboBox::from_id_salt("search_kind")
                .selected_text(t(kind_key(self.s.kind)))
                .show_ui(ui, |ui| {
                    for k in [
                        KindChoice::Images,
                        KindChoice::ImagesVideos,
                        KindChoice::All,
                        KindChoice::Custom,
                    ] {
                        ui.selectable_value(&mut self.s.kind, k, t(kind_key(k)));
                    }
                });
            if self.s.kind == KindChoice::Custom {
                let empty = self.s.extension_list().is_empty();
                let mut edit = egui::TextEdit::singleline(&mut self.s.extensions)
                    .desired_width(120.0)
                    .hint_text("jpg, png");
                if empty {
                    edit = edit.text_color(palette.danger);
                }
                ui.add(edit);
            }
        });
        ui.add_space(4.0);
        ui.label(
            RichText::new(t("search.modified"))
                .size(11.0)
                .color(palette.grey),
        );
        ui.horizontal(|ui| {
            ui.label(t("search.from"));
            day_field(ui, &mut self.s.date_from, palette);
            ui.label(t("search.to"));
            day_field(ui, &mut self.s.date_to, palette);
        });
        ui.add_space(4.0);
        ui.label(
            RichText::new(t("search.size"))
                .size(11.0)
                .color(palette.grey),
        );
        ui.horizontal(|ui| {
            let unit = self.s.size_unit;
            ui.label(t("search.at_least"));
            size_field(ui, &mut self.s.size_min, unit, palette);
            ui.label(t("search.at_most"));
            size_field(ui, &mut self.s.size_max, unit, palette);
            egui::ComboBox::from_id_salt("search_unit")
                .selected_text(unit_name(unit))
                .width(60.0)
                .show_ui(ui, |ui| {
                    for u in [SizeUnit::Kb, SizeUnit::Mb] {
                        ui.selectable_value(&mut self.s.size_unit, u, unit_name(u));
                    }
                });
        });
        if self.s.query(self.root.clone()).is_none() {
            ui.label(RichText::new(t("search.invalid")).color(palette.danger));
        }
    }
}

fn day_field(ui: &mut egui::Ui, text: &mut String, palette: &Palette) {
    let bad = parse_day(text).is_err();
    let mut edit = egui::TextEdit::singleline(text)
        .desired_width(120.0)
        .hint_text(t("search.date_hint"));
    if bad {
        edit = edit.text_color(palette.danger);
    }
    ui.add(edit);
}

fn size_field(ui: &mut egui::Ui, text: &mut String, unit: SizeUnit, palette: &Palette) {
    let bad = parse_size(text, unit).is_err();
    let mut edit = egui::TextEdit::singleline(text).desired_width(60.0);
    if bad {
        edit = edit.text_color(palette.danger);
    }
    ui.add(edit);
}

fn unit_name(u: SizeUnit) -> &'static str {
    match u {
        SizeUnit::Kb => "KB",
        SizeUnit::Mb => "MB",
    }
}

fn kind_key(k: KindChoice) -> &'static str {
    match k {
        KindChoice::Images => "search.kind_images",
        KindChoice::ImagesVideos => "search.kind_media",
        KindChoice::All => "search.kind_all",
        KindChoice::Custom => "search.kind_custom",
    }
}
