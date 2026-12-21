//! Neighbourhood filters: blur and sharpen (unsharp mask). Alpha is never changed; the
//! colours are averaged weighted by alpha (premultiplied float), so transparent pixels
//! leave no dark or light fringe.

use super::super::pixels::{Pixels, par_rows};
use super::super::retouch::{Px, box_rows, from_px, to_px, transpose};

/// Box widths (as radii) of three passes that together approximate a Gaussian of `sigma`.
fn box_radii(sigma: f32) -> [usize; 3] {
    let n = 3.0f32;
    let s2 = sigma.max(0.1).powi(2);
    let ideal = (12.0 * s2 / n + 1.0).sqrt();
    let mut wl = ideal.floor() as i32;
    if wl % 2 == 0 {
        wl -= 1;
    }
    let wl = wl.max(1);
    let wu = wl + 2;
    let wlf = wl as f32;
    let m = ((12.0 * s2 - n * wlf * wlf - 4.0 * n * wlf - 3.0 * n) / (-4.0 * wlf - 4.0)).round();
    let radius = |i: f32| ((if i < m { wl } else { wu }) as usize - 1) / 2;
    let r = [radius(0.0), radius(1.0), radius(2.0)];
    if r == [0, 0, 0] {
        [0, 1, 0] // a very small sigma still softens a little
    } else {
        r
    }
}

/// Blurs the whole image into premultiplied float pixels.
fn blur_px(p: &Pixels, sigma: f32) -> Vec<Px> {
    let (w, h) = (p.width, p.height);
    let mut buf: Vec<Px> = Vec::with_capacity(w * h);
    buf.extend(p.data.iter().map(|&c| to_px(c)));
    let radii = box_radii(sigma);
    for r in radii.into_iter().filter(|&r| r > 0) {
        box_rows(&mut buf, w, r);
    }
    let mut t = transpose(&buf, w, h);
    drop(buf);
    for r in radii.into_iter().filter(|&r| r > 0) {
        box_rows(&mut t, h, r);
    }
    transpose(&t, h, w)
}

/// Gaussian-like blur of `radius` (sigma, pixels).
pub fn blur(p: &Pixels, radius: f32) -> Pixels {
    let buf = blur_px(p, radius);
    let mut data = vec![[0u8; 4]; buf.len()];
    par_rows(&mut data, p.width, |first, rows| {
        for (i, px) in rows.iter_mut().enumerate() {
            *px = from_px(buf[first * p.width + i]);
        }
    });
    Pixels::new(p.width, p.height, data)
}

/// Unsharp mask: `out = in + amount * (in - blurred)`; `amount` in percent.
pub fn sharpen(p: &Pixels, amount: u32, radius: f32) -> Pixels {
    if amount == 0 {
        return p.clone();
    }
    let k = amount as f32 / 100.0;
    let blurred = blur_px(p, radius);
    let mut data = p.data.clone();
    par_rows(&mut data, p.width, |first, rows| {
        for (i, px) in rows.iter_mut().enumerate() {
            let b = blurred[first * p.width + i];
            if b[3] <= 0.0 || px[3] == 0 {
                continue;
            }
            let a = b[3] / 255.0;
            for c in 0..3 {
                let blur = b[c] / a; // back to a straight colour
                let v = px[c] as f32;
                px[c] = (v + k * (v - blur)).round().clamp(0.0, 255.0) as u8;
            }
        }
    });
    Pixels::new(p.width, p.height, data)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat(w: usize, h: usize, c: [u8; 4]) -> Pixels {
        Pixels::new(w, h, vec![c; w * h])
    }

    /// Left half dark, right half light.
    fn edge(w: usize, h: usize) -> Pixels {
        let data = (0..w * h)
            .map(|i| {
                if i % w < w / 2 {
                    [60, 60, 60, 255]
                } else {
                    [190, 190, 190, 255]
                }
            })
            .collect();
        Pixels::new(w, h, data)
    }

    #[test]
    fn blur_and_sharpen_of_flat_colour_change_nothing() {
        for c in [[120, 80, 200, 255], [120, 80, 200, 128], [0, 0, 0, 0]] {
            let p = flat(40, 30, c);
            assert_eq!(blur(&p, 3.0), p, "blur {c:?}");
            assert_eq!(sharpen(&p, 200, 2.0), p, "sharpen {c:?}");
        }
    }

    #[test]
    fn blur_softens_an_edge_and_keeps_opaque_alpha() {
        let p = edge(40, 10);
        let b = blur(&p, 3.0);
        // Next to the edge the values move toward each other.
        assert!(b.data[19][0] > 60 && b.data[20][0] < 190);
        assert!(b.data[19][0] < b.data[20][0]);
        // Far from the edge nothing changed much.
        assert!(b.data[2][0].abs_diff(60) <= 1);
        assert!(b.data.iter().all(|c| c[3] == 255));
    }

    #[test]
    fn blur_ignores_transparent_neighbours_colour() {
        // Opaque red next to fully transparent black: the red stays red.
        let data: Vec<[u8; 4]> = (0..20)
            .map(|i| {
                if i < 10 {
                    [255, 0, 0, 255]
                } else {
                    [0, 0, 0, 0]
                }
            })
            .collect();
        let b = blur(&Pixels::new(20, 1, data), 2.0);
        assert!(b.data[10][3] > 0 && b.data[10][3] < 255);
        assert!(
            b.data[10][0] >= 250 && b.data[10][1] <= 2,
            "{:?}",
            b.data[10]
        );
    }

    #[test]
    fn sharpen_raises_edge_contrast_and_keeps_opaque_alpha() {
        let p = edge(40, 10);
        let s = sharpen(&p, 150, 2.0);
        assert!(
            s.data[19][0] < 60,
            "dark side gets darker: {}",
            s.data[19][0]
        );
        assert!(
            s.data[20][0] > 190,
            "light side gets lighter: {}",
            s.data[20][0]
        );
        assert!(s.data.iter().all(|c| c[3] == 255));
        assert_eq!(sharpen(&p, 0, 2.0), p);
    }

    #[test]
    fn fractional_radii_give_a_gradual_blur() {
        let p = edge(60, 4);
        let spread = |r: f32| {
            let b = blur(&p, r);
            b.data[30][0] as i32 - b.data[29][0] as i32
        };
        assert!(spread(0.5) > spread(1.5) && spread(1.5) > spread(4.0));
    }
}
