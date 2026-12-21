//! Where the picture goes on the page. Pure numbers (points, 1 pt = 1/72 inch), no printing.

use serde::{Deserialize, Serialize};

/// Printing at "actual size" needs a resolution; photos without one count as this.
pub const DEFAULT_DPI: f32 = 300.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ScaleMode {
    /// As large as fits on the page (smaller pictures are enlarged).
    #[default]
    Fit,
    /// The size the picture's resolution says (DPI), or `DEFAULT_DPI`.
    Actual,
    /// A percentage of the actual size.
    Percent,
}

/// What the user chose in the print window.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PrintOptions {
    pub mode: ScaleMode,
    /// For `ScaleMode::Percent`.
    pub percent: f32,
    /// Centre the picture on the page (else top left).
    pub center: bool,
}

impl Default for PrintOptions {
    fn default() -> Self {
        Self {
            mode: ScaleMode::Fit,
            percent: 100.0,
            center: true,
        }
    }
}

impl PrintOptions {
    pub fn sanitized(mut self) -> Self {
        self.percent = if self.percent.is_finite() {
            self.percent.clamp(1.0, 1000.0)
        } else {
            100.0
        };
        self
    }
}

/// The picture's rectangle on the page, origin at the top left of the printable area.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    /// The wanted size was larger than the page: the picture was scaled down to fit
    /// (never cropped).
    pub shrunk: bool,
}

/// `area`: the printable area (width, height) in points. `image`: pixels. `dpi`: the
/// picture's resolution, if it has one.
pub fn place(
    area: (f32, f32),
    image: (u32, u32),
    dpi: Option<f32>,
    opts: PrintOptions,
) -> Option<Placement> {
    let (aw, ah) = area;
    if aw <= 0.0 || ah <= 0.0 || image.0 == 0 || image.1 == 0 {
        return None;
    }
    let dpi = dpi
        .filter(|d| d.is_finite() && *d > 0.0)
        .unwrap_or(DEFAULT_DPI);
    let actual = (image.0 as f32 * 72.0 / dpi, image.1 as f32 * 72.0 / dpi);
    let fit = (aw / actual.0).min(ah / actual.1);
    let opts = opts.sanitized();
    let (scale, shrunk) = match opts.mode {
        ScaleMode::Fit => (fit, false),
        ScaleMode::Actual => (1.0f32.min(fit), fit < 1.0),
        ScaleMode::Percent => {
            let want = opts.percent / 100.0;
            (want.min(fit), want > fit)
        }
    };
    let (w, h) = (actual.0 * scale, actual.1 * scale);
    let (x, y) = if opts.center {
        ((aw - w) / 2.0, (ah - h) / 2.0)
    } else {
        (0.0, 0.0)
    };
    Some(Placement { x, y, w, h, shrunk })
}

#[cfg(test)]
mod tests {
    use super::*;

    const A4_PORTRAIT: (f32, f32) = (540.0, 780.0);

    fn opts(mode: ScaleMode) -> PrintOptions {
        PrintOptions {
            mode,
            ..Default::default()
        }
    }

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.01
    }

    #[test]
    fn fit_landscape_picture_on_portrait_page() {
        let p = place(A4_PORTRAIT, (3000, 2000), Some(300.0), opts(ScaleMode::Fit)).unwrap();
        assert!(near(p.w, 540.0) && near(p.h, 360.0));
        assert!(near(p.x, 0.0) && near(p.y, 210.0)); // centred vertically
        assert!(!p.shrunk);
    }

    #[test]
    fn fit_portrait_picture_on_landscape_page() {
        let p = place((780.0, 540.0), (2000, 3000), None, opts(ScaleMode::Fit)).unwrap();
        assert!(near(p.h, 540.0) && near(p.w, 360.0));
        assert!(near(p.x, 210.0) && near(p.y, 0.0));
    }

    #[test]
    fn fit_enlarges_a_small_picture() {
        // 100 x 100 px at 300 dpi is 24 pt: fit blows it up to the page width.
        let p = place(A4_PORTRAIT, (100, 100), Some(300.0), opts(ScaleMode::Fit)).unwrap();
        assert!(near(p.w, 540.0) && near(p.h, 540.0));
    }

    #[test]
    fn actual_size_uses_dpi_and_does_not_enlarge() {
        // 600 x 300 px at 150 dpi = 4 x 2 inch = 288 x 144 pt.
        let p = place(
            A4_PORTRAIT,
            (600, 300),
            Some(150.0),
            opts(ScaleMode::Actual),
        )
        .unwrap();
        assert!(near(p.w, 288.0) && near(p.h, 144.0) && !p.shrunk);
        assert!(near(p.x, 126.0) && near(p.y, 318.0));
    }

    #[test]
    fn actual_size_without_dpi_counts_300() {
        let p = place(A4_PORTRAIT, (1500, 1500), None, opts(ScaleMode::Actual)).unwrap();
        assert!(near(p.w, 360.0) && near(p.h, 360.0));
    }

    #[test]
    fn actual_size_larger_than_the_page_is_scaled_down_and_flagged() {
        // 6000 px at 72 dpi = 6000 pt wide: far too large.
        let p = place(
            A4_PORTRAIT,
            (6000, 3000),
            Some(72.0),
            opts(ScaleMode::Actual),
        )
        .unwrap();
        assert!(p.shrunk);
        assert!(near(p.w, 540.0) && near(p.h, 270.0));
    }

    #[test]
    fn percent_scales_actual_size_and_flags_overflow() {
        let half = PrintOptions {
            mode: ScaleMode::Percent,
            percent: 50.0,
            center: false,
        };
        let p = place(A4_PORTRAIT, (600, 300), Some(150.0), half).unwrap();
        assert!(near(p.w, 144.0) && near(p.h, 72.0) && !p.shrunk);
        assert!(near(p.x, 0.0) && near(p.y, 0.0)); // top left
        let big = PrintOptions {
            percent: 1000.0,
            ..half
        };
        let p = place(A4_PORTRAIT, (600, 300), Some(150.0), big).unwrap();
        assert!(p.shrunk && near(p.w, 540.0));
    }

    #[test]
    fn nonsense_input_gives_none_or_is_clamped() {
        assert!(place((0.0, 100.0), (10, 10), None, PrintOptions::default()).is_none());
        assert!(place(A4_PORTRAIT, (0, 10), None, PrintOptions::default()).is_none());
        let p = place(A4_PORTRAIT, (10, 10), Some(-5.0), opts(ScaleMode::Actual)).unwrap();
        assert!(near(p.w, 10.0 * 72.0 / 300.0));
        let nan = PrintOptions {
            mode: ScaleMode::Percent,
            percent: f32::NAN,
            center: true,
        };
        assert!(place(A4_PORTRAIT, (300, 300), Some(300.0), nan).is_some());
    }
}
