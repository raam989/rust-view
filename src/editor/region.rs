//! The area pixelate and blur act on: a rectangle or the ellipse inside it, which may be
//! turned around its middle. Coordinates are image pixels.

use resvg::tiny_skia::Rect;

use super::effects::watermark::rotate_vec;
use super::paint::{mix, points_bounds, rotated_corners};
use super::pixels::{Pixels, PxRect};
use super::retouch::{RegionShape, average};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Region {
    pub centre: [f32; 2],
    /// Width and height before turning.
    pub size: [f32; 2],
    /// Degrees, clockwise around the middle.
    pub angle: f32,
    pub shape: RegionShape,
}

impl Region {
    /// An upright region over whole pixels.
    pub fn upright(r: PxRect, shape: RegionShape) -> Self {
        let (w, h) = (r.w as f32, r.h as f32);
        Self {
            centre: [r.x as f32 + w / 2.0, r.y as f32 + h / 2.0],
            size: [w, h],
            angle: 0.0,
            shape,
        }
    }

    pub fn turned(&self) -> bool {
        self.angle != 0.0
    }

    /// The box around the region (not clipped to the image).
    pub fn bounds(&self) -> Option<Rect> {
        let ([cx, cy], [w, h]) = (self.centre, self.size);
        let r = Rect::from_xywh(cx - w / 2.0, cy - h / 2.0, w, h)?;
        if !self.turned() {
            return Some(r);
        }
        points_bounds(&rotated_corners(r, self.angle), 1.0)
    }

    /// The middle of the pixel (x, y) from the region's middle, in the region's own
    /// (turned back) directions. The closure keeps the sine and cosine.
    fn local(&self) -> impl Fn(usize, usize) -> [f32; 2] + use<> {
        let [cx, cy] = self.centre;
        let ax = rotate_vec([1.0, 0.0], self.angle);
        let ay = rotate_vec([0.0, 1.0], self.angle);
        move |x, y| {
            let d = [x as f32 + 0.5 - cx, y as f32 + 0.5 - cy];
            [d[0] * ax[0] + d[1] * ax[1], d[0] * ay[0] + d[1] * ay[1]]
        }
    }

    /// How much of a pixel lies inside the region: 1 inside, 0 outside, a ramp about one
    /// pixel wide at the border (so the edge is not jagged).
    pub fn coverage(&self) -> impl Fn(usize, usize) -> f32 + use<> {
        let local = self.local();
        let (a, b) = (self.size[0] / 2.0, self.size[1] / 2.0);
        let (shape, turned) = (self.shape, self.turned());
        move |x, y| {
            let [dx, dy] = local(x, y);
            match shape {
                RegionShape::Rect if !turned => 1.0,
                RegionShape::Rect => {
                    let outside = (dx.abs() - a).max(dy.abs() - b);
                    (0.5 - outside).clamp(0.0, 1.0)
                }
                RegionShape::Ellipse => {
                    let f = ((dx / a).powi(2) + (dy / b).powi(2)).sqrt();
                    let grad = ((dx / (a * a)).powi(2) + (dy / (b * b)).powi(2)).sqrt();
                    if grad < 1e-6 {
                        return 1.0;
                    }
                    let signed = (f - 1.0) * f / grad;
                    (0.5 - signed).clamp(0.0, 1.0)
                }
            }
        }
    }

    /// Keeps the change inside the region: pixels of `area` outside it go back to `before`,
    /// the border pixels are mixed.
    pub fn restrict(&self, p: &mut Pixels, before: &Pixels, area: PxRect) {
        if self.shape == RegionShape::Rect && !self.turned() {
            return;
        }
        let coverage = self.coverage();
        for y in area.y..area.bottom() {
            for x in area.x..area.right() {
                let c = coverage(x, y);
                if c < 1.0 {
                    let i = y * p.width + x;
                    p.data[i] = mix_by(before.data[i], p.data[i], c);
                }
            }
        }
    }

    /// Pixelate in a turned region: the squares are turned with it. `area`: the part of the
    /// image to go through.
    pub fn pixelate_turned(&self, p: &mut Pixels, area: PxRect, block: usize) {
        let block = block.max(2) as f32;
        let [w, h] = self.size;
        let columns = (w / block).ceil().max(1.0) as usize;
        let rows = (h / block).ceil().max(1.0) as usize;
        let local = self.local();
        // A border pixel's middle may be just outside: it belongs to the nearest square.
        let square = |x: usize, y: usize| {
            let [dx, dy] = local(x, y);
            let at = |v: f32, n: usize| ((v / block).max(0.0) as usize).min(n - 1);
            at(dy + h / 2.0, rows) * columns + at(dx + w / 2.0, columns)
        };
        let frame = Region {
            shape: RegionShape::Rect,
            ..*self
        }
        .coverage();
        let coverage = self.coverage();
        let mut sums = vec![([0f64; 4], 0f64); columns * rows];
        for y in area.y..area.bottom() {
            for x in area.x..area.right() {
                if frame(x, y) > 0.0 {
                    let px = p.data[y * p.width + x];
                    let (sum, n) = &mut sums[square(x, y)];
                    let a = px[3] as f64;
                    for k in 0..3 {
                        sum[k] += px[k] as f64 * a;
                    }
                    sum[3] += a;
                    *n += 1.0;
                }
            }
        }
        let colours: Vec<[u8; 4]> = sums
            .into_iter()
            .map(|(sum, n)| average(sum, n.max(1.0)))
            .collect();
        for y in area.y..area.bottom() {
            for x in area.x..area.right() {
                let c = coverage(x, y);
                if c > 0.0 {
                    let i = y * p.width + x;
                    p.data[i] = mix_by(p.data[i], colours[square(x, y)], c);
                }
            }
        }
    }
}

/// `new` over `old` by the coverage `c`.
fn mix_by(old: [u8; 4], new: [u8; 4], c: f32) -> [u8; 4] {
    match (c * 255.0).round() as u8 {
        0 => old,
        k => mix(old, new, k),
    }
}

#[cfg(test)]
mod tests {
    use super::super::retouch::pixelate;
    use super::*;

    fn rect(x: usize, y: usize, w: usize, h: usize) -> PxRect {
        PxRect { x, y, w, h }
    }

    fn noise(w: usize, h: usize) -> Pixels {
        let data = (0..w * h)
            .map(|i| {
                let v = (i * 2654435761 % 251) as u8;
                [v, v.wrapping_mul(3), v.wrapping_mul(7), 255]
            })
            .collect();
        Pixels::new(w, h, data)
    }

    #[test]
    fn ellipse_coverage_is_one_inside_zero_outside_and_partial_at_the_border() {
        let r = rect(10, 10, 40, 20);
        let e = Region::upright(r, RegionShape::Ellipse).coverage();
        assert_eq!(e(29, 19), 1.0, "centre");
        assert_eq!(e(10, 10), 0.0, "corner");
        assert_eq!(e(49, 29), 0.0, "corner");
        assert_eq!(
            Region::upright(r, RegionShape::Rect).coverage()(10, 10),
            1.0
        );
        // Along the middle row the ramp is a pixel or two wide at the left border.
        let ramp: Vec<f32> = (10..14).map(|x| e(x, 19)).collect();
        assert!(ramp.windows(2).all(|w| w[0] <= w[1]), "{ramp:?}");
        assert!(ramp.iter().any(|&c| c > 0.0 && c < 1.0), "{ramp:?}");
        assert_eq!(ramp[3], 1.0);
    }

    #[test]
    fn restrict_keeps_the_outside_of_the_ellipse() {
        let before = noise(32, 32);
        let r = rect(4, 4, 24, 24);
        let mut round = before.clone();
        pixelate(&mut round, r, 8);
        let flat = round.clone();
        Region::upright(r, RegionShape::Ellipse).restrict(&mut round, &before, r);
        // Corners of the box are the old pixels, the middle is pixelated.
        assert_eq!(round.data[4 * 32 + 4], before.data[4 * 32 + 4]);
        assert_eq!(round.data[16 * 32 + 16], flat.data[16 * 32 + 16]);
        // Nothing outside the box moved.
        assert_eq!(round.data[0], before.data[0]);
    }

    #[test]
    fn a_quarter_turn_swaps_the_sides() {
        // 40 x 10 around (30, 30), turned by 90 degrees: 10 x 40.
        for shape in [RegionShape::Rect, RegionShape::Ellipse] {
            let mut r = Region::upright(rect(10, 25, 40, 10), shape);
            assert_eq!(r.coverage()(13, 30), 1.0, "{shape:?}");
            r.angle = 90.0;
            let c = r.coverage();
            assert_eq!(c(13, 30), 0.0, "{shape:?}");
            assert_eq!(c(30, 13), 1.0, "{shape:?}");
        }
    }

    #[test]
    fn the_turn_is_clockwise_and_the_bounds_hold_it() {
        let mut r = Region::upright(rect(20, 45, 60, 10), RegionShape::Rect);
        r.angle = 45.0;
        let c = r.coverage();
        // Clockwise: the right end goes down.
        assert_eq!(c(68, 68), 1.0);
        assert_eq!(c(68, 32), 0.0);
        let b = r.bounds().unwrap();
        for y in 0..100 {
            for x in 0..100 {
                if c(x, y) > 0.0 {
                    let (x, y) = (x as f32, y as f32);
                    assert!(b.left() <= x && x + 1.0 <= b.right(), "{x} {y} {b:?}");
                    assert!(b.top() <= y && y + 1.0 <= b.bottom(), "{x} {y} {b:?}");
                }
            }
        }
    }

    #[test]
    fn turned_squares_are_flat_along_the_turned_direction() {
        let mut p = noise(100, 100);
        let before = p.clone();
        let mut r = Region::upright(rect(20, 30, 60, 40), RegionShape::Rect);
        r.angle = 30.0;
        r.pixelate_turned(&mut p, rect(0, 0, 100, 100), 20);
        // The squares are 20 wide from the left (-30) and from the top (-20): this one is
        // from (10, 0) to (30, 20).
        let at = |dx: f32, dy: f32| {
            let [x, y] = rotate_vec([dx, dy], 30.0);
            p.data[(50.0 + y) as usize * 100 + (50.0 + x) as usize]
        };
        let colour = at(20.0, 10.0);
        for (dx, dy) in [(12.0, 2.0), (28.0, 2.0), (12.0, 18.0), (28.0, 18.0)] {
            assert_eq!(at(dx, dy), colour, "{dx} {dy}");
        }
        assert_ne!(at(0.0, 10.0), colour, "the next square");
        // Outside the turned frame, but inside the box around it: untouched.
        assert_eq!(p.data[20 * 100 + 20], before.data[20 * 100 + 20]);
        // No original pixel is left inside.
        let c = r.coverage();
        let inside = (0..100 * 100).filter(|i| c(i % 100, i / 100) == 1.0);
        let kept = inside.filter(|&i| p.data[i] == before.data[i]).count();
        assert!(kept < 20, "{kept}");
    }

    #[test]
    fn a_turned_region_over_the_edge_of_the_image_is_fine() {
        let mut p = noise(40, 40);
        let mut r = Region::upright(rect(0, 10, 40, 20), RegionShape::Rect);
        r.angle = 45.0;
        r.centre = [38.0, 38.0];
        r.pixelate_turned(&mut p, rect(10, 10, 30, 30), 7);
        assert_eq!(p.data[39 * 40 + 39][3], 255);
    }
}
