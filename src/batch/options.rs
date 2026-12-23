//! The batch window's choices (stored in settings.json as `batch`) and how they become a
//! `ConvertJob` / `Pattern`.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::convert::{Conflict, ConvertJob, Naming, OutDir, OutFormat, ResizeMode};
use super::pattern::{Ext, Pattern};
use crate::decode::Orientation;
use crate::editor::effect_tool::EffectSettings;
use crate::editor::effects::watermark::Watermark;
use crate::editor::save::Format;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    #[default]
    Convert,
    Rename,
    Both,
}

impl Mode {
    pub fn converts(self) -> bool {
        self != Mode::Rename
    }

    pub fn renames(self) -> bool {
        self != Mode::Convert
    }
}

/// The output format choice (Keep = the source's own).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum FormatChoice {
    #[default]
    Keep,
    Jpeg,
    Png,
    WebP,
    Tiff,
    Bmp,
}

impl FormatChoice {
    pub const ALL: [FormatChoice; 6] = [
        FormatChoice::Keep,
        FormatChoice::Jpeg,
        FormatChoice::Png,
        FormatChoice::WebP,
        FormatChoice::Tiff,
        FormatChoice::Bmp,
    ];

    pub fn out(self) -> OutFormat {
        match self {
            FormatChoice::Keep => OutFormat::Keep,
            FormatChoice::Jpeg => OutFormat::To(Format::Jpeg),
            FormatChoice::Png => OutFormat::To(Format::Png),
            FormatChoice::WebP => OutFormat::To(Format::WebP),
            FormatChoice::Tiff => OutFormat::To(Format::Tiff),
            FormatChoice::Bmp => OutFormat::To(Format::Bmp),
        }
    }

    /// From a short name ("jpg", "png"...), for the developer actions.
    #[cfg(feature = "dev-tools")]
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name.to_lowercase().as_str() {
            "keep" => Self::Keep,
            "jpg" | "jpeg" => Self::Jpeg,
            "png" => Self::Png,
            "webp" => Self::WebP,
            "tif" | "tiff" => Self::Tiff,
            "bmp" => Self::Bmp,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ResizeChoice {
    #[default]
    None,
    LongSide,
    Fit,
    Percent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum TurnChoice {
    #[default]
    None,
    Right,
    Half,
    Left,
    FlipH,
    FlipV,
}

impl TurnChoice {
    pub const ALL: [TurnChoice; 6] = [
        TurnChoice::None,
        TurnChoice::Right,
        TurnChoice::Half,
        TurnChoice::Left,
        TurnChoice::FlipH,
        TurnChoice::FlipV,
    ];

    pub fn orientation(self) -> Orientation {
        match self {
            TurnChoice::None => Orientation::Normal,
            TurnChoice::Right => Orientation::Rotate90,
            TurnChoice::Half => Orientation::Rotate180,
            TurnChoice::Left => Orientation::Rotate270,
            TurnChoice::FlipH => Orientation::FlipH,
            TurnChoice::FlipV => Orientation::FlipV,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ConflictChoice {
    #[default]
    Number,
    Skip,
    Overwrite,
}

impl ConflictChoice {
    fn conflict(self) -> Conflict {
        match self {
            ConflictChoice::Number => Conflict::Number,
            ConflictChoice::Skip => Conflict::Skip,
            ConflictChoice::Overwrite => Conflict::Overwrite,
        }
    }
}

/// Everything the window remembers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BatchSettings {
    pub mode: Mode,
    pub format: FormatChoice,
    pub quality: u8,
    pub resize: ResizeChoice,
    pub long_side: u32,
    pub fit_w: u32,
    pub fit_h: u32,
    pub percent: f32,
    pub only_shrink: bool,
    pub turn: TurnChoice,
    pub sharpen: bool,
    pub watermark: bool,
    pub keep_exif: bool,
    pub keep_date: bool,
    /// Output into a chosen folder (else a subfolder next to each original).
    pub use_folder: bool,
    pub subfolder: String,
    pub folder: Option<PathBuf>,
    pub conflict: ConflictChoice,
    pub pattern: String,
    pub start: u64,
    pub step: u64,
}

impl Default for BatchSettings {
    fn default() -> Self {
        Self {
            mode: Mode::Convert,
            format: FormatChoice::Keep,
            quality: 90,
            resize: ResizeChoice::None,
            long_side: 1920,
            fit_w: 1920,
            fit_h: 1080,
            percent: 50.0,
            only_shrink: true,
            turn: TurnChoice::None,
            sharpen: false,
            watermark: false,
            keep_exif: true,
            keep_date: false,
            use_folder: false,
            subfolder: "converted".to_owned(),
            folder: None,
            conflict: ConflictChoice::Number,
            pattern: String::new(),
            start: 1,
            step: 1,
        }
    }
}

impl BatchSettings {
    /// Values brought into their allowed ranges (settings.json may say anything).
    pub fn sanitized(mut self) -> Self {
        self.quality = self.quality.clamp(1, 100);
        self.long_side = self.long_side.clamp(1, 100_000);
        self.fit_w = self.fit_w.clamp(1, 100_000);
        self.fit_h = self.fit_h.clamp(1, 100_000);
        self.percent = if self.percent.is_finite() {
            self.percent.clamp(1.0, 1000.0)
        } else {
            50.0
        };
        self.subfolder = self
            .subfolder
            .chars()
            .filter(|c| !c.is_control() && !matches!(c, '/' | '\\' | ':'))
            .collect::<String>()
            .trim()
            .to_owned();
        self.step = self.step.min(1_000_000);
        self.start = self.start.min(1_000_000_000);
        self
    }

    pub fn resize_mode(&self) -> ResizeMode {
        match self.resize {
            ResizeChoice::None => ResizeMode::None,
            ResizeChoice::LongSide => ResizeMode::LongSide(self.long_side),
            ResizeChoice::Fit => ResizeMode::Fit {
                w: self.fit_w,
                h: self.fit_h,
            },
            ResizeChoice::Percent => ResizeMode::Percent(self.percent),
        }
    }

    pub fn out_dir(&self) -> OutDir {
        match (&self.folder, self.use_folder) {
            (Some(d), true) => OutDir::Folder(d.clone()),
            _ => OutDir::Beside(self.subfolder.clone()),
        }
    }

    pub fn pattern(&self) -> Pattern {
        Pattern::parse(&self.pattern, self.start, self.step)
    }

    /// The convert job. `fx`: the effect settings (sharpen, watermark); `watermark`: the
    /// watermark with its image already loaded.
    pub fn job(&self, fx: &EffectSettings, watermark: Option<Watermark>) -> ConvertJob {
        ConvertJob {
            format: self.format.out(),
            quality: self.quality,
            resize: self.resize_mode(),
            only_shrink: self.only_shrink,
            turn: self.turn.orientation(),
            sharpen: self
                .sharpen
                .then_some((fx.sharpen_amount, fx.sharpen_radius)),
            watermark: if self.watermark { watermark } else { None },
            keep_exif: self.keep_exif,
            keep_date: self.keep_date,
            out_dir: self.out_dir(),
            naming: if self.mode.renames() {
                self.pattern().naming()
            } else {
                Naming::Original
            },
            conflict: self.conflict.conflict(),
        }
    }

    /// How the new names are planned (for the preview and the clash check).
    pub fn ext(&self) -> Ext {
        if self.mode.converts() {
            Ext::Convert(self.format.out(), self.out_dir())
        } else {
            Ext::Keep
        }
    }

    /// The size an image of `size` has after the job's turn and resize (for `{w}` / `{h}`).
    pub fn output_size(&self, size: [usize; 2]) -> [usize; 2] {
        if !self.mode.converts() {
            return size;
        }
        let size = match self.turn.orientation() {
            Orientation::Rotate90 | Orientation::Rotate270 => [size[1], size[0]],
            _ => size,
        };
        super::convert::resized_size(size, self.resize_mode(), self.only_shrink).unwrap_or(size)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_settings_files_load_with_defaults() {
        let s: crate::settings::Settings = serde_json::from_str(r#"{"version":1}"#).unwrap();
        assert_eq!(s.batch, BatchSettings::default());
        let s: crate::settings::Settings =
            serde_json::from_str(r#"{"batch":{"mode":"both","pattern":"a_##","quality":0}}"#)
                .unwrap();
        assert_eq!(s.batch.mode, Mode::Both);
        assert_eq!(s.batch.pattern, "a_##");
        assert_eq!(s.batch.step, 1);
        assert_eq!(s.batch.sanitized().quality, 1);
    }

    #[test]
    fn settings_become_a_job() {
        let fx = EffectSettings::default();
        let s = BatchSettings {
            format: FormatChoice::Png,
            resize: ResizeChoice::Fit,
            fit_w: 100,
            fit_h: 50,
            turn: TurnChoice::Right,
            sharpen: true,
            subfolder: "x".into(),
            ..Default::default()
        };
        let job = s.job(&fx, None);
        assert_eq!(job.format, OutFormat::To(Format::Png));
        assert_eq!(job.resize, ResizeMode::Fit { w: 100, h: 50 });
        assert_eq!(job.turn, Orientation::Rotate90);
        assert_eq!(job.sharpen, Some((fx.sharpen_amount, fx.sharpen_radius)));
        assert_eq!(job.out_dir, OutDir::Beside("x".into()));
        assert!(matches!(job.naming, Naming::Original));
        // A chosen folder wins only when it is set.
        let mut s = s;
        s.use_folder = true;
        assert_eq!(s.out_dir(), OutDir::Beside("x".into()));
        s.folder = Some("/o".into());
        assert_eq!(s.out_dir(), OutDir::Folder("/o".into()));
        // {w} {h}: the turn and the resize apply to the stored size.
        assert_eq!(s.output_size([400, 200]), [25, 50]);
        s.mode = Mode::Rename;
        assert_eq!(s.output_size([400, 200]), [400, 200]);
    }
}
