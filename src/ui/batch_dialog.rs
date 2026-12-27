//! The batch window (B): convert, rename, or both, for the selected files or the whole folder.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};

use eframe::egui::{self, RichText};

use super::dialogs::Answer;
use crate::batch::options::{
    BatchSettings, ConflictChoice, FormatChoice, Mode, ResizeChoice, TurnChoice,
};
use crate::batch::pattern;
use crate::editor::effect_tool::EffectSettings;
use crate::i18n::{t, t_count};
use crate::theme::Palette;

/// How many new names the preview lists.
const PREVIEW: usize = 5;

/// The names the pattern gives: the first few, and every clash.
struct Names {
    /// The settings these names are for.
    key: String,
    first: Vec<(String, String)>,
    /// Indexes of the files that share a new name with another one.
    clashes: Vec<usize>,
}

pub struct BatchDialog {
    pub targets: Vec<PathBuf>,
    /// The targets are the whole folder (nothing was selected).
    pub whole_folder: bool,
    pub s: BatchSettings,
    /// Effect settings the window edits (sharpen, watermark text); the rest is carried along.
    pub fx: EffectSettings,
    names: Option<Names>,
    /// The names being calculated (key, result).
    pending: Option<(String, Receiver<Names>)>,
}

impl BatchDialog {
    pub fn new(
        targets: Vec<PathBuf>,
        whole_folder: bool,
        s: BatchSettings,
        fx: EffectSettings,
    ) -> Self {
        Self {
            targets,
            whole_folder,
            s,
            fx,
            names: None,
            pending: None,
        }
    }

    /// What the settings say about the names: only these change the preview.
    fn names_key(&self) -> String {
        let s = &self.s;
        format!(
            "{:?}|{}|{}|{}|{:?}|{:?}|{:?}|{:?}|{}|{:?}|{:?}|{}",
            s.mode,
            s.pattern,
            s.start,
            s.step,
            s.format,
            s.use_folder,
            s.folder,
            s.subfolder,
            s.only_shrink,
            s.resize_mode(),
            s.turn,
            self.targets.len()
        )
    }

    /// Starts the calculation of the new names when the settings changed; takes a finished
    /// one. The reads (dates, sizes) happen off the UI thread.
    fn update_names(&mut self) {
        if !self.s.mode.renames() {
            self.names = None;
            self.pending = None;
            return;
        }
        if let Some((key, rx)) = &self.pending
            && let Ok(names) = rx.try_recv()
        {
            debug_assert_eq!(&names.key, key);
            self.names = Some(names);
            self.pending = None;
        }
        let key = self.names_key();
        let known = self.names.as_ref().is_some_and(|n| n.key == key)
            || self.pending.as_ref().is_some_and(|(k, _)| *k == key);
        if known {
            return;
        }
        let (tx, rx) = channel();
        let targets = Arc::new(self.targets.clone());
        let s = self.s.clone();
        self.pending = Some((key.clone(), rx));
        std::thread::spawn(move || {
            let size_of = |p: &std::path::Path| pattern::header_size(p).map(|z| s.output_size(z));
            let new = pattern::plan(&targets, &s.pattern(), &s.ext(), &size_of);
            let first = targets
                .iter()
                .zip(&new)
                .take(PREVIEW)
                .map(|(old, new)| (crate::files::name_of(old), crate::files::name_of(new)))
                .collect();
            let clashes = pattern::clashes(&new);
            let _ = tx.send(Names {
                key,
                first,
                clashes,
            });
            crate::wake::wake();
        });
    }

    /// The names for the current settings are known (not stale, not being calculated).
    fn names_ready(&self) -> Option<&Names> {
        let key = self.names_key();
        self.names.as_ref().filter(|n| n.key == key)
    }

    /// The watermark has something to draw.
    fn watermark_ok(&self) -> bool {
        if self.fx.wm_image {
            !self.fx.wm_image_path.is_empty()
        } else {
            !self.fx.wm_text.trim().is_empty()
        }
    }

    /// Why Start is not possible (a text key), or None.
    fn blocked(&self) -> Option<&'static str> {
        let s = &self.s;
        if self.targets.is_empty() {
            return Some("batch.none");
        }
        if s.mode.renames() {
            if s.pattern.trim().is_empty() {
                return Some("batch.pattern_empty");
            }
            match self.names_ready() {
                None => return Some("batch.computing"),
                Some(n) if !n.clashes.is_empty() => return Some("batch.clash"),
                _ => {}
            }
        }
        if s.mode.converts() {
            if s.use_folder && s.folder.is_none() {
                return Some("batch.out_none");
            }
            if s.watermark && !self.watermark_ok() {
                return Some("batch.wm_empty");
            }
        }
        None
    }

    pub fn show(&mut self, ctx: &egui::Context, palette: &Palette) -> Answer<()> {
        self.update_names();
        let screen = ctx.content_rect();
        let width = (screen.width() - 60.0).clamp(300.0, 520.0);
        let split = screen.height() >= 650.0 && self.s.mode == Mode::Both;
        let rename_height = if split { 270.0 } else { 0.0 };
        let scroll_height = (screen.height() - 190.0 - rename_height).max(100.0);
        let mut answer = Answer::Open;
        let modal = egui::Modal::new(egui::Id::unique("batch_dialog")).show(ctx, |ui| {
            ui.set_width(width);
            ui.label(RichText::new(t_count(
                "batch.title",
                self.targets.len(),
                &[],
            )));
            ui.label(
                RichText::new(t(if self.whole_folder {
                    "batch.whole_folder"
                } else {
                    "batch.selection"
                }))
                .color(palette.grey),
            );
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                for (mode, key) in [
                    (Mode::Convert, "batch.mode_convert"),
                    (Mode::Rename, "batch.mode_rename"),
                    (Mode::Both, "batch.mode_both"),
                ] {
                    ui.selectable_value(&mut self.s.mode, mode, t(key));
                }
            });
            ui.add_space(4.0);
            let (draw_convert, draw_rename) = (self.s.mode.converts(), self.s.mode.renames());
            egui::ScrollArea::vertical()
                .max_height(scroll_height)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    if draw_convert {
                        self.convert_section(ui, palette);
                    }
                    if draw_rename && !split {
                        if draw_convert {
                            ui.separator();
                        }
                        self.rename_section(ui, palette);
                    }
                });
            if split {
                ui.separator();
                self.rename_section(ui, palette);
            }
            ui.add_space(6.0);
            let blocked = self.blocked();
            if let Some(key) = blocked
                && !matches!(key, "batch.computing" | "batch.none")
            {
                ui.label(RichText::new(t(key)).color(palette.danger));
            }
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let ok =
                        egui::Button::new(RichText::new(t("batch.start")).color(palette.accent_fg))
                            .fill(palette.accent);
                    if ui.add_enabled(blocked.is_none(), ok).clicked() {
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

    fn convert_section(&mut self, ui: &mut egui::Ui, palette: &Palette) {
        let s = &mut self.s;
        egui::Grid::new("batch_convert")
            .num_columns(2)
            .spacing([10.0, 6.0])
            .show(ui, |ui| {
                ui.label(t("batch.format"));
                egui::ComboBox::from_id_salt("batch_format")
                    .selected_text(format_name(s.format))
                    .show_ui(ui, |ui| {
                        for f in FormatChoice::ALL {
                            ui.selectable_value(&mut s.format, f, format_name(f));
                        }
                    });
                ui.end_row();
                if matches!(s.format, FormatChoice::Keep | FormatChoice::Jpeg) {
                    ui.label(t("batch.quality"));
                    crate::theme::with_rails(ui, |ui| {
                        ui.add(egui::Slider::new(&mut s.quality, 1..=100))
                    });
                    ui.end_row();
                }
                ui.label(t("batch.resize"));
                egui::ComboBox::from_id_salt("batch_resize")
                    .selected_text(t(resize_key(s.resize)))
                    .show_ui(ui, |ui| {
                        for r in [
                            ResizeChoice::None,
                            ResizeChoice::LongSide,
                            ResizeChoice::Fit,
                            ResizeChoice::Percent,
                        ] {
                            ui.selectable_value(&mut s.resize, r, t(resize_key(r)));
                        }
                    });
                ui.end_row();
                if s.resize != ResizeChoice::None {
                    ui.label("");
                    ui.horizontal_wrapped(|ui| {
                        match s.resize {
                            ResizeChoice::LongSide => {
                                ui.add(egui::DragValue::new(&mut s.long_side).range(1..=100_000));
                                ui.label(t("batch.px"));
                            }
                            ResizeChoice::Fit => {
                                ui.add(egui::DragValue::new(&mut s.fit_w).range(1..=100_000));
                                ui.label("×");
                                ui.add(egui::DragValue::new(&mut s.fit_h).range(1..=100_000));
                                ui.label(t("batch.px"));
                            }
                            ResizeChoice::Percent => {
                                ui.add(
                                    egui::DragValue::new(&mut s.percent)
                                        .range(1.0..=1000.0)
                                        .suffix(" %"),
                                );
                            }
                            ResizeChoice::None => {}
                        }
                        ui.checkbox(&mut s.only_shrink, t("batch.only_shrink"));
                    });
                    ui.end_row();
                }
                ui.label(t("batch.turn"));
                egui::ComboBox::from_id_salt("batch_turn")
                    .selected_text(t(turn_key(s.turn)))
                    .show_ui(ui, |ui| {
                        for turn in TurnChoice::ALL {
                            ui.selectable_value(&mut s.turn, turn, t(turn_key(turn)));
                        }
                    });
                ui.end_row();
            });
        ui.add_space(4.0);
        ui.checkbox(&mut s.sharpen, t("batch.sharpen"));
        if s.sharpen {
            ui.horizontal(|ui| {
                ui.add_space(20.0);
                ui.label(t("batch.sharpen_amount"));
                ui.add(egui::DragValue::new(&mut self.fx.sharpen_amount).range(0..=500));
                ui.label(t("batch.sharpen_radius"));
                ui.add(
                    egui::DragValue::new(&mut self.fx.sharpen_radius)
                        .range(0.5..=10.0)
                        .speed(0.05),
                );
            });
        }
        ui.checkbox(&mut s.watermark, t("batch.watermark"));
        if s.watermark {
            ui.horizontal_wrapped(|ui| {
                ui.add_space(20.0);
                if self.fx.wm_image {
                    let file = crate::files::name_of(std::path::Path::new(&self.fx.wm_image_path));
                    ui.label(crate::i18n::t_args("batch.wm_image", &[("name", &file)]));
                } else {
                    ui.label(t("batch.wm_text"));
                    ui.add(
                        egui::TextEdit::singleline(&mut self.fx.wm_text)
                            .desired_width(180.0)
                            .char_limit(200),
                    );
                }
            });
            ui.horizontal(|ui| {
                ui.add_space(20.0);
                ui.label(
                    RichText::new(t("batch.wm_hint"))
                        .size(11.0)
                        .color(palette.grey),
                );
            });
        }
        ui.checkbox(&mut s.keep_exif, t("batch.keep_exif"));
        ui.checkbox(&mut s.keep_date, t("batch.keep_date"));
        ui.add_space(4.0);
        ui.label(
            RichText::new(t("batch.output"))
                .size(11.0)
                .color(palette.grey),
        );
        ui.radio_value(&mut s.use_folder, false, t("batch.out_sub"));
        if !s.use_folder {
            ui.horizontal(|ui| {
                ui.add_space(20.0);
                ui.add(
                    egui::TextEdit::singleline(&mut s.subfolder)
                        .desired_width(140.0)
                        .hint_text(t("batch.out_sub_hint")),
                );
            });
            if s.subfolder.trim().is_empty() {
                ui.horizontal(|ui| {
                    ui.add_space(20.0);
                    ui.label(
                        RichText::new(t("batch.out_sub_hint"))
                            .size(11.0)
                            .color(palette.grey),
                    );
                });
            }
        }
        ui.radio_value(&mut s.use_folder, true, t("batch.out_folder"));
        if s.use_folder {
            ui.horizontal_wrapped(|ui| {
                ui.add_space(20.0);
                if ui.button(t("batch.out_pick")).clicked() {
                    let start = s.folder.clone().or_else(|| {
                        self.targets
                            .first()
                            .and_then(|p| p.parent().map(|d| d.to_path_buf()))
                    });
                    let mut dialog = rfd::FileDialog::new().set_title(t("files.pick_folder"));
                    if let Some(dir) = start {
                        dialog = dialog.set_directory(dir);
                    }
                    if let Some(dir) = dialog.pick_folder() {
                        s.folder = Some(dir);
                    }
                }
                match &s.folder {
                    Some(d) => ui.label(d.to_string_lossy().into_owned()),
                    None => ui.label(RichText::new(t("batch.out_none")).color(palette.grey)),
                };
            });
        }
        ui.add_space(4.0);
        ui.label(
            RichText::new(t("batch.conflict"))
                .size(11.0)
                .color(palette.grey),
        );
        ui.horizontal_wrapped(|ui| {
            for (c, key) in [
                (ConflictChoice::Number, "batch.c_number"),
                (ConflictChoice::Skip, "batch.c_skip"),
                (ConflictChoice::Overwrite, "batch.c_overwrite"),
            ] {
                ui.selectable_value(&mut s.conflict, c, t(key));
            }
        });
    }

    fn rename_section(&mut self, ui: &mut egui::Ui, palette: &Palette) {
        ui.label(
            RichText::new(t("batch.pattern"))
                .size(11.0)
                .color(palette.grey),
        );
        ui.add(
            egui::TextEdit::singleline(&mut self.s.pattern)
                .desired_width(f32::INFINITY)
                .hint_text("holiday_###"),
        );
        ui.horizontal(|ui| {
            ui.label(t("batch.start_at"));
            ui.add(egui::DragValue::new(&mut self.s.start).range(0..=1_000_000_000));
            ui.label(t("batch.step"));
            ui.add(egui::DragValue::new(&mut self.s.step).range(0..=1_000_000));
        });
        ui.label(
            RichText::new(t("batch.tokens"))
                .size(11.0)
                .color(palette.grey),
        );
        ui.add_space(4.0);
        ui.label(
            RichText::new(t("batch.preview"))
                .size(11.0)
                .color(palette.grey),
        );
        match self.names_ready() {
            Some(n) => {
                for (i, (old, new)) in n.first.iter().enumerate() {
                    let clash = n.clashes.contains(&i);
                    let text = RichText::new(format!("{old}  →  {new}"));
                    let text = if clash {
                        text.color(palette.danger)
                    } else {
                        text
                    };
                    ui.add(egui::Label::new(text).truncate());
                }
                let clashing = n.clashes.len();
                if clashing > 0 {
                    ui.label(
                        RichText::new(t_count("batch.clash_count", clashing, &[]))
                            .color(palette.danger),
                    );
                }
            }
            None => {
                ui.label(RichText::new(t("batch.computing")).color(palette.grey));
            }
        }
        if self.targets.len() > PREVIEW {
            ui.label(
                RichText::new(t_count("batch.more", self.targets.len() - PREVIEW, &[]))
                    .color(palette.grey),
            );
        }
    }
}

fn format_name(f: FormatChoice) -> String {
    match f {
        FormatChoice::Keep => t("batch.format_keep"),
        FormatChoice::Jpeg => "JPEG".to_owned(),
        FormatChoice::Png => "PNG".to_owned(),
        FormatChoice::WebP => "WebP".to_owned(),
        FormatChoice::Tiff => "TIFF".to_owned(),
        FormatChoice::Bmp => "BMP".to_owned(),
    }
}

fn resize_key(r: ResizeChoice) -> &'static str {
    match r {
        ResizeChoice::None => "batch.resize_none",
        ResizeChoice::LongSide => "batch.resize_long",
        ResizeChoice::Fit => "batch.resize_fit",
        ResizeChoice::Percent => "batch.resize_percent",
    }
}

fn turn_key(r: TurnChoice) -> &'static str {
    match r {
        TurnChoice::None => "batch.turn_none",
        TurnChoice::Right => "batch.turn_right",
        TurnChoice::Half => "batch.turn_half",
        TurnChoice::Left => "batch.turn_left",
        TurnChoice::FlipH => "batch.turn_flip_h",
        TurnChoice::FlipV => "batch.turn_flip_v",
    }
}
