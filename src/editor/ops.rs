//! Editing operations. Each one makes a new image from the previous one.

use std::sync::Arc;

use super::effects::Effect;
use super::paint::PaintOp;
use super::pixels::{Pixels, PxRect, par_rows};
use crate::decode::Orientation;

/// One step of the edit history.
#[derive(Debug, Clone, PartialEq)]
pub enum Op {
    /// 90° rotation or flip.
    Turn(Orientation),
    Crop(PxRect),
    /// Rotation by any angle (degrees, clockwise). `auto_crop`: cut the largest rectangle of
    /// the same proportions that has no empty corners; otherwise the canvas grows and the
    /// corners are transparent.
    Rotate {
        degrees: f32,
        auto_crop: bool,
    },
    Resize {
        width: usize,
        height: usize,
    },
    /// Drawing and retouching (M6): the size of the image does not change.
    Paint(Arc<PaintOp>),
    /// A whole-image effect (M7): the size does not change.
    Effect(Arc<Effect>),
}

impl Op {
    /// Applies the step. The eraser has nothing to bring back here (see `apply_with`).
    pub fn apply(&self, p: &Pixels) -> Pixels {
        self.apply_with(p, &|| None)
    }

    /// `before_painting`: the image with every earlier step except the painting ones
    /// (what the eraser brings back); computed only when needed.
    pub fn apply_with(
        &self,
        p: &Pixels,
        before_painting: &dyn Fn() -> Option<Arc<Pixels>>,
    ) -> Pixels {
        match self {
            Op::Turn(o) => p.turn(*o),
            Op::Crop(r) => p.crop(*r),
            Op::Rotate { degrees, auto_crop } => rotate(p, *degrees, *auto_crop),
            Op::Resize { width, height } => resize(p, *width, *height),
            Op::Paint(op) => op.apply(p, before_painting),
            Op::Effect(e) => e.apply(p),
        }
    }

    /// A drawing or retouching step (keeps the size; the eraser skips these).
    pub fn is_paint(&self) -> bool {
        matches!(self, Op::Paint(_))
    }

    /// Translation key of the name (for the history and messages).
    pub fn name_key(&self) -> &'static str {
        match self {
            Op::Turn(Orientation::FlipH | Orientation::FlipV) => "edit.op_flip",
            Op::Turn(_) => "edit.op_turn",
            Op::Crop(_) => "edit.op_crop",
            Op::Rotate { .. } => "edit.op_rotate",
            Op::Resize { .. } => "edit.op_resize",
            Op::Paint(op) => op.name_key(),
            Op::Effect(e) => e.name_key(),
        }
    }
}

/// The size after rotating a `w` x `h` image by `degrees`: the bounding box, or with
/// `auto_crop` the largest centred rectangle of the same proportions inside the turned image.
pub fn rotated_size(w: usize, h: usize, degrees: f32, auto_crop: bool) -> [usize; 2] {
    let (s, c) = (degrees as f64).to_radians().sin_cos();
    let (s, c) = (s.abs(), c.abs());
    let (wf, hf) = (w as f64, h as f64);
    if auto_crop {
        let k = (wf / (wf * c + hf * s)).min(hf / (wf * s + hf * c));
        [
            ((wf * k).floor() as usize).max(1),
            ((hf * k).floor() as usize).max(1),
        ]
    } else {
        [
            ((wf * c + hf * s).round() as usize).max(1),
            ((wf * s + hf * c).round() as usize).max(1),
        ]
    }
}

/// Rotation by any angle with bilinear sampling. Empty corners are transparent.
pub fn rotate(p: &Pixels, degrees: f32, auto_crop: bool) -> Pixels {
    let [ow, oh] = rotated_size(p.width, p.height, degrees, auto_crop);
    let (sin, cos) = (degrees as f64).to_radians().sin_cos();
    let (cx, cy) = (p.width as f64 / 2.0, p.height as f64 / 2.0);
    let (ocx, ocy) = (ow as f64 / 2.0, oh as f64 / 2.0);
    let mut out = vec![[0u8; 4]; ow * oh];
    par_rows(&mut out, ow, |first, rows| {
        for (i, row) in rows.chunks_mut(ow).enumerate() {
            let dy = (first + i) as f64 + 0.5 - ocy;
            for (x, px) in row.iter_mut().enumerate() {
                let dx = x as f64 + 0.5 - ocx;
                // Inverse rotation (screen y points down, positive = clockwise).
                let sx = cos * dx + sin * dy + cx - 0.5;
                let sy = -sin * dx + cos * dy + cy - 0.5;
                *px = sample(p, sx, sy, auto_crop);
            }
        }
    });
    Pixels::new(ow, oh, out)
}

/// Bilinear sample at (x, y) (pixel centres at integers). Outside the image: transparent,
/// or with `clamp` the nearest edge pixel.
fn sample(p: &Pixels, x: f64, y: f64, clamp: bool) -> [u8; 4] {
    let (w, h) = (p.width as isize, p.height as isize);
    let (x, y) = if clamp {
        (x.clamp(0.0, (w - 1) as f64), y.clamp(0.0, (h - 1) as f64))
    } else {
        (x, y)
    };
    let (x0, y0) = (x.floor() as isize, y.floor() as isize);
    let (fx, fy) = (x - x0 as f64, y - y0 as f64);
    let mut acc = [0f64; 4];
    for (dx, dy, wgt) in [
        (0, 0, (1.0 - fx) * (1.0 - fy)),
        (1, 0, fx * (1.0 - fy)),
        (0, 1, (1.0 - fx) * fy),
        (1, 1, fx * fy),
    ] {
        let (xx, yy) = (x0 + dx, y0 + dy);
        if wgt == 0.0 || xx < 0 || yy < 0 || xx >= w || yy >= h {
            continue;
        }
        let [r, g, b, a] = p.data[yy as usize * p.width + xx as usize];
        let aw = wgt * a as f64;
        acc[0] += r as f64 * aw;
        acc[1] += g as f64 * aw;
        acc[2] += b as f64 * aw;
        acc[3] += aw;
    }
    if acc[3] <= 0.0 {
        return [0, 0, 0, 0];
    }
    let c = |v: f64| (v / acc[3]).round().clamp(0.0, 255.0) as u8;
    [
        c(acc[0]),
        c(acc[1]),
        c(acc[2]),
        acc[3].round().clamp(0.0, 255.0) as u8,
    ]
}

/// High quality resize (Lanczos3). Colours are weighted by alpha, so transparent edges
/// get no dark fringe.
pub fn resize(p: &Pixels, width: usize, height: usize) -> Pixels {
    let width = width.max(1);
    let height = height.max(1);
    if [width, height] == p.size() {
        return p.clone();
    }
    let alpha = p.has_alpha();
    let mut flat: Vec<u8> = p.data.as_flattened().to_vec();
    if alpha {
        premultiply(&mut flat);
    }
    let src = image::RgbaImage::from_raw(p.width as u32, p.height as u32, flat)
        .expect("buffer size matches");
    let mut out = super::resample::resize(&src, width, height);
    if alpha {
        unpremultiply(&mut out);
    }
    let data = out.as_chunks::<4>().0.to_vec();
    Pixels::new(width, height, data)
}

fn premultiply(rgba: &mut [u8]) {
    for px in rgba.as_chunks_mut::<4>().0 {
        let a = px[3] as u16;
        for c in &mut px[..3] {
            *c = ((*c as u16 * a + 127) / 255) as u8;
        }
    }
}

fn unpremultiply(rgba: &mut [u8]) {
    for px in rgba.as_chunks_mut::<4>().0 {
        let a = px[3] as u16;
        if a == 0 {
            continue;
        }
        for c in &mut px[..3] {
            *c = ((*c as u16 * 255 + a / 2) / a).min(255) as u8;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::pixels::tests::numbered;

    #[test]
    fn rotated_sizes() {
        assert_eq!(rotated_size(100, 50, 0.0, false), [100, 50]);
        assert_eq!(rotated_size(100, 50, 90.0, false), [50, 100]);
        assert_eq!(rotated_size(100, 100, 45.0, false), [141, 141]);
        // Auto crop keeps the proportions and shrinks.
        let [w, h] = rotated_size(400, 300, 10.0, true);
        assert!(w < 400 && h < 300);
        assert!(((w as f32 / h as f32) - 4.0 / 3.0).abs() < 0.01);
    }

    #[test]
    fn rotate_zero_keeps_pixels() {
        let p = numbered(5, 4);
        assert_eq!(
            Op::Rotate {
                degrees: 0.0,
                auto_crop: false
            }
            .apply(&p),
            p
        );
    }

    #[test]
    fn rotate_has_transparent_corners_unless_cropped() {
        let p = Pixels::new(40, 40, vec![[200, 100, 50, 255]; 1600]);
        let r = Op::Rotate {
            degrees: 30.0,
            auto_crop: false,
        }
        .apply(&p);
        assert_eq!(r.data[0][3], 0);
        let c = Op::Rotate {
            degrees: 30.0,
            auto_crop: true,
        }
        .apply(&p);
        assert!(c.data.iter().all(|px| *px == [200, 100, 50, 255]));
    }

    #[test]
    fn resize_keeps_flat_colour_and_transparent_edge_colour() {
        let p = Pixels::new(10, 10, vec![[10, 200, 30, 255]; 100]);
        let r = Op::Resize {
            width: 4,
            height: 3,
        }
        .apply(&p);
        assert_eq!(r.size(), [4, 3]);
        assert!(r.data.iter().all(|px| *px == [10, 200, 30, 255]));
        // Half transparent red next to fully transparent black: stays red, no dark fringe.
        let mut data = vec![[0, 0, 0, 0]; 100];
        for px in data.iter_mut().take(50) {
            *px = [255, 0, 0, 128];
        }
        let r = Op::Resize {
            width: 5,
            height: 5,
        }
        .apply(&Pixels::new(10, 10, data));
        for px in r.data.iter().filter(|p| p[3] > 20) {
            assert!(px[0] > 240, "{px:?}");
        }
    }
}

#[cfg(test)]
mod timing {
    use super::*;

    /// `cargo test --release -- --ignored --nocapture op_timing`
    #[test]
    #[ignore]
    fn op_timing() {
        let (w, h) = (6000, 4000);
        let data = (0..w * h)
            .map(|i| [(i % 251) as u8, (i % 241) as u8, (i % 239) as u8, 255])
            .collect();
        let p = Pixels::new(w, h, data);
        for op in [
            Op::Turn(Orientation::Rotate90),
            Op::Crop(PxRect {
                x: 100,
                y: 100,
                w: 4000,
                h: 3000,
            }),
            Op::Rotate {
                degrees: 3.5,
                auto_crop: true,
            },
            Op::Resize {
                width: 3000,
                height: 2000,
            },
            Op::Resize {
                width: 1920,
                height: 1280,
            },
            Op::Effect(Arc::new(Effect::Grayscale)),
            Op::Effect(Arc::new(Effect::Sepia)),
            Op::Effect(Arc::new(Effect::Negative)),
            Op::Effect(Arc::new(Effect::AutoLevels)),
            Op::Effect(Arc::new(Effect::Adjust {
                brightness: 20,
                contrast: 20,
                gamma: 1.2,
                saturation: 30,
            })),
            Op::Effect(Arc::new(Effect::Sharpen {
                amount: 150,
                radius: 1.5,
            })),
            Op::Effect(Arc::new(Effect::Blur { radius: 6.0 })),
            Op::Effect(Arc::new(Effect::ColorDepth {
                colors: 16,
                dither: false,
            })),
            Op::Effect(Arc::new(Effect::ColorDepth {
                colors: 16,
                dither: true,
            })),
            Op::Effect(Arc::new(Effect::ColorDepth {
                colors: 256,
                dither: false,
            })),
            Op::Effect(Arc::new(Effect::ColorDepth {
                colors: 256,
                dither: true,
            })),
            Op::Effect(Arc::new(Effect::Watermark(
                crate::editor::effects::watermark::Watermark {
                    content: crate::editor::effects::watermark::WatermarkContent::Text {
                        text: "© Rust-View 2026".into(),
                        font: crate::fonts::default_family(),
                        bold: true,
                        color: [255, 255, 255],
                        size_pct: 5.0,
                    },
                    placement: crate::editor::effects::watermark::Placement::Anchor(8),
                    margin_pct: 2.0,
                    opacity_pct: 70,
                    rotation_deg: 0.0,
                },
            ))),
            Op::Effect(Arc::new(Effect::Watermark(
                crate::editor::effects::watermark::Watermark {
                    content: crate::editor::effects::watermark::WatermarkContent::Text {
                        text: "© Rust-View 2026".into(),
                        font: crate::fonts::default_family(),
                        bold: true,
                        color: [255, 255, 255],
                        size_pct: 5.0,
                    },
                    placement: crate::editor::effects::watermark::Placement::Custom {
                        x: 0.5,
                        y: 0.5,
                    },
                    margin_pct: 2.0,
                    opacity_pct: 70,
                    rotation_deg: 30.0,
                },
            ))),
            Op::Effect(Arc::new(Effect::ColorDepth {
                colors: 2,
                dither: true,
            })),
        ] {
            let t = std::time::Instant::now();
            let out = op.apply(&p);
            eprintln!(
                "{op:?}: {:.0} ms -> {:?}",
                t.elapsed().as_secs_f64() * 1000.0,
                out.size()
            );
        }
        let t = std::time::Instant::now();
        let _ = crate::editor::pixels::Pixels::to_color_image(&p);
        eprintln!(
            "to_color_image: {:.0} ms",
            t.elapsed().as_secs_f64() * 1000.0
        );
    }
}
