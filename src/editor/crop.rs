//! The crop selection: drawing, moving and resizing a rectangle on the image, with a fixed
//! aspect ratio if chosen and, for lossless JPEG cropping, a snapping grid.
//!
//! Everything here is in image pixels (floating point while dragging).

use eframe::egui::{Pos2, Rect, Vec2, pos2, vec2};

use super::effects::watermark::{angle_towards, rotate_vec, wrap_degrees};
use super::pixels::PxRect;
use super::region::Region;
use super::retouch::RegionShape;

/// Aspect ratio choices of the crop tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Aspect {
    Free,
    /// The proportions of the image itself.
    Original,
    Ratio(u32, u32),
}

pub const ASPECTS: [Aspect; 6] = [
    Aspect::Free,
    Aspect::Ratio(1, 1),
    Aspect::Ratio(4, 3),
    Aspect::Ratio(3, 2),
    Aspect::Ratio(16, 9),
    Aspect::Original,
];

/// Lossless JPEG cropping: the left and top edge must be on this grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Grid {
    pub origin: [usize; 2],
    pub step: [usize; 2],
}

/// What a drag started on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Hit {
    /// Outside the selection: a new one from this point.
    New(Pos2),
    /// Inside: move it.
    Inside,
    /// A handle: -1 / 0 / 1 for the left / no / right side and top / no / bottom side.
    Handle(i8, i8),
}

#[derive(Debug, Clone, Copy)]
struct Drag {
    hit: Hit,
    start_rect: Rect,
    start: Pos2,
}

/// Where the rotation handle is: beside or inside one of the frame's sides.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HandleSpot {
    /// The side, as in `Hit::Handle`.
    pub side: [f32; 2],
    pub inside: bool,
}

/// Turning the selection.
#[derive(Debug, Clone, Copy)]
struct Turning {
    /// Direction of the pointer from the middle, and the angle of the frame, at the start.
    pointer: f32,
    angle: f32,
    spot: HandleSpot,
}

#[derive(Debug, Clone)]
pub struct CropTool {
    /// The selection, before turning.
    pub sel: Option<Rect>,
    /// Pixelate and blur: degrees, clockwise around the middle of `sel`. 0 for cropping.
    pub angle: f32,
    pub aspect: Aspect,
    /// Taller than wide (the ratio turned).
    pub portrait: bool,
    drag: Option<Drag>,
    turning: Option<Turning>,
}

impl Default for CropTool {
    fn default() -> Self {
        Self {
            sel: None,
            angle: 0.0,
            aspect: Aspect::Free,
            portrait: false,
            drag: None,
            turning: None,
        }
    }
}

/// Smallest selection side, in pixels.
const MIN_SIDE: f32 = 2.0;

impl CropTool {
    /// Width / height, if fixed.
    pub fn ratio(&self, image: [usize; 2]) -> Option<f32> {
        let r = match self.aspect {
            Aspect::Free => return None,
            Aspect::Original => image[0] as f32 / image[1].max(1) as f32,
            Aspect::Ratio(a, b) => a as f32 / b as f32,
        };
        Some(if self.portrait { 1.0 / r } else { r })
    }

    pub fn dragging(&self) -> bool {
        self.drag.is_some() || self.turning.is_some()
    }

    /// Where the rotation handle was when the turning drag began; it stays there.
    pub fn turning(&self) -> Option<HandleSpot> {
        self.turning.map(|t| t.spot)
    }

    pub fn start_turn(&mut self, pos: Pos2, spot: HandleSpot) {
        if let Some(r) = self.sel {
            self.turning = Some(Turning {
                pointer: angle_towards(r.center().into(), pos.into()),
                angle: self.angle,
                spot,
            });
        }
    }

    /// The pointer moved to `pos` while turning. The angle goes in steps of `step` degrees.
    pub fn turn_to(&mut self, pos: Pos2, step: f32) {
        if let (Some(t), Some(r)) = (self.turning, self.sel) {
            let now = angle_towards(r.center().into(), pos.into());
            let angle = t.angle + now - t.pointer;
            self.angle = wrap_degrees((angle / step).round() * step);
        }
    }

    /// Back to an upright selection inside the image (for cropping).
    pub fn set_upright(&mut self, image: [usize; 2]) {
        self.angle = 0.0;
        self.sel = self
            .sel
            .map(|r| r.intersect(image_bounds(image)))
            .filter(|r| r.width() >= MIN_SIDE && r.height() >= MIN_SIDE);
    }

    /// The area pixelate and blur act on. Upright it is whole pixels inside the image.
    pub fn region(&self, image: [usize; 2], shape: RegionShape) -> Option<Region> {
        if self.angle == 0.0 {
            return Some(Region::upright(self.px(image)?, shape));
        }
        let r = self.sel?;
        Some(Region {
            centre: r.center().into(),
            size: r.size().into(),
            angle: self.angle,
            shape,
        })
    }

    /// What is under `pos`. `tolerance`: handle size in image pixels.
    pub fn hit(&self, pos: Pos2, tolerance: f32) -> Hit {
        let Some(r) = self.sel else {
            return Hit::New(pos);
        };
        let p = r.center() + turn(pos - r.center(), -self.angle);
        let side = |v: f32, lo: f32, hi: f32| -> Option<i8> {
            if (v - lo).abs() <= tolerance {
                Some(-1)
            } else if (v - hi).abs() <= tolerance {
                Some(1)
            } else if v > lo && v < hi {
                Some(0)
            } else {
                None
            }
        };
        match (
            side(p.x, r.left(), r.right()),
            side(p.y, r.top(), r.bottom()),
        ) {
            (Some(0), Some(0)) => Hit::Inside,
            (Some(hx), Some(hy)) => Hit::Handle(hx, hy),
            _ => Hit::New(pos),
        }
    }

    pub fn start_drag(&mut self, pos: Pos2, tolerance: f32) {
        let hit = self.hit(pos, tolerance);
        if matches!(hit, Hit::New(_)) {
            self.angle = 0.0;
        }
        self.drag = Some(Drag {
            hit,
            start_rect: self.sel.unwrap_or(Rect::NOTHING),
            start: pos,
        });
    }

    /// The pointer moved to `pos` while dragging.
    pub fn drag_to(&mut self, pos: Pos2, image: [usize; 2], grid: Option<Grid>) {
        let Some(d) = self.drag else { return };
        let bounds = image_bounds(image);
        let ratio = self.ratio(image);
        if self.angle != 0.0 {
            self.sel = Some(drag_turned(d, pos, self.angle, ratio, bounds));
            return;
        }
        let rect = drag_rect(d.hit, d.start_rect, d.start, pos, ratio, bounds);
        self.sel = Some(snap(rect, grid, bounds));
    }

    /// The drag ended. A selection too small to see is dropped.
    pub fn end_drag(&mut self) {
        self.drag = None;
        self.turning = None;
        if self
            .sel
            .is_some_and(|r| r.width() < MIN_SIDE || r.height() < MIN_SIDE)
        {
            self.sel = None;
        }
    }

    /// The selection in whole pixels, inside the image.
    pub fn px(&self, image: [usize; 2]) -> Option<PxRect> {
        let r = self.sel?;
        let x0 = (r.left().round().max(0.0) as usize).min(image[0] - 1);
        let y0 = (r.top().round().max(0.0) as usize).min(image[1] - 1);
        let x1 = (r.right().round() as usize).clamp(x0 + 1, image[0]);
        let y1 = (r.bottom().round() as usize).clamp(y0 + 1, image[1]);
        Some(PxRect {
            x: x0,
            y: y0,
            w: x1 - x0,
            h: y1 - y0,
        })
    }

    /// Typed values from the toolbar.
    pub fn set_px(&mut self, r: PxRect, image: [usize; 2], grid: Option<Grid>) {
        let bounds = image_bounds(image);
        self.angle = 0.0;
        let rect = Rect::from_min_size(pos2(r.x as f32, r.y as f32), vec2(r.w as f32, r.h as f32));
        self.sel = Some(snap(rect.intersect(bounds), grid, bounds));
    }

    /// The aspect ratio (or its direction) changed: fit the selection to it, centred.
    pub fn apply_ratio(&mut self, image: [usize; 2], grid: Option<Grid>) {
        let bounds = image_bounds(image);
        let Some(ratio) = self.ratio(image) else {
            return;
        };
        self.angle = 0.0;
        let base = self.sel.unwrap_or(bounds);
        let area = base.width() * base.height();
        let mut size = vec2((area * ratio).sqrt(), (area / ratio).sqrt());
        let fit = (bounds.width() / size.x)
            .min(bounds.height() / size.y)
            .min(1.0);
        size *= fit;
        let rect = Rect::from_center_size(base.center(), size);
        self.sel = Some(snap(keep_inside(rect, bounds), grid, bounds));
    }
}

fn image_bounds(image: [usize; 2]) -> Rect {
    Rect::from_min_size(Pos2::ZERO, vec2(image[0] as f32, image[1] as f32))
}

/// `v` turned clockwise.
pub fn turn(v: Vec2, degrees: f32) -> Vec2 {
    rotate_vec(v.into(), degrees).into()
}

/// The unturned frame of a selection turned by `angle`, after dragging it to `now`. It may
/// hang over the edge of the image, so a turned area can reach into the corners.
fn drag_turned(d: Drag, now: Pos2, angle: f32, ratio: Option<f32>, bounds: Rect) -> Rect {
    let r = d.start_rect;
    let c = r.center();
    if d.hit == Hit::Inside {
        let centre = bounds.clamp(c + (now - d.start));
        return Rect::from_center_size(centre, r.size());
    }
    let everywhere = Rect::from_center_size(c, Vec2::splat(1.0e6));
    let moved = c + turn(now - d.start, -angle);
    let out = drag_rect(d.hit, r, c, moved, ratio, everywhere);
    Rect::from_center_size(c + turn(out.center() - c, angle), out.size())
}

/// The selection after dragging from `start` to `now`.
pub fn drag_rect(
    hit: Hit,
    start_rect: Rect,
    start: Pos2,
    now: Pos2,
    ratio: Option<f32>,
    bounds: Rect,
) -> Rect {
    let now = bounds.clamp(now);
    match hit {
        Hit::New(anchor) => from_anchor(bounds.clamp(anchor), now, ratio, bounds),
        Hit::Inside => keep_inside(start_rect.translate(now - start), bounds),
        Hit::Handle(hx, hy) => {
            let delta = now - start;
            let r = start_rect;
            match (hx, hy, ratio) {
                // Corner with a fixed ratio: the opposite corner stays.
                (hx, hy, Some(_)) if hx != 0 && hy != 0 => {
                    let anchor = pos2(
                        if hx < 0 { r.right() } else { r.left() },
                        if hy < 0 { r.bottom() } else { r.top() },
                    );
                    let corner = pos2(
                        if hx < 0 { r.left() } else { r.right() },
                        if hy < 0 { r.top() } else { r.bottom() },
                    ) + delta;
                    from_anchor(anchor, corner, ratio, bounds)
                }
                // Edge with a fixed ratio: the other side follows, centred.
                (hx, hy, Some(ratio)) => {
                    let mut out = r;
                    if hx != 0 {
                        move_side_x(&mut out, hx, delta.x);
                        let h = out.width() / ratio;
                        out = Rect::from_center_size(
                            pos2(out.center().x, r.center().y),
                            vec2(out.width(), h),
                        );
                    } else {
                        move_side_y(&mut out, hy, delta.y);
                        let w = out.height() * ratio;
                        out = Rect::from_center_size(
                            pos2(r.center().x, out.center().y),
                            vec2(w, out.height()),
                        );
                    }
                    shrink_into(out, bounds, Some(ratio))
                }
                (hx, hy, None) => {
                    let mut out = r;
                    move_side_x(&mut out, hx, delta.x);
                    move_side_y(&mut out, hy, delta.y);
                    out.intersect(bounds)
                }
            }
        }
    }
}

fn move_side_x(r: &mut Rect, side: i8, dx: f32) {
    match side {
        -1 => r.min.x = (r.min.x + dx).min(r.max.x - MIN_SIDE),
        1 => r.max.x = (r.max.x + dx).max(r.min.x + MIN_SIDE),
        _ => {}
    }
}

fn move_side_y(r: &mut Rect, side: i8, dy: f32) {
    match side {
        -1 => r.min.y = (r.min.y + dy).min(r.max.y - MIN_SIDE),
        1 => r.max.y = (r.max.y + dy).max(r.min.y + MIN_SIDE),
        _ => {}
    }
}

/// A rectangle from a fixed corner to the pointer; with a ratio, the larger fitting one.
fn from_anchor(anchor: Pos2, to: Pos2, ratio: Option<f32>, bounds: Rect) -> Rect {
    let d = to - anchor;
    let Some(ratio) = ratio else {
        return Rect::from_two_pos(anchor, to);
    };
    let (sx, sy) = (sign(d.x), sign(d.y));
    let (mut w, mut h) = (d.x.abs(), d.y.abs());
    if w / ratio > h {
        h = w / ratio;
    } else {
        w = h * ratio;
    }
    let room_x = if sx > 0.0 {
        bounds.right() - anchor.x
    } else {
        anchor.x - bounds.left()
    };
    let room_y = if sy > 0.0 {
        bounds.bottom() - anchor.y
    } else {
        anchor.y - bounds.top()
    };
    let k = (room_x / w.max(f32::EPSILON))
        .min(room_y / h.max(f32::EPSILON))
        .min(1.0);
    let (w, h) = (w * k, h * k);
    Rect::from_two_pos(anchor, anchor + vec2(w * sx, h * sy))
}

fn sign(v: f32) -> f32 {
    if v < 0.0 { -1.0 } else { 1.0 }
}

/// Moves `r` (without resizing) so it is inside `bounds` (shrinks only if larger).
fn keep_inside(r: Rect, bounds: Rect) -> Rect {
    let size = r.size().min(bounds.size());
    let min = pos2(
        r.min.x.clamp(bounds.min.x, bounds.max.x - size.x),
        r.min.y.clamp(bounds.min.y, bounds.max.y - size.y),
    );
    Rect::from_min_size(min, size)
}

/// Scales `r` down around its centre to fit `bounds`, keeping the ratio, then moves it in.
fn shrink_into(r: Rect, bounds: Rect, ratio: Option<f32>) -> Rect {
    let mut size = r.size();
    if ratio.is_some() {
        let k = (bounds.width() / size.x)
            .min(bounds.height() / size.y)
            .min(1.0);
        size *= k;
    }
    keep_inside(Rect::from_center_size(r.center(), size), bounds)
}

/// Moves the top-left corner onto the grid (nearest point that keeps the selection inside).
fn snap(r: Rect, grid: Option<Grid>, bounds: Rect) -> Rect {
    let Some(g) = grid else { return r };
    let snap1 = |v: f32, origin: usize, step: usize, size: f32, max: f32| -> f32 {
        let (o, s) = (origin as f32, step as f32);
        let mut k = ((v - o) / s).round().max(0.0);
        // Pushing right / down out of the image: one step back.
        while k > 0.0 && o + k * s + size > max + 0.01 {
            k -= 1.0;
        }
        o + k * s
    };
    let x = snap1(r.min.x, g.origin[0], g.step[0], r.width(), bounds.max.x);
    let y = snap1(r.min.y, g.origin[1], g.step[1], r.height(), bounds.max.y);
    let size = Vec2::new(
        r.width().min(bounds.max.x - x),
        r.height().min(bounds.max.y - y),
    );
    Rect::from_min_size(pos2(x, y), size)
}

#[cfg(test)]
mod tests {
    use super::*;

    const IMG: [usize; 2] = [400, 300];

    fn bounds() -> Rect {
        Rect::from_min_size(Pos2::ZERO, vec2(400.0, 300.0))
    }

    #[test]
    fn new_selection_follows_the_pointer_and_stays_inside() {
        let mut t = CropTool::default();
        t.start_drag(pos2(100.0, 100.0), 4.0);
        t.drag_to(pos2(500.0, 50.0), IMG, None);
        assert_eq!(
            t.sel,
            Some(Rect::from_min_max(pos2(100.0, 50.0), pos2(400.0, 100.0)))
        );
    }

    #[test]
    fn fixed_ratio_from_anchor_fits_in_image() {
        let r = from_anchor(pos2(300.0, 200.0), pos2(400.0, 210.0), Some(1.0), bounds());
        // 100 wide wanted, but only 100 below the anchor: a 100x100 square.
        assert_eq!(
            r,
            Rect::from_min_max(pos2(300.0, 200.0), pos2(400.0, 300.0))
        );
        let r = from_anchor(
            pos2(0.0, 0.0),
            pos2(400.0, 300.0),
            Some(16.0 / 9.0),
            bounds(),
        );
        assert!((r.width() / r.height() - 16.0 / 9.0).abs() < 0.001);
        assert!(bounds().contains_rect(r));
    }

    #[test]
    fn a_one_to_one_ratio_drags_a_circle_box() {
        // Shift in the round pixelate / blur selection is this 1:1 ratio.
        let ratio = Some(1.0);
        let start = pos2(100.0, 100.0);
        let r = drag_rect(
            Hit::New(start),
            Rect::NOTHING,
            start,
            pos2(300.0, 150.0),
            ratio,
            bounds(),
        );
        assert!((r.width() - r.height()).abs() < 0.001, "{r:?}");
    }

    #[test]
    fn portrait_turns_the_ratio() {
        let mut t = CropTool {
            aspect: Aspect::Ratio(4, 3),
            ..Default::default()
        };
        assert_eq!(t.ratio(IMG), Some(4.0 / 3.0));
        t.portrait = true;
        assert_eq!(t.ratio(IMG), Some(0.75));
        t.aspect = Aspect::Original;
        t.portrait = false;
        assert_eq!(t.ratio([300, 400]), Some(0.75));
    }

    #[test]
    fn handles_and_moving() {
        let mut t = CropTool {
            sel: Some(Rect::from_min_max(pos2(100.0, 100.0), pos2(200.0, 200.0))),
            ..Default::default()
        };
        assert_eq!(t.hit(pos2(150.0, 150.0), 5.0), Hit::Inside);
        assert_eq!(t.hit(pos2(101.0, 199.0), 5.0), Hit::Handle(-1, 1));
        assert_eq!(t.hit(pos2(150.0, 98.0), 5.0), Hit::Handle(0, -1));
        assert!(matches!(t.hit(pos2(10.0, 10.0), 5.0), Hit::New(_)));
        // Moving stops at the edge without shrinking.
        t.start_drag(pos2(150.0, 150.0), 5.0);
        t.drag_to(pos2(1000.0, 150.0), IMG, None);
        assert_eq!(
            t.sel,
            Some(Rect::from_min_max(pos2(300.0, 100.0), pos2(400.0, 200.0)))
        );
        t.end_drag();
        // Right edge handle without ratio.
        t.start_drag(pos2(400.0, 150.0), 5.0);
        t.drag_to(pos2(350.0, 150.0), IMG, None);
        assert_eq!(t.sel.unwrap().width(), 50.0);
    }

    #[test]
    fn grid_snaps_the_top_left_corner() {
        let g = Grid {
            origin: [3, 0],
            step: [16, 8],
        };
        let r = snap(
            Rect::from_min_size(pos2(30.0, 13.0), vec2(50.0, 50.0)),
            Some(g),
            bounds(),
        );
        assert_eq!(r.min, pos2(35.0, 16.0));
        assert_eq!(r.size(), vec2(50.0, 50.0));
        let px = CropTool {
            sel: Some(r),
            ..Default::default()
        }
        .px(IMG)
        .unwrap();
        assert_eq!((px.x - 3) % 16, 0);
    }

    #[test]
    fn tiny_selection_is_dropped() {
        let mut t = CropTool::default();
        t.start_drag(pos2(10.0, 10.0), 4.0);
        t.drag_to(pos2(11.0, 11.0), IMG, None);
        t.end_drag();
        assert_eq!(t.sel, None);
    }

    fn turned(angle: f32) -> CropTool {
        CropTool {
            sel: Some(Rect::from_min_max(pos2(100.0, 130.0), pos2(200.0, 170.0))),
            angle,
            ..Default::default()
        }
    }

    /// A point of the turned frame: -1..1 from the middle to the sides.
    fn point(t: &CropTool, x: f32, y: f32) -> Pos2 {
        let r = t.sel.unwrap();
        let v = vec2(x * r.width() / 2.0, y * r.height() / 2.0);
        r.center() + turn(v, t.angle)
    }

    const SPOT: HandleSpot = HandleSpot {
        side: [0.0, -1.0],
        inside: false,
    };

    #[test]
    fn turning_follows_the_pointer_from_where_it_was_taken() {
        let mut t = turned(0.0);
        t.start_turn(pos2(150.0, 100.0), SPOT); // above the middle
        assert!(t.dragging());
        t.turn_to(pos2(200.0, 150.0), 1.0); // right of it: a quarter turn, clockwise
        assert_eq!(t.angle, 90.0);
        // Shift: 15 degree steps.
        let p = pos2(150.0, 150.0) + turn(vec2(0.0, -50.0), 40.0);
        t.turn_to(p, 15.0);
        assert_eq!(t.angle, 45.0);
        t.end_drag();
        assert!(!t.dragging());
        // Taken anywhere, the frame does not jump at the start.
        t.start_turn(pos2(170.0, 190.0), SPOT);
        t.turn_to(pos2(170.0, 190.0), 1.0);
        assert_eq!(t.angle, 45.0);
    }

    #[test]
    fn a_turned_frame_is_hit_where_it_is_seen() {
        let t = turned(30.0);
        assert_eq!(t.hit(point(&t, 1.0, 1.0), 4.0), Hit::Handle(1, 1));
        assert_eq!(t.hit(point(&t, 0.0, -1.0), 4.0), Hit::Handle(0, -1));
        assert_eq!(t.hit(point(&t, 0.5, 0.5), 4.0), Hit::Inside);
        // A point near the corner of the frame before turning is outside now.
        let corner = pos2(195.0, 135.0);
        assert_eq!(t.hit(corner, 4.0), Hit::New(corner));
    }

    #[test]
    fn resizing_a_turned_frame_keeps_the_opposite_side_and_the_angle() {
        for angle in [30.0, -75.0, 160.0] {
            for (hx, hy) in [(1.0, 1.0), (-1.0, 1.0), (0.0, -1.0), (1.0, 0.0)] {
                let mut t = turned(angle);
                let (from, still) = (point(&t, hx, hy), point(&t, -hx, -hy));
                t.start_drag(from, 4.0);
                t.drag_to(from + turn(vec2(hx * 20.0, hy * 10.0), angle), IMG, None);
                let r = t.sel.unwrap();
                assert!((r.width() - 100.0 - hx.abs() * 20.0).abs() < 0.01, "{r:?}");
                assert!((r.height() - 40.0 - hy.abs() * 10.0).abs() < 0.01, "{r:?}");
                let now = point(&t, -hx, -hy);
                assert!(now.distance(still) < 0.01, "{angle} {hx} {hy}");
                assert_eq!(t.angle, angle);
            }
        }
    }

    #[test]
    fn a_turned_frame_moves_with_its_middle_inside_the_image() {
        let mut t = turned(45.0);
        t.start_drag(pos2(150.0, 150.0), 4.0);
        t.drag_to(pos2(1000.0, 160.0), IMG, None);
        let r = t.sel.unwrap();
        assert_eq!(r.center(), pos2(400.0, 160.0));
        assert_eq!(r.size(), vec2(100.0, 40.0));
        assert_eq!(t.region(IMG, RegionShape::Rect).unwrap().angle, 45.0);
        // The crop tool gets it upright and inside.
        t.set_upright(IMG);
        assert_eq!(t.angle, 0.0);
        assert!(bounds().contains_rect(t.sel.unwrap()));
    }

    #[test]
    fn a_new_selection_is_upright() {
        let mut t = turned(45.0);
        t.start_drag(pos2(10.0, 10.0), 4.0);
        assert_eq!(t.angle, 0.0);
    }
}
