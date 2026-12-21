//! The watermark: a text or an image put on the picture with an opacity. All sizes are
//! relative to the picture (so the preview of a shrunk copy equals the final result), the
//! position is one of nine anchors or a free ("custom") spot.

use std::path::PathBuf;
use std::sync::Arc;

use resvg::tiny_skia;
use serde::{Deserialize, Serialize};

use super::super::pixels::{Pixels, par_rows};
use super::super::text::{self, TextSpec};

/// Where the watermark goes.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Placement {
    /// A cell of the 3x3 grid, 0..8 (row by row: 0 = top left, 4 = centre, 8 = bottom right);
    /// the margin applies.
    Anchor(u8),
    /// The centre of the watermark, as a fraction of the picture's width and height (0..1).
    Custom { x: f32, y: f32 },
}

impl Placement {
    pub fn sanitized(self) -> Self {
        match self {
            Placement::Anchor(n) => Placement::Anchor(n.min(8)),
            Placement::Custom { x, y } => {
                let ok = |v: f32| {
                    if v.is_finite() {
                        v.clamp(0.0, 1.0)
                    } else {
                        0.5
                    }
                };
                Placement::Custom { x: ok(x), y: ok(y) }
            }
        }
    }
}

#[derive(Debug, Clone)]
pub enum WatermarkContent {
    Text {
        text: String,
        font: String,
        bold: bool,
        color: [u8; 3],
        /// Font size as a percentage of the picture's height.
        size_pct: f32,
    },
    Image {
        path: PathBuf,
        /// None while the file is not (or could not be) loaded.
        pixels: Option<Arc<Pixels>>,
        /// Width as a percentage of the picture's width.
        size_pct: f32,
    },
}

impl PartialEq for WatermarkContent {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (
                Self::Text {
                    text,
                    font,
                    bold,
                    color,
                    size_pct,
                },
                Self::Text {
                    text: t2,
                    font: f2,
                    bold: b2,
                    color: c2,
                    size_pct: s2,
                },
            ) => (text, font, bold, color, size_pct) == (t2, f2, b2, c2, s2),
            (
                Self::Image {
                    path,
                    pixels,
                    size_pct,
                },
                Self::Image {
                    path: p2,
                    pixels: x2,
                    size_pct: s2,
                },
            ) => {
                // The pixels are compared by identity (comparing a big bitmap every frame
                // would be slow).
                path == p2
                    && size_pct == s2
                    && match (pixels, x2) {
                        (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                        (None, None) => true,
                        _ => false,
                    }
            }
            _ => false,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Watermark {
    pub content: WatermarkContent,
    pub placement: Placement,
    /// Distance from the edge for anchors, percent of the picture's shorter side.
    pub margin_pct: f32,
    pub opacity_pct: u8,
    /// Turn around the centre, degrees, clockwise positive (-180..180).
    pub rotation_deg: f32,
}

/// Where a watermark is on the picture: its centre, its own (unrotated) size and the turn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placed {
    pub centre: [f32; 2],
    pub own: [f32; 2],
    pub degrees: f32,
}

pub fn rotate_vec(v: [f32; 2], degrees: f32) -> [f32; 2] {
    // Screen y points down: positive degrees turn clockwise.
    let (s, c) = degrees.to_radians().sin_cos();
    [c * v[0] - s * v[1], s * v[0] + c * v[1]]
}

impl Placed {
    /// The bounding box of the turned watermark (what anchors and margins work with).
    pub fn bbox_size(&self) -> [f32; 2] {
        let (s, c) = self.degrees.to_radians().sin_cos();
        let (s, c) = (s.abs(), c.abs());
        [
            self.own[0] * c + self.own[1] * s,
            self.own[0] * s + self.own[1] * c,
        ]
    }

    /// The four corners (top left, top right, bottom right, bottom left of the unturned one).
    pub fn corners(&self) -> [[f32; 2]; 4] {
        let (hw, hh) = (self.own[0] / 2.0, self.own[1] / 2.0);
        [[-hw, -hh], [hw, -hh], [hw, hh], [-hw, hh]].map(|v| {
            let r = rotate_vec(v, self.degrees);
            [self.centre[0] + r[0], self.centre[1] + r[1]]
        })
    }

    /// `p` is inside the (turned) rectangle.
    pub fn contains(&self, p: [f32; 2]) -> bool {
        let v = [p[0] - self.centre[0], p[1] - self.centre[1]];
        let l = rotate_vec(v, -self.degrees);
        l[0].abs() <= self.own[0] / 2.0 && l[1].abs() <= self.own[1] / 2.0
    }

    /// The rotate handle: `distance` above the middle of the top edge.
    pub fn handle(&self, distance: f32) -> [f32; 2] {
        let r = rotate_vec([0.0, -(self.own[1] / 2.0 + distance)], self.degrees);
        [self.centre[0] + r[0], self.centre[1] + r[1]]
    }
}

/// The angle that puts the handle in the direction of `p` as seen from `centre`.
pub fn angle_towards(centre: [f32; 2], p: [f32; 2]) -> f32 {
    wrap_degrees((p[0] - centre[0]).atan2(centre[1] - p[1]).to_degrees())
}

/// Degrees brought into -180..180 (not a number: 0).
pub fn wrap_degrees(d: f32) -> f32 {
    if d.is_finite() {
        (d + 180.0).rem_euclid(360.0) - 180.0
    } else {
        0.0
    }
}

/// Size of a laid out text at font size 1 (width, height), None for an empty text. The
/// layout grows linearly with the font size, so this is enough to know the size at any size.
pub fn text_unit(text: &str, font: &str, bold: bool) -> Option<[f32; 2]> {
    let layout = text::layout(&spec(text, font, bold, [0, 0, 0], 100.0))?;
    Some([
        layout.bounds.width() / 100.0,
        layout.bounds.height() / 100.0,
    ])
}

fn spec(text: &str, font: &str, bold: bool, color: [u8; 3], size: f32) -> TextSpec {
    TextSpec {
        text: text.to_owned(),
        family: font.to_owned(),
        size,
        bold,
        color,
        opacity: 1.0,
        background: None,
    }
}

impl Watermark {
    pub fn is_empty(&self) -> bool {
        match &self.content {
            WatermarkContent::Text { text, .. } => text.trim().is_empty(),
            WatermarkContent::Image { pixels, .. } => pixels.is_none(),
        }
    }

    /// Size of the unturned watermark on a picture of `img` pixels. `unit`: `text_unit` of
    /// the text (ignored for an image watermark).
    pub fn own_size(&self, img: [usize; 2], unit: Option<[f32; 2]>) -> Option<[f32; 2]> {
        match &self.content {
            WatermarkContent::Text { size_pct, .. } => {
                let font = size_pct / 100.0 * img[1] as f32;
                unit.map(|[w, h]| [(w * font).max(1.0), (h * font).max(1.0)])
            }
            WatermarkContent::Image {
                pixels, size_pct, ..
            } => {
                let p = pixels.as_ref()?;
                let w = (size_pct / 100.0 * img[0] as f32).max(1.0);
                Some([w, (w * p.height as f32 / p.width.max(1) as f32).max(1.0)])
            }
        }
    }

    /// Size of the turned watermark's bounding box.
    #[cfg(test)]
    pub fn size(&self, img: [usize; 2], unit: Option<[f32; 2]>) -> Option<[f32; 2]> {
        let own = self.own_size(img, unit)?;
        Some(
            Placed {
                centre: [0.0; 2],
                own,
                degrees: self.degrees(),
            }
            .bbox_size(),
        )
    }

    fn degrees(&self) -> f32 {
        wrap_degrees(self.rotation_deg)
    }

    /// Where it is, for the frame and the mouse.
    pub fn placed(&self, img: [usize; 2], unit: Option<[f32; 2]>) -> Option<Placed> {
        let own = self.own_size(img, unit)?;
        let degrees = self.degrees();
        let bbox = Placed {
            centre: [0.0; 2],
            own,
            degrees,
        }
        .bbox_size();
        let tl = self.top_left(img, bbox);
        Some(Placed {
            centre: [tl[0] + bbox[0] / 2.0, tl[1] + bbox[1] / 2.0],
            own,
            degrees,
        })
    }

    /// Top left corner of a watermark of `size` on a picture of `img` pixels.
    pub fn top_left(&self, img: [usize; 2], size: [f32; 2]) -> [f32; 2] {
        let (w, h) = (img[0] as f32, img[1] as f32);
        match self.placement.sanitized() {
            Placement::Anchor(n) => {
                let margin = self.margin_pct / 100.0 * w.min(h);
                let place = |cell: u8, total: f32, own: f32| match cell {
                    0 => margin,
                    1 => (total - own) / 2.0,
                    _ => total - own - margin,
                };
                [place(n % 3, w, size[0]), place(n / 3, h, size[1])]
            }
            Placement::Custom { x, y } => [x * w - size[0] / 2.0, y * h - size[1] / 2.0],
        }
    }

    /// The watermark as straight RGBA pixels at its size on `img`.
    fn render(&self, img: [usize; 2]) -> Option<Pixels> {
        match &self.content {
            WatermarkContent::Text {
                text,
                font,
                bold,
                color,
                size_pct,
            } => {
                let size = size_pct / 100.0 * img[1] as f32;
                let layout = text::layout(&spec(text, font, *bold, *color, size))?;
                let b = layout.bounds;
                let (w, h) = (b.width().ceil() as u32, b.height().ceil() as u32);
                let mut pixmap = tiny_skia::Pixmap::new(w.max(1), h.max(1))?;
                layout.draw(
                    &mut pixmap.as_mut(),
                    tiny_skia::Transform::from_translate(-b.left(), -b.top()),
                );
                let data = pixmap
                    .pixels()
                    .iter()
                    .map(|p| {
                        let c = p.demultiply();
                        [c.red(), c.green(), c.blue(), c.alpha()]
                    })
                    .collect();
                Some(Pixels::new(w.max(1) as usize, h.max(1) as usize, data))
            }
            WatermarkContent::Image { pixels, .. } => {
                let p = pixels.as_ref()?;
                let [w, h] = self.own_size(img, None)?;
                let (w, h) = ((w.round() as usize).max(1), (h.round() as usize).max(1));
                Some(if [w, h] == p.size() {
                    (**p).clone()
                } else {
                    super::super::ops::resize(p, w, h)
                })
            }
        }
    }

    /// Puts the watermark on `p` (source-over with its alpha times the opacity).
    pub fn apply(&self, p: &Pixels) -> Pixels {
        let opacity = self.opacity_pct.min(100) as f32 / 100.0;
        let mut out = p.clone();
        if opacity <= 0.0 {
            return out;
        }
        let Some(mut mark) = self.render(p.size()) else {
            return out;
        };
        if self.degrees() != 0.0 {
            mark = super::super::ops::rotate(&mark, self.degrees(), false);
        }
        let unit = [mark.width as f32, mark.height as f32];
        let [fx, fy] = self.top_left(p.size(), unit);
        let (x0, y0) = (fx.round() as isize, fy.round() as isize);
        let width = p.width;
        par_rows(&mut out.data, width, |first, rows| {
            for (i, row) in rows.chunks_mut(width).enumerate() {
                let my = (first + i) as isize - y0;
                if my < 0 || my >= mark.height as isize {
                    continue;
                }
                for mx in 0..mark.width {
                    let x = x0 + mx as isize;
                    if x < 0 || x >= width as isize {
                        continue;
                    }
                    let m = mark.data[my as usize * mark.width + mx];
                    let a_s = m[3] as f32 / 255.0 * opacity;
                    if a_s <= 0.0 {
                        continue;
                    }
                    let d = &mut row[x as usize];
                    let a_d = d[3] as f32 / 255.0;
                    let a_out = a_s + a_d * (1.0 - a_s);
                    for c in 0..3 {
                        let v = (m[c] as f32 * a_s + d[c] as f32 * a_d * (1.0 - a_s)) / a_out;
                        d[c] = v.round().clamp(0.0, 255.0) as u8;
                    }
                    d[3] = (a_out * 255.0).round().clamp(0.0, 255.0) as u8;
                }
            }
        });
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text_mark(text: &str, size_pct: f32, opacity: u8, placement: Placement) -> Watermark {
        Watermark {
            content: WatermarkContent::Text {
                text: text.into(),
                font: crate::fonts::default_family(),
                bold: true,
                color: [255, 0, 0],
                size_pct,
            },
            placement,
            margin_pct: 2.0,
            opacity_pct: opacity,
            rotation_deg: 0.0,
        }
    }

    fn solid(w: usize, h: usize, c: [u8; 4]) -> Pixels {
        Pixels::new(w, h, vec![c; w * h])
    }

    fn logo(placement: Placement, opacity: u8) -> Watermark {
        // 10x10: left half opaque red, right half fully transparent.
        let data = (0..100)
            .map(|i| {
                if i % 10 < 5 {
                    [255, 0, 0, 255]
                } else {
                    [0, 255, 0, 0]
                }
            })
            .collect();
        Watermark {
            content: WatermarkContent::Image {
                path: "logo.png".into(),
                pixels: Some(Arc::new(Pixels::new(10, 10, data))),
                size_pct: 10.0,
            },
            placement,
            margin_pct: 0.0,
            opacity_pct: opacity,
            rotation_deg: 0.0,
        }
    }

    #[test]
    fn anchors_use_the_margin_and_centre() {
        let m = text_mark("x", 10.0, 100, Placement::Anchor(0));
        let (img, size) = ([1000, 500], [100.0, 50.0]);
        let at = |n: u8| {
            Watermark {
                placement: Placement::Anchor(n),
                ..m.clone()
            }
            .top_left(img, size)
        };
        // Margin: 2% of the shorter side = 10 px.
        assert_eq!(at(0), [10.0, 10.0]);
        assert_eq!(at(2), [890.0, 10.0]);
        assert_eq!(at(6), [10.0, 440.0]);
        assert_eq!(at(8), [890.0, 440.0]);
        assert_eq!(at(4), [450.0, 225.0]);
        assert_eq!(at(1), [450.0, 10.0]);
    }

    #[test]
    fn custom_position_is_the_centre_and_is_clamped() {
        let m = text_mark("x", 10.0, 100, Placement::Custom { x: 0.5, y: 0.5 });
        let (img, size) = ([1000, 500], [100.0, 50.0]);
        assert_eq!(m.top_left(img, size), [450.0, 225.0]);
        let far = Watermark {
            placement: Placement::Custom { x: 2.0, y: -1.0 },
            ..m.clone()
        };
        assert_eq!(far.top_left(img, size), [950.0, -25.0]);
        assert_eq!(
            Placement::Custom {
                x: f32::NAN,
                y: 9.0
            }
            .sanitized(),
            Placement::Custom { x: 0.5, y: 1.0 }
        );
    }

    #[test]
    fn size_follows_the_picture() {
        let m = text_mark("Hello", 10.0, 100, Placement::Anchor(8));
        let unit = text_unit("Hello", &crate::fonts::default_family(), true);
        let small = m.size([400, 200], unit).unwrap();
        let big = m.size([800, 400], unit).unwrap();
        assert!((big[0] / small[0] - 2.0).abs() < 1e-3);
        assert!(text_unit("  ", "x", false).is_none());
        let l = logo(Placement::Anchor(0), 100);
        assert_eq!(l.size([200, 100], None), Some([20.0, 20.0]));
    }

    #[test]
    fn opacity_zero_changes_nothing_and_full_opacity_gives_the_colour() {
        let bg = solid(300, 200, [0, 0, 255, 255]);
        let none = text_mark("MMM", 50.0, 0, Placement::Anchor(4)).apply(&bg);
        assert_eq!(none, bg);
        let full = text_mark("MMM", 50.0, 100, Placement::Anchor(4)).apply(&bg);
        assert!(full.data.contains(&[255, 0, 0, 255]), "solid text pixels");
        assert!(full.data.iter().all(|c| c[3] == 255));
        // Half opacity mixes with the background.
        let half = text_mark("MMM", 50.0, 50, Placement::Anchor(4)).apply(&bg);
        assert!(
            half.data
                .iter()
                .any(|c| c[0] > 100 && c[0] < 150 && c[2] > 100)
        );
    }

    #[test]
    fn image_watermark_keeps_its_own_alpha() {
        let bg = solid(100, 100, [0, 0, 255, 255]);
        // 10% of 100 = 10 px, top left, no margin.
        let out = logo(Placement::Anchor(0), 100).apply(&bg);
        assert_eq!(out.data[0], [255, 0, 0, 255], "opaque part");
        assert_eq!(
            out.data[7],
            [0, 0, 255, 255],
            "transparent part leaves the background"
        );
        assert_eq!(out.data[10 * 100 + 5], [0, 0, 255, 255], "outside");
        // With opacity: the opaque part is half red.
        let half = logo(Placement::Anchor(0), 50).apply(&bg);
        assert_eq!(half.data[0], [128, 0, 128, 255]);
        // On a transparent background the result alpha follows source-over.
        let clear = solid(100, 100, [0, 0, 0, 0]);
        let on_clear = logo(Placement::Anchor(0), 50).apply(&clear);
        assert_eq!(on_clear.data[0], [255, 0, 0, 128]);
        assert_eq!(on_clear.data[7][3], 0);
    }

    #[test]
    fn watermark_partly_outside_is_clipped() {
        let bg = solid(100, 100, [0, 0, 255, 255]);
        // Centre in the bottom right corner: the logo's top left quarter is visible.
        let out = logo(Placement::Custom { x: 1.0, y: 1.0 }, 100).apply(&bg);
        assert_eq!(out.size(), bg.size());
        assert_eq!(out.data[99 * 100 + 99], [255, 0, 0, 255]);
        assert_eq!(out.data[94 * 100 + 94], [0, 0, 255, 255]);
    }

    #[test]
    fn rotation_zero_is_the_old_output_and_ninety_swaps_the_box() {
        let bg = solid(300, 200, [0, 0, 255, 255]);
        let plain = text_mark("MMM", 20.0, 100, Placement::Anchor(4));
        let zero = Watermark {
            rotation_deg: 0.0,
            ..plain.clone()
        };
        assert_eq!(zero.apply(&bg), plain.apply(&bg));
        let unit = text_unit("MMM", &crate::fonts::default_family(), true);
        let [w, h] = plain.size(bg.size(), unit).unwrap();
        let turned = Watermark {
            rotation_deg: 90.0,
            ..plain.clone()
        };
        let [tw, th] = turned.size(bg.size(), unit).unwrap();
        assert!(
            (tw - h).abs() < 1e-3 && (th - w).abs() < 1e-3,
            "{w}x{h} -> {tw}x{th}"
        );
        // And the drawing really changed.
        assert_ne!(turned.apply(&bg), plain.apply(&bg));
        assert_eq!(wrap_degrees(270.0), -90.0);
        assert_eq!(wrap_degrees(f32::NAN), 0.0);
    }

    #[test]
    fn rotated_bottom_right_anchor_keeps_the_box_inside_the_margin() {
        let m = Watermark {
            rotation_deg: 45.0,
            ..text_mark("Hello", 10.0, 100, Placement::Anchor(8))
        };
        let img = [1000, 500];
        let unit = text_unit("Hello", &crate::fonts::default_family(), true);
        let placed = m.placed(img, unit).unwrap();
        let [bw, bh] = placed.bbox_size();
        let right = placed.centre[0] + bw / 2.0;
        let bottom = placed.centre[1] + bh / 2.0;
        // Margin: 2% of the shorter side = 10 px.
        assert!((right - 990.0).abs() < 1e-2 && (bottom - 490.0).abs() < 1e-2);
        for c in placed.corners() {
            assert!(c[0] <= 990.01 && c[1] <= 490.01 && c[0] >= 0.0 && c[1] >= 0.0);
        }
        // The rendered pixels stay inside too.
        let out = m.apply(&solid(1000, 500, [0, 0, 0, 255]));
        assert!(
            out.data
                .iter()
                .enumerate()
                .all(|(i, c)| *c == [0, 0, 0, 255] || (i % 1000 <= 990 && i / 1000 <= 490))
        );
    }

    #[test]
    fn custom_rotation_keeps_the_centre() {
        let m = Watermark {
            rotation_deg: 30.0,
            ..text_mark("Hello", 10.0, 100, Placement::Custom { x: 0.5, y: 0.5 })
        };
        let unit = text_unit("Hello", &crate::fonts::default_family(), true);
        let placed = m.placed([1000, 500], unit).unwrap();
        assert!((placed.centre[0] - 500.0).abs() < 1e-3 && (placed.centre[1] - 250.0).abs() < 1e-3);
    }

    #[test]
    fn hit_test_follows_the_rotated_rectangle() {
        let r = Placed {
            centre: [100.0, 100.0],
            own: [80.0, 20.0],
            degrees: 0.0,
        };
        assert!(r.contains([130.0, 105.0]) && !r.contains([130.0, 125.0]));
        // Turned by 90 degrees the long side is vertical.
        let t = Placed { degrees: 90.0, ..r };
        assert!(t.contains([105.0, 130.0]) && !t.contains([130.0, 105.0]));
        // The corners of the 90 degree one: top left of the unturned one goes to top right.
        let c = t.corners();
        assert!((c[0][0] - 110.0).abs() < 1e-3 && (c[0][1] - 60.0).abs() < 1e-3);
        // Handle above the unturned one, right of the 90 degree one.
        assert_eq!(r.handle(10.0), [100.0, 80.0]);
        let h = t.handle(10.0);
        assert!(
            (h[0] - 120.0).abs() < 1e-3 && (h[1] - 100.0).abs() < 1e-3,
            "{h:?}"
        );
        // The angle to the handle gives the rotation back.
        assert!((angle_towards(t.centre, h) - 90.0).abs() < 1e-3);
        assert!((angle_towards(r.centre, r.handle(10.0))).abs() < 1e-3);
    }

    #[test]
    fn empty_watermarks_are_empty() {
        assert!(text_mark("  ", 5.0, 100, Placement::Anchor(8)).is_empty());
        assert!(!text_mark("a", 5.0, 100, Placement::Anchor(8)).is_empty());
        let mut l = logo(Placement::Anchor(0), 100);
        assert!(!l.is_empty());
        if let WatermarkContent::Image { pixels, .. } = &mut l.content {
            *pixels = None;
        }
        assert!(l.is_empty());
    }
}
