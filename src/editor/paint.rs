//! Drawing and retouching steps (M6): brush, shapes, text, pixelate, blur, clone stamp,
//! spot healing, eraser. Coordinates are image pixels (0, 0 = top left corner of the
//! image; pixel x covers x..x+1).
//!
//! Only the rectangle a step touches is computed; the rest of the image is copied as it is.

use std::sync::Arc;

use resvg::tiny_skia::{
    self, FillRule, LineCap, LineJoin, Mask, Paint, Path, PathBuilder, Pixmap, Rect, Stroke,
    Transform,
};

use super::pixels::{Pixels, PxRect};
use super::retouch::{self, RegionShape};
use super::text::{self, TextSpec};

pub type Point = [f32; 2];

/// Colour and line of the brush and the shapes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Style {
    pub color: [u8; 3],
    /// 0..1
    pub opacity: f32,
    /// Line width in image pixels.
    pub width: f32,
    /// Shapes: filled instead of outlined.
    pub fill: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShapeKind {
    Line,
    Arrow,
    Rect,
    Ellipse,
}

#[derive(Debug, Clone, PartialEq)]
pub enum PaintOp {
    Brush {
        points: Vec<Point>,
        style: Style,
    },
    Shape {
        kind: ShapeKind,
        from: Point,
        to: Point,
        style: Style,
    },
    /// `at`: top left corner of the text box; `angle`: degrees clockwise around the
    /// middle of the text box.
    Text {
        at: Point,
        spec: TextSpec,
        angle: f32,
    },
    /// `block`: side of the squares in pixels.
    Pixelate {
        rect: PxRect,
        block: usize,
        shape: RegionShape,
    },
    Blur {
        rect: PxRect,
        radius: usize,
        shape: RegionShape,
    },
    /// Paints with the pixels `offset` away (source = point + offset).
    Clone {
        points: Vec<Point>,
        offset: Point,
        width: f32,
    },
    /// Fills the painted spot from the pixels around it.
    Heal {
        points: Vec<Point>,
        width: f32,
    },
    /// Brings back the image as it was before painting.
    Erase {
        points: Vec<Point>,
        width: f32,
    },
}

impl PaintOp {
    pub fn name_key(&self) -> &'static str {
        match self {
            PaintOp::Brush { .. } => "edit.op_brush",
            PaintOp::Shape { .. } => "edit.op_shape",
            PaintOp::Text { .. } => "edit.op_text",
            PaintOp::Pixelate { .. } => "edit.op_pixelate",
            PaintOp::Blur { .. } => "edit.op_blur",
            PaintOp::Clone { .. } => "edit.op_clone",
            PaintOp::Heal { .. } => "edit.op_heal",
            PaintOp::Erase { .. } => "edit.op_erase",
        }
    }

    /// The colour used (for the "recent colours" list).
    pub fn color(&self) -> Option<[u8; 3]> {
        match self {
            PaintOp::Brush { style, .. } | PaintOp::Shape { style, .. } => Some(style.color),
            PaintOp::Text { spec, .. } => Some(spec.color),
            _ => None,
        }
    }

    /// The area the step can change, in image pixels (not clipped to the image).
    pub fn bounds(&self) -> Option<Rect> {
        match self {
            PaintOp::Brush { points, style } => points_bounds(points, style.width / 2.0 + 1.0),
            PaintOp::Shape {
                kind,
                from,
                to,
                style,
            } => {
                let extra = match kind {
                    ShapeKind::Arrow => head_length(style.width),
                    _ => 0.0,
                };
                points_bounds(&[*from, *to], style.width / 2.0 + extra + 2.0)
            }
            PaintOp::Text { at, spec, angle } => {
                let b = text::layout(spec)?.bounds;
                let rect = Rect::from_xywh(b.x() + at[0], b.y() + at[1], b.width(), b.height())?;
                if *angle == 0.0 {
                    return Some(rect);
                }
                let corners = rotated_corners(rect, *angle);
                points_bounds(&corners, 2.0)
            }
            PaintOp::Pixelate { rect, .. } | PaintOp::Blur { rect, .. } => {
                Rect::from_xywh(rect.x as f32, rect.y as f32, rect.w as f32, rect.h as f32)
            }
            PaintOp::Clone { points, width, .. }
            | PaintOp::Heal { points, width }
            | PaintOp::Erase { points, width } => points_bounds(points, width / 2.0 + 2.0),
        }
    }

    /// Applies the step to `p`. `before_painting`: the image without painting steps (eraser).
    pub fn apply(&self, p: &Pixels, before_painting: &dyn Fn() -> Option<Arc<Pixels>>) -> Pixels {
        let mut out = p.clone();
        let Some(area) = self.bounds().and_then(|b| clip(b, p.size())) else {
            return out;
        };
        match self {
            PaintOp::Brush { .. } | PaintOp::Shape { .. } | PaintOp::Text { .. } => {
                let Some(mut layer) = Pixmap::new(area.w as u32, area.h as u32) else {
                    return out;
                };
                let t = Transform::from_translate(-(area.x as f32), -(area.y as f32));
                self.draw(&mut layer.as_mut(), t);
                composite(&mut out, area, &layer);
            }
            PaintOp::Pixelate {
                rect, block, shape, ..
            } => {
                retouch::pixelate(&mut out, area, *block);
                retouch::restrict(&mut out, p, *rect, *shape);
            }
            PaintOp::Blur {
                rect,
                radius,
                shape,
            } => {
                retouch::blur(&mut out, area, *radius);
                retouch::restrict(&mut out, p, *rect, *shape);
            }
            PaintOp::Clone {
                points,
                offset,
                width,
            } => {
                let Some(mask) = brush_mask(points, *width, area) else {
                    return out;
                };
                let [dx, dy] = offset.map(|o| o.round() as isize);
                blend_from(&mut out, area, &mask, |x, y| {
                    let (sx, sy) = (x as isize + dx, y as isize + dy);
                    (sx >= 0 && sy >= 0 && (sx as usize) < p.width && (sy as usize) < p.height)
                        .then(|| p.data[sy as usize * p.width + sx as usize])
                });
            }
            PaintOp::Erase { points, width } => {
                let Some(base) = before_painting().filter(|b| b.size() == p.size()) else {
                    return out;
                };
                let Some(mask) = brush_mask(points, *width, area) else {
                    return out;
                };
                blend_from(&mut out, area, &mask, |x, y| {
                    Some(base.data[y * base.width + x])
                });
            }
            PaintOp::Heal { points, width } => {
                if let Some(mask) = brush_mask(points, *width, area) {
                    retouch::heal(&mut out, area, mask.data());
                }
            }
        }
        out
    }

    /// Draws a brush, shape or text step onto `pixmap` (premultiplied), placed by `t`
    /// (image pixels → pixmap pixels). Also used for the on-screen preview.
    pub fn draw(&self, pixmap: &mut tiny_skia::PixmapMut, t: Transform) {
        match self {
            PaintOp::Brush { points, style } => {
                let paint = paint_of(style.color, style.opacity);
                match polyline(points) {
                    Some(path) => {
                        pixmap.stroke_path(&path, &paint, &round_stroke(style.width), t, None)
                    }
                    None => {
                        if let Some(dot) = dot(points, style.width) {
                            pixmap.fill_path(&dot, &paint, FillRule::Winding, t, None);
                        }
                    }
                }
            }
            PaintOp::Shape {
                kind,
                from,
                to,
                style,
            } => draw_shape(pixmap, *kind, *from, *to, style, t),
            PaintOp::Text { at, spec, angle } => {
                if let Some(l) = text::layout(spec) {
                    let (cx, cy) = (
                        l.bounds.x() + l.bounds.width() / 2.0,
                        l.bounds.y() + l.bounds.height() / 2.0,
                    );
                    let t = t
                        .pre_translate(at[0], at[1])
                        .pre_concat(Transform::from_rotate_at(*angle, cx, cy));
                    l.draw(pixmap, t);
                }
            }
            _ => {}
        }
    }

    /// The painted area of a clone / heal / erase stroke as a mask, placed by `t`.
    pub fn mask(&self, width: u32, height: u32, t: Transform) -> Option<Mask> {
        let (points, w) = match self {
            PaintOp::Clone { points, width, .. }
            | PaintOp::Heal { points, width }
            | PaintOp::Erase { points, width } => (points, *width),
            _ => return None,
        };
        let mut mask = Mask::new(width, height)?;
        fill_brush(&mut mask, points, w, t);
        Some(mask)
    }
}

/// The corners of `rect` turned by `degrees` (clockwise) around its middle.
pub fn rotated_corners(rect: Rect, degrees: f32) -> [Point; 4] {
    let (cx, cy) = (
        rect.x() + rect.width() / 2.0,
        rect.y() + rect.height() / 2.0,
    );
    [
        [rect.left(), rect.top()],
        [rect.right(), rect.top()],
        [rect.right(), rect.bottom()],
        [rect.left(), rect.bottom()],
    ]
    .map(|[x, y]| {
        let [dx, dy] = super::effects::watermark::rotate_vec([x - cx, y - cy], degrees);
        [cx + dx, cy + dy]
    })
}

/// Bounding box of `points`, grown by `margin`.
fn points_bounds(points: &[Point], margin: f32) -> Option<Rect> {
    let first = points.first()?;
    let (mut l, mut t, mut r, mut b) = (first[0], first[1], first[0], first[1]);
    for p in points {
        l = l.min(p[0]);
        t = t.min(p[1]);
        r = r.max(p[0]);
        b = b.max(p[1]);
    }
    Rect::from_ltrb(l - margin, t - margin, r + margin, b + margin)
}

/// `r` as whole pixels inside an image of `size`; None if nothing is left.
pub fn clip(r: Rect, size: [usize; 2]) -> Option<PxRect> {
    let x0 = r.left().floor().max(0.0) as usize;
    let y0 = r.top().floor().max(0.0) as usize;
    let x1 = (r.right().ceil().max(0.0) as usize).min(size[0]);
    let y1 = (r.bottom().ceil().max(0.0) as usize).min(size[1]);
    (x1 > x0 && y1 > y0).then(|| PxRect {
        x: x0,
        y: y0,
        w: x1 - x0,
        h: y1 - y0,
    })
}

fn paint_of(color: [u8; 3], opacity: f32) -> Paint<'static> {
    let mut paint = Paint::default();
    let a = (opacity.clamp(0.0, 1.0) * 255.0).round() as u8;
    paint.set_color_rgba8(color[0], color[1], color[2], a);
    paint.anti_alias = true;
    paint
}

fn round_stroke(width: f32) -> Stroke {
    Stroke {
        width: width.max(0.5),
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    }
}

/// The points as one line; None if they are all in one place (then a dot is drawn).
fn polyline(points: &[Point]) -> Option<Path> {
    let first = points.first()?;
    if points.iter().all(|p| p == first) {
        return None;
    }
    let mut pb = PathBuilder::new();
    pb.move_to(first[0], first[1]);
    for p in &points[1..] {
        pb.line_to(p[0], p[1]);
    }
    pb.finish()
}

fn dot(points: &[Point], width: f32) -> Option<Path> {
    let p = points.first()?;
    PathBuilder::from_circle(p[0], p[1], (width / 2.0).max(0.5))
}

/// Fills the round-ended brush stroke along `points` into `mask`.
fn fill_brush(mask: &mut Mask, points: &[Point], width: f32, t: Transform) {
    let path = match polyline(points) {
        Some(line) => line.stroke(&round_stroke(width), t.sx.abs().max(t.sy.abs())),
        None => dot(points, width),
    };
    if let Some(path) = path {
        mask.fill_path(&path, FillRule::Winding, true, t);
    }
}

/// The stroke mask over `area` (image pixels).
fn brush_mask(points: &[Point], width: f32, area: PxRect) -> Option<Mask> {
    let mut mask = Mask::new(area.w as u32, area.h as u32)?;
    let t = Transform::from_translate(-(area.x as f32), -(area.y as f32));
    fill_brush(&mut mask, points, width, t);
    Some(mask)
}

/// Arrow head length for a line `width`.
fn head_length(width: f32) -> f32 {
    (width * 4.0).max(12.0)
}

fn draw_shape(
    pixmap: &mut tiny_skia::PixmapMut,
    kind: ShapeKind,
    from: Point,
    to: Point,
    style: &Style,
    t: Transform,
) {
    let paint = paint_of(style.color, style.opacity);
    let stroke = Stroke {
        width: style.width.max(0.5),
        line_cap: LineCap::Round,
        line_join: if matches!(kind, ShapeKind::Rect) {
            LineJoin::Miter
        } else {
            LineJoin::Round
        },
        ..Stroke::default()
    };
    let rect = Rect::from_ltrb(
        from[0].min(to[0]),
        from[1].min(to[1]),
        from[0].max(to[0]),
        from[1].max(to[1]),
    );
    let fill_or_stroke = |pixmap: &mut tiny_skia::PixmapMut, path: &Path| {
        if style.fill {
            pixmap.fill_path(path, &paint, FillRule::Winding, t, None);
        } else {
            pixmap.stroke_path(path, &paint, &stroke, t, None);
        }
    };
    match kind {
        ShapeKind::Line => {
            if let Some(line) = polyline(&[from, to]) {
                pixmap.stroke_path(&line, &paint, &stroke, t, None);
            }
        }
        ShapeKind::Arrow => {
            let (dx, dy) = (to[0] - from[0], to[1] - from[1]);
            let len = (dx * dx + dy * dy).sqrt();
            if len < 0.5 {
                return;
            }
            let (ux, uy) = (dx / len, dy / len);
            let head = head_length(style.width).min(len * 0.5);
            let base = [to[0] - ux * head, to[1] - uy * head];
            let Some(mut layer) = Pixmap::new(pixmap.width(), pixmap.height()) else {
                return;
            };
            let solid = paint_of(style.color, 1.0);
            let shaft_end = [to[0] - ux * head * 0.6, to[1] - uy * head * 0.6];
            if let Some(shaft) = polyline(&[from, shaft_end]) {
                layer.stroke_path(&shaft, &solid, &stroke, t, None);
            }
            let half = head * 0.55;
            let mut pb = PathBuilder::new();
            pb.move_to(to[0], to[1]);
            pb.line_to(base[0] - uy * half, base[1] + ux * half);
            pb.line_to(base[0] + uy * half, base[1] - ux * half);
            pb.close();
            if let Some(path) = pb.finish() {
                layer.fill_path(&path, &solid, FillRule::Winding, t, None);
            }
            let paint = tiny_skia::PixmapPaint {
                opacity: style.opacity.clamp(0.0, 1.0),
                ..tiny_skia::PixmapPaint::default()
            };
            pixmap.draw_pixmap(0, 0, layer.as_ref(), &paint, Transform::identity(), None);
        }
        ShapeKind::Rect => {
            if let Some(r) = rect {
                fill_or_stroke(pixmap, &PathBuilder::from_rect(r));
            }
        }
        ShapeKind::Ellipse => {
            if let Some(path) = rect.and_then(PathBuilder::from_oval) {
                fill_or_stroke(pixmap, &path);
            }
        }
    }
}

/// Puts the premultiplied `layer` over the straight RGBA image at `area` ("source over").
fn composite(out: &mut Pixels, area: PxRect, layer: &Pixmap) {
    let src = layer.data().as_chunks::<4>().0;
    for row in 0..area.h {
        let line = &mut out.data[(area.y + row) * out.width + area.x..][..area.w];
        for (d, s) in line.iter_mut().zip(&src[row * area.w..(row + 1) * area.w]) {
            *d = over(*s, *d);
        }
    }
}

/// Premultiplied `s` over straight `d`, result straight.
fn over(s: [u8; 4], d: [u8; 4]) -> [u8; 4] {
    match s[3] {
        0 => d,
        255 => [s[0], s[1], s[2], 255],
        sa => {
            let sa = sa as f32 / 255.0;
            let da = d[3] as f32 / 255.0;
            let keep = da * (1.0 - sa);
            let a = sa + keep;
            let c = |i: usize| {
                let v = (s[i] as f32 / 255.0 + d[i] as f32 / 255.0 * keep) / a;
                (v * 255.0).round().clamp(0.0, 255.0) as u8
            };
            [c(0), c(1), c(2), (a * 255.0).round() as u8]
        }
    }
}

/// Mixes `source(x, y)` into the image by the mask coverage (straight RGBA, linear mix).
fn blend_from(
    out: &mut Pixels,
    area: PxRect,
    mask: &Mask,
    source: impl Fn(usize, usize) -> Option<[u8; 4]>,
) {
    let m = mask.data();
    for row in 0..area.h {
        let y = area.y + row;
        for col in 0..area.w {
            let k = m[row * area.w + col];
            if k == 0 {
                continue;
            }
            let x = area.x + col;
            let Some(s) = source(x, y) else { continue };
            let d = &mut out.data[y * out.width + x];
            *d = mix(*d, s, k);
        }
    }
}

/// `a` → `b` by `k`/255, weighting colours by alpha (no dark fringes at transparency).
pub fn mix(a: [u8; 4], b: [u8; 4], k: u8) -> [u8; 4] {
    if k == 255 {
        return b;
    }
    let t = k as f32 / 255.0;
    let (aa, ba) = (a[3] as f32, b[3] as f32);
    let alpha = aa + (ba - aa) * t;
    if alpha <= 0.0 {
        return [0, 0, 0, 0];
    }
    let c = |i: usize| {
        let v = (a[i] as f32 * aa * (1.0 - t) + b[i] as f32 * ba * t) / alpha;
        v.round().clamp(0.0, 255.0) as u8
    };
    [c(0), c(1), c(2), alpha.round() as u8]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turned_corners_keep_the_middle_and_quarter_turn_swaps_sides() {
        let r = Rect::from_xywh(0.0, 0.0, 100.0, 40.0).unwrap();
        let c = rotated_corners(r, 90.0);
        // Clockwise quarter turn: the top left corner goes to the top right of the turned box.
        assert!(
            (c[0][0] - 70.0).abs() < 1e-3 && (c[0][1] + 30.0).abs() < 1e-3,
            "{c:?}"
        );
        let b = points_bounds(&c, 0.0).unwrap();
        assert!((b.width() - 40.0).abs() < 1e-3 && (b.height() - 100.0).abs() < 1e-3);
        assert_eq!(rotated_corners(r, 0.0)[2], [100.0, 40.0]);
    }

    fn white(w: usize, h: usize) -> Pixels {
        Pixels::new(w, h, vec![[255, 255, 255, 255]; w * h])
    }

    fn red(width: f32, opacity: f32) -> Style {
        Style {
            color: [255, 0, 0],
            opacity,
            width,
            fill: false,
        }
    }

    fn at(p: &Pixels, x: usize, y: usize) -> [u8; 4] {
        p.data[y * p.width + x]
    }

    #[test]
    fn brush_paints_only_along_the_line() {
        let img = white(40, 20);
        let op = PaintOp::Brush {
            points: vec![[5.0, 10.0], [35.0, 10.0]],
            style: red(4.0, 1.0),
        };
        let out = op.apply(&img, &|| None);
        assert_eq!(at(&out, 20, 10), [255, 0, 0, 255]);
        assert_eq!(at(&out, 20, 2), [255, 255, 255, 255]);
        assert_eq!(out.size(), img.size());
    }

    #[test]
    fn half_transparent_stroke_is_even_where_it_crosses_itself() {
        let img = white(40, 40);
        let op = PaintOp::Brush {
            points: vec![[5.0, 20.0], [35.0, 20.0], [20.0, 5.0], [20.0, 35.0]],
            style: red(4.0, 0.5),
        };
        let out = op.apply(&img, &|| None);
        // The crossing and a plain part look the same.
        assert_eq!(at(&out, 20, 20), at(&out, 10, 20));
        assert!(at(&out, 10, 20)[1] > 100 && at(&out, 10, 20)[1] < 150);
    }

    #[test]
    fn single_click_makes_a_dot() {
        let img = white(20, 20);
        let op = PaintOp::Brush {
            points: vec![[10.0, 10.0]],
            style: red(6.0, 1.0),
        };
        assert_eq!(at(&op.apply(&img, &|| None), 10, 10), [255, 0, 0, 255]);
    }

    #[test]
    fn shapes_outline_and_fill() {
        let img = white(50, 50);
        let rect = |fill| PaintOp::Shape {
            kind: ShapeKind::Rect,
            from: [10.0, 10.0],
            to: [40.0, 40.0],
            style: Style {
                fill,
                ..red(2.0, 1.0)
            },
        };
        let outline = rect(false).apply(&img, &|| None);
        assert_eq!(at(&outline, 10, 25)[1], 0, "edge painted");
        assert_eq!(at(&outline, 25, 25), [255, 255, 255, 255], "inside empty");
        let filled = rect(true).apply(&img, &|| None);
        assert_eq!(at(&filled, 25, 25), [255, 0, 0, 255]);
        let ellipse = PaintOp::Shape {
            kind: ShapeKind::Ellipse,
            from: [10.0, 10.0],
            to: [40.0, 40.0],
            style: Style {
                fill: true,
                ..red(2.0, 1.0)
            },
        }
        .apply(&img, &|| None);
        assert_eq!(at(&ellipse, 25, 25), [255, 0, 0, 255]);
        assert_eq!(at(&ellipse, 11, 11), [255, 255, 255, 255], "corner outside");
        let arrow = PaintOp::Shape {
            kind: ShapeKind::Arrow,
            from: [5.0, 25.0],
            to: [45.0, 25.0],
            style: red(3.0, 1.0),
        }
        .apply(&img, &|| None);
        assert_eq!(at(&arrow, 20, 25), [255, 0, 0, 255]);
        // The head is wider than the line.
        assert_eq!(at(&arrow, 35, 28)[1], 0);
        assert_eq!(at(&arrow, 20, 28), [255, 255, 255, 255]);
    }

    #[test]
    fn painting_outside_the_image_is_harmless() {
        let img = white(10, 10);
        let op = PaintOp::Brush {
            points: vec![[-50.0, -50.0], [-40.0, -40.0]],
            style: red(4.0, 1.0),
        };
        assert_eq!(op.apply(&img, &|| None), img);
    }

    #[test]
    fn transparent_image_gets_a_clean_colour() {
        let img = Pixels::new(10, 10, vec![[0, 0, 0, 0]; 100]);
        let op = PaintOp::Brush {
            points: vec![[0.0, 5.0], [10.0, 5.0]],
            style: red(4.0, 0.5),
        };
        let p = at(&op.apply(&img, &|| None), 5, 5);
        assert_eq!([p[0], p[1], p[2]], [255, 0, 0], "no dark fringe");
        assert!((p[3] as i32 - 128).abs() <= 1);
    }

    #[test]
    fn clone_copies_from_the_offset_and_erase_restores() {
        let mut img = white(40, 20);
        for y in 0..20 {
            for x in 0..10 {
                img.data[y * 40 + x] = [0, 0, 255, 255];
            }
        }
        let clone = PaintOp::Clone {
            points: vec![[25.0, 10.0], [30.0, 10.0]],
            offset: [-20.0, 0.0],
            width: 6.0,
        };
        let cloned = clone.apply(&img, &|| None);
        assert_eq!(at(&cloned, 27, 10), [0, 0, 255, 255]);
        assert_eq!(at(&cloned, 27, 2), [255, 255, 255, 255]);

        let erase = PaintOp::Erase {
            points: vec![[25.0, 10.0], [30.0, 10.0]],
            width: 10.0,
        };
        let base = Arc::new(img.clone());
        let erased = erase.apply(&cloned, &|| Some(Arc::clone(&base)));
        assert_eq!(at(&erased, 27, 10), [255, 255, 255, 255]);
        // Without a base (or a different size) the eraser does nothing.
        assert_eq!(erase.apply(&cloned, &|| None), cloned);
    }

    #[test]
    fn mix_ends() {
        let a = [10, 20, 30, 255];
        let b = [200, 100, 0, 255];
        assert_eq!(mix(a, b, 255), b);
        assert_eq!(mix(a, b, 0), a);
    }

    #[test]
    fn round_pixelate_and_blur_replay_the_same_and_stay_inside_the_ellipse() {
        let data = (0..40usize * 40)
            .map(|i| {
                let v = (i * 2654435761 % 251) as u8;
                [v, v.wrapping_mul(3), v.wrapping_mul(7), 255]
            })
            .collect();
        let p = Pixels::new(40, 40, data);
        let rect = PxRect {
            x: 5,
            y: 5,
            w: 30,
            h: 30,
        };
        for op in [
            PaintOp::Pixelate {
                rect,
                block: 6,
                shape: RegionShape::Ellipse,
            },
            PaintOp::Blur {
                rect,
                radius: 4,
                shape: RegionShape::Ellipse,
            },
        ] {
            let none = || None;
            let a = op.apply(&p, &none);
            assert_eq!(a, op.apply(&p, &none), "replay is deterministic");
            assert_eq!(a.data[5 * 40 + 5], p.data[5 * 40 + 5], "box corner is kept");
            assert_ne!(a.data[20 * 40 + 20], p.data[20 * 40 + 20], "centre changed");
        }
        // The rectangle default changes the corner.
        let rect_op = PaintOp::Pixelate {
            rect,
            block: 6,
            shape: RegionShape::Rect,
        };
        assert_ne!(
            rect_op.apply(&p, &|| None).data[5 * 40 + 5],
            p.data[5 * 40 + 5]
        );
    }
}
