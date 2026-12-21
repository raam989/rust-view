//! Colour effects: brightness / contrast / gamma / saturation, grayscale, sepia, negative,
//! auto levels. Alpha is never touched.

use super::super::pixels::{Pixels, par_rows};

/// Rec.709 luma of a pixel (integer weights, rounded).
pub(super) fn luma(r: u8, g: u8, b: u8) -> u8 {
    ((2126 * r as u32 + 7152 * g as u32 + 722 * b as u32 + 5000) / 10000) as u8
}

/// Applies `f` to the colour of every pixel (alpha kept), on several threads.
fn map_colors(p: &Pixels, f: impl Fn([u8; 3]) -> [u8; 3] + Sync) -> Pixels {
    let mut data = p.data.clone();
    par_rows(&mut data, p.width, |_, rows| {
        for px in rows {
            let [r, g, b] = f([px[0], px[1], px[2]]);
            *px = [r, g, b, px[3]];
        }
    });
    Pixels::new(p.width, p.height, data)
}

/// Applies one 256-entry table per colour channel.
fn map_with_luts(p: &Pixels, luts: &[[u8; 256]; 3]) -> Pixels {
    map_colors(p, |[r, g, b]| {
        [
            luts[0][r as usize],
            luts[1][g as usize],
            luts[2][b as usize],
        ]
    })
}

pub fn grayscale(p: &Pixels) -> Pixels {
    map_colors(p, |[r, g, b]| {
        let y = luma(r, g, b);
        [y, y, y]
    })
}

/// Grayscale, then the classic sepia matrix. Applied to a gray (y, y, y) the matrix is
/// just a factor per channel, so three tables do it.
pub fn sepia(p: &Pixels) -> Pixels {
    const FACTORS: [f32; 3] = [
        0.393 + 0.769 + 0.189,
        0.349 + 0.686 + 0.168,
        0.272 + 0.534 + 0.131,
    ];
    let mut luts = [[0u8; 256]; 3];
    for (lut, k) in luts.iter_mut().zip(FACTORS) {
        for (y, v) in lut.iter_mut().enumerate() {
            *v = (y as f32 * k).round().clamp(0.0, 255.0) as u8;
        }
    }
    map_colors(p, |[r, g, b]| {
        let y = luma(r, g, b) as usize;
        [luts[0][y], luts[1][y], luts[2][y]]
    })
}

pub fn negative(p: &Pixels) -> Pixels {
    map_colors(p, |[r, g, b]| [255 - r, 255 - g, 255 - b])
}

/// Brightness, contrast, gamma (one table per channel, the same for all) and saturation.
pub fn adjust(p: &Pixels, brightness: i32, contrast: i32, gamma: f32, saturation: i32) -> Pixels {
    let lut = adjust_lut(brightness, contrast, gamma);
    if saturation == 0 {
        return map_with_luts(p, &[lut; 3]);
    }
    // Fixed point (x256) saturation factor: 0 = gray, 256 = unchanged, 512 = double.
    let s = ((1.0 + saturation.clamp(-100, 100) as f32 / 100.0) * 256.0).round() as i32;
    map_colors(p, |[r, g, b]| {
        let (r, g, b) = (
            lut[r as usize] as i32,
            lut[g as usize] as i32,
            lut[b as usize] as i32,
        );
        let y = (2126 * r + 7152 * g + 722 * b + 5000) / 10000;
        let mix = |c: i32| {
            (y + (((c - y) * s + if c >= y { 128 } else { -128 }) / 256)).clamp(0, 255) as u8
        };
        [mix(r), mix(g), mix(b)]
    })
}

fn adjust_lut(brightness: i32, contrast: i32, gamma: f32) -> [u8; 256] {
    let add = brightness.clamp(-100, 100) as f32 / 100.0 * 0.5;
    let c = contrast.clamp(-100, 100) as f32 / 100.0;
    // -100 flattens everything to mid gray, +100 gives 4x steeper.
    let factor = if c >= 0.0 { 1.0 + 3.0 * c } else { 1.0 + c };
    let inv_gamma = 1.0 / gamma.clamp(0.1, 5.0);
    std::array::from_fn(|v| {
        let x = (v as f32 / 255.0 + add).clamp(0.0, 1.0);
        let x = ((x - 0.5) * factor + 0.5).clamp(0.0, 1.0);
        (x.powf(inv_gamma) * 255.0).round().clamp(0.0, 255.0) as u8
    })
}

/// Share of the pixels cut off at each end of a channel's histogram.
const CLIP: f64 = 0.001;

/// Per channel: the stretch that maps the range left after clipping 0.1% at both ends to
/// 0..255. A channel with no usable range stays as it is.
pub fn auto_levels(p: &Pixels) -> Pixels {
    let hist = histograms(p);
    let mut luts = [[0u8; 256]; 3];
    for (c, lut) in luts.iter_mut().enumerate() {
        *lut = levels_lut(&hist[c]);
    }
    map_with_luts(p, &luts)
}

fn histograms(p: &Pixels) -> [[u64; 256]; 3] {
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    let band = p.data.len().div_ceil(threads).max(1);
    let mut total = [[0u64; 256]; 3];
    std::thread::scope(|s| {
        let handles: Vec<_> = p
            .data
            .chunks(band)
            .map(|chunk| {
                s.spawn(move || {
                    let mut h = [[0u32; 256]; 3];
                    for px in chunk {
                        for c in 0..3 {
                            h[c][px[c] as usize] += 1;
                        }
                    }
                    h
                })
            })
            .collect();
        for h in handles {
            let h = h.join().expect("histogram thread");
            for c in 0..3 {
                for v in 0..256 {
                    total[c][v] += h[c][v] as u64;
                }
            }
        }
    });
    total
}

fn levels_lut(hist: &[u64; 256]) -> [u8; 256] {
    let identity: [u8; 256] = std::array::from_fn(|i| i as u8);
    let all: u64 = hist.iter().sum();
    let cut = (all as f64 * CLIP) as u64;
    let mut acc = 0;
    let mut low = 0;
    for (v, &n) in hist.iter().enumerate() {
        acc += n;
        if acc > cut {
            low = v;
            break;
        }
    }
    acc = 0;
    let mut high = 255;
    for (v, &n) in hist.iter().enumerate().rev() {
        acc += n;
        if acc > cut {
            high = v;
            break;
        }
    }
    if high <= low {
        return identity;
    }
    let scale = 255.0 / (high - low) as f32;
    std::array::from_fn(|v| ((v as f32 - low as f32) * scale).round().clamp(0.0, 255.0) as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn img(colors: &[[u8; 4]]) -> Pixels {
        Pixels::new(colors.len(), 1, colors.to_vec())
    }

    #[test]
    fn grayscale_known_values_and_alpha() {
        let p = img(&[
            [255, 0, 0, 200],
            [0, 255, 0, 255],
            [0, 0, 255, 10],
            [9, 9, 9, 0],
        ]);
        let g = grayscale(&p);
        assert_eq!(g.data[0], [54, 54, 54, 200]);
        assert_eq!(g.data[1], [182, 182, 182, 255]);
        assert_eq!(g.data[2], [18, 18, 18, 10]);
        assert_eq!(g.data[3], [9, 9, 9, 0]);
        assert!(g.data.iter().all(|c| c[0] == c[1] && c[1] == c[2]));
    }

    #[test]
    fn sepia_known_values() {
        let s = sepia(&img(&[[255, 255, 255, 77], [0, 0, 0, 255]]));
        assert_eq!(s.data[0], [255, 255, 239, 77]); // 255*1.351 clamps, 255*1.203 clamps, 255*0.937
        assert_eq!(s.data[1], [0, 0, 0, 255]);
        // Mid gray: warm (red > green > blue).
        let m = sepia(&img(&[[100, 100, 100, 255]])).data[0];
        assert!(m[0] > m[1] && m[1] > m[2], "{m:?}");
    }

    #[test]
    fn negative_inverts_and_twice_is_identity() {
        let p = img(&[[0, 10, 255, 33], [128, 129, 130, 0]]);
        let n = negative(&p);
        assert_eq!(n.data[0], [255, 245, 0, 33]);
        assert_eq!(negative(&n), p);
    }

    #[test]
    fn auto_levels_stretches_narrow_range() {
        // Values 100..=150 in every channel, evenly.
        let data: Vec<[u8; 4]> = (0..5100)
            .map(|i| {
                let v = 100 + (i % 51) as u8;
                [v, v, v, 255]
            })
            .collect();
        let out = auto_levels(&Pixels::new(5100, 1, data));
        let min = out.data.iter().map(|p| p[0]).min().unwrap();
        let max = out.data.iter().map(|p| p[0]).max().unwrap();
        assert_eq!((min, max), (0, 255));
        assert!(out.data.iter().all(|p| p[3] == 255));
    }

    #[test]
    fn auto_levels_ignores_outliers_and_flat_channels() {
        // 1 outlier in 5000 pixels is inside the 0.1% clip, so it does not block stretching.
        let mut data: Vec<[u8; 4]> = (0..5000)
            .map(|i| [100 + (i % 51) as u8, 77, 0, 255])
            .collect();
        data[0][0] = 0;
        let out = auto_levels(&Pixels::new(5000, 1, data));
        assert_eq!(out.data.iter().map(|p| p[0]).max().unwrap(), 255);
        // Flat channels stay.
        assert!(out.data.iter().all(|p| p[1] == 77 && p[2] == 0));
    }

    #[test]
    fn adjust_neutral_is_identity() {
        let data: Vec<[u8; 4]> = (0..2000)
            .map(|i| {
                [
                    (i % 256) as u8,
                    (i * 7 % 256) as u8,
                    (i * 13 % 256) as u8,
                    (i % 200) as u8,
                ]
            })
            .collect();
        let p = Pixels::new(2000, 1, data);
        assert_eq!(adjust(&p, 0, 0, 1.0, 0), p);
        assert!(
            super::super::Effect::Adjust {
                brightness: 0,
                contrast: 0,
                gamma: 1.0,
                saturation: 0
            }
            .is_neutral()
        );
    }

    #[test]
    fn adjust_brightness_gamma_contrast_directions() {
        let p = img(&[[100, 100, 100, 255]]);
        assert!(adjust(&p, 30, 0, 1.0, 0).data[0][0] > 100);
        assert!(adjust(&p, -30, 0, 1.0, 0).data[0][0] < 100);
        assert!(
            adjust(&p, 0, 0, 2.0, 0).data[0][0] > 100,
            "gamma > 1 brightens"
        );
        assert!(
            adjust(&p, 0, 50, 1.0, 0).data[0][0] < 100,
            "contrast darkens darks"
        );
        let light = img(&[[200, 200, 200, 255]]);
        assert!(adjust(&light, 0, 50, 1.0, 0).data[0][0] > 200);
        // Alpha untouched.
        assert_eq!(
            adjust(&img(&[[10, 20, 30, 77]]), 50, 20, 1.5, 30).data[0][3],
            77
        );
    }

    #[test]
    fn adjust_saturation_minus_100_is_gray_and_plus_boosts() {
        let p = img(&[[200, 100, 50, 255], [10, 200, 90, 255]]);
        let g = adjust(&p, 0, 0, 1.0, -100);
        assert!(g.data.iter().all(|c| c[0] == c[1] && c[1] == c[2]));
        let more = adjust(&p, 0, 0, 1.0, 50);
        let spread = |c: [u8; 4]| c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2]);
        assert!(spread(more.data[0]) > spread(p.data[0]));
        // A gray pixel stays gray.
        let gray = adjust(&img(&[[90, 90, 90, 255]]), 0, 0, 1.0, 100);
        assert_eq!(gray.data[0], [90, 90, 90, 255]);
    }
}
