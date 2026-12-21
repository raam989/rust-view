//! Image effects (M7): every effect is one editor step (`Op::Effect`). They work on the
//! whole image, keep its size and leave the alpha channel alone.

mod color;
mod filter;
mod quantize;
pub mod watermark;

use super::pixels::Pixels;

/// The effects that apply at once, with one click (no settings, no preview).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstantEffect {
    Grayscale,
    Sepia,
    Negative,
    AutoLevels,
}

impl InstantEffect {
    pub const ALL: [InstantEffect; 4] = [
        InstantEffect::Grayscale,
        InstantEffect::Sepia,
        InstantEffect::Negative,
        InstantEffect::AutoLevels,
    ];

    pub fn effect(self) -> Effect {
        match self {
            InstantEffect::Grayscale => Effect::Grayscale,
            InstantEffect::Sepia => Effect::Sepia,
            InstantEffect::Negative => Effect::Negative,
            InstantEffect::AutoLevels => Effect::AutoLevels,
        }
    }

    /// Translation key of the menu label.
    pub fn label_key(self) -> &'static str {
        match self {
            InstantEffect::Grayscale => "edit.fx_grayscale",
            InstantEffect::Sepia => "edit.fx_sepia",
            InstantEffect::Negative => "edit.fx_negative",
            InstantEffect::AutoLevels => "edit.fx_autolevels",
        }
    }
}

/// The effects with their own tool (settings panel and live preview).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EffectKind {
    Adjust,
    Sharpen,
    Blur,
    ColorDepth,
    Watermark,
}

impl EffectKind {
    /// Translation key of the menu label (and the tool's name).
    pub fn label_key(self) -> &'static str {
        match self {
            EffectKind::Adjust => "edit.fx_adjust",
            EffectKind::Sharpen => "edit.fx_sharpen",
            EffectKind::Blur => "edit.fx_blur",
            EffectKind::ColorDepth => "edit.fx_depth",
            EffectKind::Watermark => "edit.fx_watermark",
        }
    }
}

/// One image effect with its settings.
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    /// Brightness, contrast, saturation: -100..100 (0 = unchanged); gamma 0.1..5 (1 = unchanged).
    Adjust {
        brightness: i32,
        contrast: i32,
        gamma: f32,
        saturation: i32,
    },
    /// Unsharp mask: `amount` in percent (0..500), `radius` in pixels (0.5..10).
    Sharpen {
        amount: u32,
        radius: f32,
    },
    /// Gaussian-like blur, `radius` in pixels (0.5..50).
    Blur {
        radius: f32,
    },
    /// At most `colors` colours (2 = black and white), optionally dithered.
    ColorDepth {
        colors: u16,
        dither: bool,
    },
    /// A text or an image on the picture.
    Watermark(watermark::Watermark),
    Grayscale,
    Sepia,
    Negative,
    AutoLevels,
}

impl Effect {
    pub fn apply(&self, p: &Pixels) -> Pixels {
        match self {
            Effect::Adjust {
                brightness,
                contrast,
                gamma,
                saturation,
            } => color::adjust(p, *brightness, *contrast, *gamma, *saturation),
            Effect::Sharpen { amount, radius } => filter::sharpen(p, *amount, *radius),
            Effect::Blur { radius } => filter::blur(p, *radius),
            Effect::Watermark(w) => w.apply(p),
            Effect::ColorDepth { colors, dither } => quantize::color_depth(p, *colors, *dither),
            Effect::Grayscale => color::grayscale(p),
            Effect::Sepia => color::sepia(p),
            Effect::Negative => color::negative(p),
            Effect::AutoLevels => color::auto_levels(p),
        }
    }

    /// Translation key of the name (for the history).
    pub fn name_key(&self) -> &'static str {
        match self {
            Effect::Adjust { .. } => "edit.op_adjust",
            Effect::Sharpen { .. } => "edit.op_sharpen",
            Effect::Blur { .. } => "edit.op_blur",
            Effect::ColorDepth { .. } => "edit.op_colordepth",
            Effect::Watermark(_) => "edit.op_watermark",
            Effect::Grayscale => "edit.op_grayscale",
            Effect::Sepia => "edit.op_sepia",
            Effect::Negative => "edit.op_negative",
            Effect::AutoLevels => "edit.op_autolevels",
        }
    }

    /// The same effect for an image `k` times the size (for the preview of a shrunk copy):
    /// settings given in pixels are multiplied (but a tiny radius still does something).
    pub fn scaled(&self, k: f32) -> Self {
        match self {
            Effect::Sharpen { amount, radius } => Effect::Sharpen {
                amount: *amount,
                radius: (radius * k).max(MIN_RADIUS),
            },
            Effect::Blur { radius } => Effect::Blur {
                radius: (radius * k).max(MIN_RADIUS),
            },
            other => other.clone(),
        }
    }

    /// Changes nothing (the Apply button stays off).
    pub fn is_neutral(&self) -> bool {
        match self {
            Effect::Adjust {
                brightness,
                contrast,
                gamma,
                saturation,
            } => (*brightness, *contrast, *saturation) == (0, 0, 0) && (*gamma - 1.0).abs() < 1e-3,
            Effect::Sharpen { amount, .. } => *amount == 0,
            Effect::Watermark(w) => w.is_empty() || w.opacity_pct == 0,
            _ => false,
        }
    }
}

/// Smallest blur radius (pixels) that is still visible.
const MIN_RADIUS: f32 = 0.5;
