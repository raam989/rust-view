//! The batch window: opening it, running convert / rename as a batch, the result toast,
//! developer actions.

use std::path::PathBuf;

#[cfg(feature = "dev-tools")]
use eframe::egui;

use super::RustViewApp;
use super::grid_ops::{Done, Kind};
use crate::batch::convert::{self, ConvertSummary};
use crate::batch::options::{BatchSettings, Mode};
#[cfg(feature = "dev-tools")]
use crate::batch::options::{FormatChoice, ResizeChoice};
use crate::batch::pattern::{self, RenameSummary};
use crate::editor::effect_tool::EffectSettings;
use crate::editor::effects::Effect;
use crate::editor::effects::EffectKind;
use crate::editor::pixels::Pixels;
use crate::i18n::{t, t_count};
use crate::ui::batch_dialog::BatchDialog;
use crate::ui::toast::Toast;

impl RustViewApp {
    /// The files a batch acts on, and whether that is the whole folder: the grid's
    /// selection, else every file of the folder in its current order.
    fn batch_targets(&self) -> (Vec<PathBuf>, bool) {
        let Some(folder) = self.folder.as_ref() else {
            return (Vec::new(), false);
        };
        match &self.grid {
            Some(g) if !g.sel.is_empty() => (g.targets(Some(folder)), false),
            _ => (folder.paths().to_vec(), true),
        }
    }

    /// B / the menu: opens the batch window.
    pub(super) fn batch_action(&mut self) {
        if self.modal_busy() {
            return;
        }
        let (targets, whole) = self.batch_targets();
        if targets.is_empty() {
            return;
        }
        self.files.batch = Some(BatchDialog::new(
            targets,
            whole,
            self.settings.batch.clone(),
            self.settings.effects.clone(),
        ));
    }

    /// The window's Start: remembers the choices and runs the batch.
    pub(super) fn start_batch_window(&mut self) {
        let Some(d) = self.files.batch.take() else {
            return;
        };
        self.settings.batch = d.s.clone();
        self.settings.effects.sharpen_amount = d.fx.sharpen_amount;
        self.settings.effects.sharpen_radius = d.fx.sharpen_radius;
        self.settings.effects.wm_text = d.fx.wm_text.clone();
        self.settings.save();
        self.run_batch(d.targets, d.s, d.fx);
    }

    /// Runs convert / rename / both on a background thread.
    fn run_batch(&mut self, targets: Vec<PathBuf>, s: BatchSettings, fx: EffectSettings) {
        if self.grid_op.is_some() || targets.is_empty() {
            return;
        }
        let total = targets.len();
        if s.mode == Mode::Rename {
            let pattern = s.pattern();
            self.spawn_work(Kind::Rename, total, move |p| {
                Done::Rename(pattern::rename_all(&targets, &pattern, p))
            });
            return;
        }
        let kind = Kind::Convert;
        self.spawn_work(kind, total, move |p| {
            let watermark = if s.watermark {
                match watermark_of(&fx) {
                    Ok(w) => Some(w),
                    Err(key) => return Done::Failed(key),
                }
            } else {
                None
            };
            let job = s.job(&fx, watermark);
            Done::Convert(convert::convert_all(&targets, &job, p))
        });
    }

    pub(super) fn finish_convert(&mut self, s: ConvertSummary) {
        let first = s.outputs.first().cloned();
        let here = self
            .folder
            .as_ref()
            .and_then(|f| f.paths().first())
            .and_then(|p| p.parent().map(|d| d.to_path_buf()));
        let mut in_folder = false;
        for out in &s.outputs {
            crate::grid::store::forget(out);
            self.marks.forget([out]);
            self.cache.remove(out);
            if let Some(g) = self.grid.as_mut() {
                g.invalidate(out);
            }
            in_folder |= out.parent() == here.as_deref();
        }
        if in_folder && self.search.is_none() {
            self.rescan();
        }
        if s.done == 0 && s.failed > 0 {
            let error = s.first_error.as_deref().unwrap_or("?");
            self.toast(Toast::error(crate::i18n::t_args(
                "files.failed",
                &[("error", error)],
            )));
            return;
        }
        let mut parts = vec![t_count("batch.converted", s.done, &[])];
        let extra = [
            ("batch.part_exists", s.skipped_exists),
            ("batch.part_same", s.skipped_same),
            ("batch.part_media", s.skipped_media),
            ("batch.part_first_frame", s.first_frame_only),
            ("batch.part_exif", s.exif_dropped),
            ("grid.part_failed", s.failed),
        ];
        for (key, n) in extra {
            if n > 0 {
                parts.push(t_count(key, n, &[]));
            }
        }
        if s.cancelled {
            parts.push(t("grid.cancelled"));
        }
        self.toast(Toast::info(parts.join(" · ")).with_reveal(first));
    }

    pub(super) fn finish_rename_batch(&mut self, s: RenameSummary) {
        if !s.renamed.is_empty() {
            self.renamed_many(&s.renamed);
        }
        let undo = s.undo();
        let can_undo = undo.is_some();
        if let Some(undo) = undo {
            self.push_undo(undo);
        }
        if s.done == 0 && s.failed > 0 {
            let error = s.first_error.as_deref().unwrap_or("?");
            self.toast(Toast::error(crate::i18n::t_args(
                "files.failed",
                &[("error", error)],
            )));
            return;
        }
        let mut parts = vec![t_count("batch.renamed", s.done, &[])];
        let extra = [
            ("batch.part_same_name", s.skipped_same),
            ("batch.part_blocked", s.skipped_blocked),
            ("grid.part_failed", s.failed),
        ];
        for (key, n) in extra {
            if n > 0 {
                parts.push(t_count(key, n, &[]));
            }
        }
        if s.cancelled {
            parts.push(t("grid.cancelled"));
        }
        self.toast(Toast::info(parts.join(" · ")).with_undo(can_undo));
    }

    /// Developer actions: `batch-dialog`, `batch-dialog-rename-demo`,
    /// `batch-convert:FMT:LONGSIDE[:SUBFOLDER]` (FMT: keep, jpg, png, webp, tiff, bmp;
    /// LONGSIDE 0: no resize; SUBFOLDER default "converted", empty: the source folder), `batch-rename:PATTERN`. The last two run at once, without the window.
    #[cfg(feature = "dev-tools")]
    pub(super) fn dev_batch(&mut self, name: &str, ctx: &egui::Context) -> bool {
        match name {
            "batch-dialog" => self.batch_action(),
            "batch-dialog-rename-demo" => {
                self.batch_action();
                if let Some(d) = self.files.batch.as_mut() {
                    d.s.mode = Mode::Rename;
                    d.s.pattern = "test_###".to_owned();
                }
            }
            _ => {
                let mut s = BatchSettings::default();
                if let Some(arg) = name.strip_prefix("batch-convert:") {
                    let mut parts = arg.splitn(3, ':');
                    let (fmt, side) = (parts.next().unwrap_or(""), parts.next().unwrap_or("0"));
                    if let Some(sub) = parts.next() {
                        s.subfolder = sub.to_owned();
                    }
                    let (Some(format), Ok(side)) = (FormatChoice::from_name(fmt), side.parse())
                    else {
                        log::warn!("bad developer action {name}");
                        return true;
                    };
                    s.format = format;
                    if side > 0 {
                        s.resize = ResizeChoice::LongSide;
                        s.long_side = side;
                    }
                } else if let Some(pattern) = name.strip_prefix("batch-rename:") {
                    s.mode = Mode::Rename;
                    s.pattern = pattern.to_owned();
                } else {
                    return false;
                }
                let (targets, _) = self.batch_targets();
                self.run_batch(targets, s, self.settings.effects.clone());
                ctx.request_repaint();
            }
        }
        true
    }
}

/// The watermark of the editor's settings, with its image loaded (on a worker thread).
fn watermark_of(
    fx: &EffectSettings,
) -> Result<crate::editor::effects::watermark::Watermark, &'static str> {
    use crate::editor::effects::watermark::WatermarkContent;
    let logo = if fx.wm_image {
        let d = crate::decode::decode(std::path::Path::new(&fx.wm_image_path), None)
            .map_err(|_| "batch.wm_failed")?;
        let pixels = std::sync::Arc::new(Pixels::from_decoded(&d.image, d.orientation));
        Some(crate::editor::effect_tool::Logo::loaded(
            fx.wm_image_path.clone(),
            pixels,
        ))
    } else {
        None
    };
    match fx.effect(EffectKind::Watermark, logo.as_ref()) {
        Effect::Watermark(w) => match &w.content {
            WatermarkContent::Image { pixels: None, .. } => Err("batch.wm_failed"),
            _ => Ok(w),
        },
        _ => Err("batch.wm_failed"),
    }
}
