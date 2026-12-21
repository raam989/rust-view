//! Retouching inside a rectangle: pixelate, blur and spot healing. The image is straight
//! RGBA; colours are averaged weighted by alpha, so transparent pixels give no dark edges.

use super::pixels::{Pixels, PxRect, par_rows};

/// The shape of the area pixelate and blur act on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RegionShape {
    #[default]
    Rect,
    /// The ellipse inscribed in the rectangle.
    Ellipse,
}

/// How much of the pixel (x, y) lies inside the shape drawn in `r`: 1 inside, 0 outside,
/// a ramp about one pixel wide at the border (so the edge is not jagged).
pub fn coverage(shape: RegionShape, r: PxRect, x: usize, y: usize) -> f32 {
    if shape == RegionShape::Rect {
        return 1.0;
    }
    let (a, b) = (r.w as f32 / 2.0, r.h as f32 / 2.0);
    let dx = x as f32 + 0.5 - (r.x as f32 + a);
    let dy = y as f32 + 0.5 - (r.y as f32 + b);
    let f = ((dx / a).powi(2) + (dy / b).powi(2)).sqrt();
    let grad = ((dx / (a * a)).powi(2) + (dy / (b * b)).powi(2)).sqrt();
    if grad < 1e-6 {
        return 1.0;
    }
    let signed = (f - 1.0) * f / grad;
    (0.5 - signed).clamp(0.0, 1.0)
}

/// Keeps the change inside the shape: pixels of `r` outside it go back to `before`, the
/// border pixels are mixed. A rectangle keeps everything.
pub fn restrict(p: &mut Pixels, before: &Pixels, r: PxRect, shape: RegionShape) {
    if shape == RegionShape::Rect {
        return;
    }
    for y in r.y..r.bottom() {
        for x in r.x..r.right() {
            let c = coverage(shape, r, x, y);
            if c >= 1.0 {
                continue;
            }
            let i = y * p.width + x;
            p.data[i] = if c <= 0.0 {
                before.data[i]
            } else {
                let (new, old) = (to_px(p.data[i]), to_px(before.data[i]));
                from_px(std::array::from_fn(|k| old[k] + (new[k] - old[k]) * c))
            };
        }
    }
}

/// Squares of `block` pixels, each filled with its average colour (from the rectangle's
/// top left corner, so the squares do not depend on the image edge).
pub fn pixelate(p: &mut Pixels, r: PxRect, block: usize) {
    let block = block.max(2);
    let width = p.width;
    for by in (r.y..r.bottom()).step_by(block) {
        let bh = block.min(r.bottom() - by);
        for bx in (r.x..r.right()).step_by(block) {
            let bw = block.min(r.right() - bx);
            let mut sum = [0f64; 4];
            for y in by..by + bh {
                for px in &p.data[y * width + bx..y * width + bx + bw] {
                    let a = px[3] as f64;
                    sum[0] += px[0] as f64 * a;
                    sum[1] += px[1] as f64 * a;
                    sum[2] += px[2] as f64 * a;
                    sum[3] += a;
                }
            }
            let avg = average(sum, (bw * bh) as f64);
            for y in by..by + bh {
                p.data[y * width + bx..y * width + bx + bw].fill(avg);
            }
        }
    }
}

/// Straight colour from alpha-weighted sums over `n` pixels.
fn average(sum: [f64; 4], n: f64) -> [u8; 4] {
    if sum[3] <= 0.0 {
        return [0, 0, 0, 0];
    }
    let c = |i: usize| (sum[i] / sum[3]).round().clamp(0.0, 255.0) as u8;
    [
        c(0),
        c(1),
        c(2),
        (sum[3] / n).round().clamp(0.0, 255.0) as u8,
    ]
}

/// Premultiplied float pixel.
pub(super) type Px = [f32; 4];

pub(super) fn to_px(c: [u8; 4]) -> Px {
    let a = c[3] as f32 / 255.0;
    [
        c[0] as f32 * a,
        c[1] as f32 * a,
        c[2] as f32 * a,
        c[3] as f32,
    ]
}

pub(super) fn from_px(p: Px) -> [u8; 4] {
    if p[3] <= 0.0 {
        return [0, 0, 0, 0];
    }
    let a = p[3] / 255.0;
    let c = |v: f32| (v / a).round().clamp(0.0, 255.0) as u8;
    [
        c(p[0]),
        c(p[1]),
        c(p[2]),
        p[3].round().clamp(0.0, 255.0) as u8,
    ]
}

/// Blurs the rectangle (about a Gaussian of `radius` pixels: three box passes). Pixels
/// just outside it are read, so the edge of the rectangle has no hard border.
pub fn blur(p: &mut Pixels, r: PxRect, radius: usize) {
    let radius = radius.max(1);
    let box_r = (radius as f32 / 1.7).round().max(1.0) as usize;
    let pad = box_r * 3;
    let x0 = r.x.saturating_sub(pad);
    let y0 = r.y.saturating_sub(pad);
    let x1 = (r.right() + pad).min(p.width);
    let y1 = (r.bottom() + pad).min(p.height);
    let (w, h) = (x1 - x0, y1 - y0);
    let mut buf: Vec<Px> = Vec::with_capacity(w * h);
    for y in y0..y1 {
        buf.extend(
            p.data[y * p.width + x0..y * p.width + x1]
                .iter()
                .map(|&c| to_px(c)),
        );
    }
    for _ in 0..3 {
        box_rows(&mut buf, w, box_r);
    }
    let mut t = transpose(&buf, w, h);
    for _ in 0..3 {
        box_rows(&mut t, h, box_r);
    }
    let buf = transpose(&t, h, w);
    for y in r.y..r.bottom() {
        for x in r.x..r.right() {
            p.data[y * p.width + x] = from_px(buf[(y - y0) * w + (x - x0)]);
        }
    }
}

/// Box filter of radius `r` along every row (edges repeat the last pixel).
pub(super) fn box_rows(buf: &mut [Px], width: usize, r: usize) {
    par_rows(buf, width, |_, rows| {
        let mut line = vec![[0f32; 4]; width];
        for row in rows.chunks_mut(width) {
            let n = (2 * r + 1) as f32;
            let at = |i: isize| row[i.clamp(0, width as isize - 1) as usize];
            let mut sum = [0f32; 4];
            for i in -(r as isize)..=(r as isize) {
                let v = at(i);
                for c in 0..4 {
                    sum[c] += v[c];
                }
            }
            for (x, out) in line.iter_mut().enumerate() {
                *out = sum.map(|s| s / n);
                let add = at(x as isize + r as isize + 1);
                let sub = at(x as isize - r as isize);
                for c in 0..4 {
                    sum[c] += add[c] - sub[c];
                }
            }
            row.copy_from_slice(&line);
        }
    });
}

pub(super) fn transpose(buf: &[Px], w: usize, h: usize) -> Vec<Px> {
    let mut out = vec![[0f32; 4]; w * h];
    // Output row x = input column x; the rows are shared out between the threads.
    par_rows(&mut out, h, |first, rows| {
        for (i, row) in rows.chunks_mut(h).enumerate() {
            let x = first + i;
            for (y, v) in row.iter_mut().enumerate() {
                *v = buf[y * w + x];
            }
        }
    });
    out
}

/// Fills the painted spot (`mask` over `r`, 0..255 coverage) from the pixels around it.
pub fn heal(p: &mut Pixels, r: PxRect, mask: &[u8]) {
    let (w, h) = (r.w, r.h);
    let at = |x: usize, y: usize| (r.y + y) * p.width + r.x + x;
    let mut value: Vec<Px> = (0..w * h)
        .map(|i| to_px(p.data[at(i % w, i / w)]))
        .collect();
    // Layer 0: known pixels; then the distance (in steps) from the known area.
    const UNKNOWN: u32 = u32::MAX;
    let mut layer: Vec<u32> = mask
        .iter()
        .map(|&m| if m == 0 { 0 } else { UNKNOWN })
        .collect();
    if !layer.contains(&0) {
        return; // nothing known around it
    }
    let neighbours = |i: usize| {
        let (x, y) = ((i % w) as isize, (i / w) as isize);
        [
            (-1, 0),
            (1, 0),
            (0, -1),
            (0, 1),
            (-1, -1),
            (1, -1),
            (-1, 1),
            (1, 1),
        ]
        .into_iter()
        .filter_map(move |(dx, dy)| {
            let (nx, ny) = (x + dx, y + dy);
            (nx >= 0 && ny >= 0 && (nx as usize) < w && (ny as usize) < h).then(|| {
                (
                    ny as usize * w + nx as usize,
                    if dx != 0 && dy != 0 { 0.7 } else { 1.0 },
                )
            })
        })
    };
    let mut front: Vec<usize> = (0..w * h)
        .filter(|&i| layer[i] == UNKNOWN && neighbours(i).any(|(n, _)| layer[n] == 0))
        .collect();
    let mut order = Vec::new();
    let mut step = 1;
    while !front.is_empty() {
        for &i in &front {
            layer[i] = step;
        }
        for &i in &front {
            let mut sum = [0f32; 4];
            let mut weight = 0.0;
            for (n, k) in neighbours(i) {
                if layer[n] < step {
                    for c in 0..4 {
                        sum[c] += value[n][c] * k;
                    }
                    weight += k;
                }
            }
            if weight > 0.0 {
                value[i] = sum.map(|s| s / weight);
            }
        }
        order.extend_from_slice(&front);
        let mut next: Vec<usize> = front
            .iter()
            .flat_map(|&i| neighbours(i).map(|(n, _)| n))
            .filter(|&n| layer[n] == UNKNOWN)
            .collect();
        next.sort_unstable();
        next.dedup();
        front = next;
        step += 1;
    }
    // Smoothing: each filled pixel moves towards the average of its neighbours.
    for _ in 0..24 {
        for &i in &order {
            let mut sum = [0f32; 4];
            let mut weight = 0.0;
            for (n, k) in neighbours(i) {
                for c in 0..4 {
                    sum[c] += value[n][c] * k;
                }
                weight += k;
            }
            value[i] = sum.map(|s| s / weight);
        }
    }
    for &i in &order {
        let old = p.data[at(i % w, i / w)];
        p.data[at(i % w, i / w)] = super::paint::mix(old, from_px(value[i]), mask[i]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: usize, y: usize, w: usize, h: usize) -> PxRect {
        PxRect { x, y, w, h }
    }

    #[test]
    fn ellipse_coverage_is_one_inside_zero_outside_and_partial_at_the_border() {
        let r = rect(10, 10, 40, 20);
        let e = RegionShape::Ellipse;
        assert_eq!(coverage(e, r, 29, 19), 1.0, "centre");
        assert_eq!(coverage(e, r, 10, 10), 0.0, "corner");
        assert_eq!(coverage(e, r, 49, 29), 0.0, "corner");
        assert_eq!(coverage(RegionShape::Rect, r, 10, 10), 1.0);
        // Along the middle row the ramp is a pixel or two wide at the left border.
        let ramp: Vec<f32> = (10..14).map(|x| coverage(e, r, x, 19)).collect();
        assert!(ramp.windows(2).all(|w| w[0] <= w[1]), "{ramp:?}");
        assert!(ramp.iter().any(|&c| c > 0.0 && c < 1.0), "{ramp:?}");
        assert_eq!(ramp[3], 1.0);
    }

    #[test]
    fn restrict_keeps_the_outside_of_the_ellipse() {
        let data = (0..32 * 32)
            .map(|i| [(i % 251) as u8, (i % 13 * 19) as u8, 0, 255])
            .collect();
        let before = Pixels::new(32, 32, data);
        let r = rect(4, 4, 24, 24);
        let mut round = before.clone();
        pixelate(&mut round, r, 8);
        let flat = round.clone();
        restrict(&mut round, &before, r, RegionShape::Ellipse);
        // Corners of the box are the old pixels, the middle is pixelated.
        assert_eq!(round.data[4 * 32 + 4], before.data[4 * 32 + 4]);
        assert_eq!(round.data[16 * 32 + 16], flat.data[16 * 32 + 16]);
        // Nothing outside the box moved.
        assert_eq!(round.data[0], before.data[0]);
    }

    #[test]
    fn pixelate_makes_flat_blocks_inside_only() {
        let data = (0..16 * 16)
            .map(|i| [(i * 7 % 256) as u8, 0, 0, 255])
            .collect();
        let mut p = Pixels::new(16, 16, data);
        let before = p.clone();
        pixelate(&mut p, rect(4, 4, 8, 8), 4);
        assert_eq!(p.data[4 * 16 + 4], p.data[7 * 16 + 7]);
        assert_eq!(p.data[0], before.data[0], "outside unchanged");
        assert_eq!(p.data[12 * 16 + 12], before.data[12 * 16 + 12]);
    }

    #[test]
    fn blur_smooths_an_edge_and_keeps_flat_areas() {
        let data = (0..40 * 10)
            .map(|i| {
                if i % 40 < 20 {
                    [0, 0, 0, 255]
                } else {
                    [255, 255, 255, 255]
                }
            })
            .collect();
        let mut p = Pixels::new(40, 10, data);
        blur(&mut p, rect(0, 0, 40, 10), 4);
        let mid = p.data[5 * 40 + 20][0];
        assert!(mid > 60 && mid < 200, "edge softened: {mid}");
        assert_eq!(p.data[5 * 40 + 2][0], 0, "far from the edge stays black");
        assert_eq!(p.data[5 * 40 + 38][3], 255);
    }

    #[test]
    fn heal_fills_a_spot_with_the_surroundings() {
        let mut p = Pixels::new(30, 30, vec![[100, 150, 200, 255]; 900]);
        for y in 12..18 {
            for x in 12..18 {
                p.data[y * 30 + x] = [0, 0, 0, 255]; // the spot
            }
        }
        let r = rect(8, 8, 14, 14);
        let mask: Vec<u8> = (0..14 * 14)
            .map(|i| {
                let (x, y) = (8 + i % 14, 8 + i / 14);
                if (11..19).contains(&x) && (11..19).contains(&y) {
                    255
                } else {
                    0
                }
            })
            .collect();
        heal(&mut p, r, &mask);
        assert_eq!(p.data[15 * 30 + 15], [100, 150, 200, 255]);
    }
}
