//! Colour depth reduction: a palette of N colours (median cut), nearest-colour mapping and
//! optional Floyd-Steinberg dithering. 2 colours = black and white. Alpha is never touched;
//! fully transparent pixels are skipped.

use std::sync::Mutex;

use super::super::pixels::{Pixels, par_rows};
use super::color::luma;

/// At most this many pixels are looked at when building the palette.
const MAX_SAMPLES: usize = 1_000_000;
/// Rows per dithering band (bands are independent, so they can run in parallel).
const BAND_ROWS: usize = 64;

pub fn color_depth(p: &Pixels, colors: u16, dither: bool) -> Pixels {
    if colors <= 2 {
        return black_and_white(p, dither);
    }
    let palette = Palette::new(median_cut(p, colors as usize));
    let mut data = p.data.clone();
    if dither {
        bands(&mut data, p.width, |first, rows| {
            dither_rgb(rows, first, p.width, &palette)
        });
    } else {
        par_rows(&mut data, p.width, |_, rows| {
            for px in rows {
                if px[3] != 0 {
                    let [r, g, b] = palette.colors[palette.nearest([px[0], px[1], px[2]]) as usize];
                    *px = [r, g, b, px[3]];
                }
            }
        });
    }
    Pixels::new(p.width, p.height, data)
}

// ---------------------------------------------------------------------------
// Black and white
// ---------------------------------------------------------------------------

fn black_and_white(p: &Pixels, dither: bool) -> Pixels {
    let mut data = p.data.clone();
    if dither {
        bands(&mut data, p.width, |first, rows| {
            dither_bw(rows, first, p.width)
        });
    } else {
        par_rows(&mut data, p.width, |_, rows| {
            for px in rows {
                if px[3] != 0 {
                    let v = if luma(px[0], px[1], px[2]) >= 128 {
                        255
                    } else {
                        0
                    };
                    *px = [v, v, v, px[3]];
                }
            }
        });
    }
    Pixels::new(p.width, p.height, data)
}

/// Floyd-Steinberg on the luma of one band.
fn dither_bw(rows: &mut [[u8; 4]], first_row: usize, width: usize) {
    diffuse::<1>(
        rows,
        first_row,
        width,
        |px| [luma(px[0], px[1], px[2]) as f32],
        |v, px| {
            let out = if v[0] >= 128.0 { 255 } else { 0 };
            ([out as f32], [out, out, out, px[3]])
        },
    );
}

// ---------------------------------------------------------------------------
// Palette
// ---------------------------------------------------------------------------

/// A palette with a fast nearest-colour lookup.
struct Palette {
    colors: Vec<[u8; 3]>,
    /// Nearest palette index for every 5-bit-per-channel cell.
    cells: Vec<u8>,
    /// Exact colour -> index (open addressing, key + 1 so 0 means empty).
    exact: Vec<(u32, u8)>,
}

const EXACT_SLOTS: usize = 1024;

fn key(c: [u8; 3]) -> u32 {
    (c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32
}

fn slot(k: u32) -> usize {
    (k.wrapping_mul(2654435761) >> 22) as usize & (EXACT_SLOTS - 1)
}

fn dist(a: [i32; 3], b: [u8; 3]) -> i32 {
    let d = [a[0] - b[0] as i32, a[1] - b[1] as i32, a[2] - b[2] as i32];
    d[0] * d[0] + d[1] * d[1] + d[2] * d[2]
}

impl Palette {
    fn new(colors: Vec<[u8; 3]>) -> Self {
        let mut cells = vec![0u8; 32 * 32 * 32];
        for (i, cell) in cells.iter_mut().enumerate() {
            let c = [
                ((i >> 10) * 8 + 4) as i32,
                (((i >> 5) & 31) * 8 + 4) as i32,
                ((i & 31) * 8 + 4) as i32,
            ];
            let mut best = (i32::MAX, 0);
            for (n, &p) in colors.iter().enumerate() {
                let d = dist(c, p);
                if d < best.0 {
                    best = (d, n);
                }
            }
            *cell = best.1 as u8;
        }
        let mut exact = vec![(0u32, 0u8); EXACT_SLOTS];
        for (n, &c) in colors.iter().enumerate().rev() {
            let k = key(c) + 1;
            let mut s = slot(k);
            while exact[s].0 != 0 && exact[s].0 != k {
                s = (s + 1) & (EXACT_SLOTS - 1);
            }
            exact[s] = (k, n as u8);
        }
        Self {
            colors,
            cells,
            exact,
        }
    }

    /// Index of the (about) nearest palette colour; exact if the colour is in the palette.
    fn nearest(&self, c: [u8; 3]) -> u8 {
        let k = key(c) + 1;
        let mut s = slot(k);
        loop {
            let (ek, idx) = self.exact[s];
            if ek == k {
                return idx;
            }
            if ek == 0 {
                break;
            }
            s = (s + 1) & (EXACT_SLOTS - 1);
        }
        let cell = (c[0] as usize >> 3) << 10 | (c[1] as usize >> 3) << 5 | (c[2] as usize >> 3);
        self.cells[cell]
    }
}

/// A distinct colour with the number of samples that had it.
type Counted = ([u8; 3], u32);

/// The median cut palette of the (sampled) opaque pixels.
fn median_cut(p: &Pixels, n: usize) -> Vec<[u8; 3]> {
    let stride = p.data.len().div_ceil(MAX_SAMPLES).max(1);
    let mut keys: Vec<u32> = p
        .data
        .iter()
        .step_by(stride)
        .filter(|px| px[3] != 0)
        .map(|px| key([px[0], px[1], px[2]]))
        .collect();
    if keys.is_empty() {
        return vec![[0, 0, 0]];
    }
    keys.sort_unstable();
    let mut items: Vec<Counted> = Vec::new();
    for k in keys {
        let c = [(k >> 16) as u8, (k >> 8) as u8, k as u8];
        match items.last_mut() {
            Some((last, count)) if *last == c => *count += 1,
            _ => items.push((c, 1)),
        }
    }
    // Boxes as ranges of `items`.
    let mut boxes = vec![(0usize, items.len())];
    while boxes.len() < n {
        // The box with the widest channel range (first one on ties: deterministic).
        let mut best: Option<(usize, u8, usize)> = None; // (box, range, channel)
        for (bi, &(s, e)) in boxes.iter().enumerate() {
            if e - s < 2 {
                continue;
            }
            let (range, ch) = widest(&items[s..e]);
            if range > 0 && best.is_none_or(|b| range > b.1) {
                best = Some((bi, range, ch));
            }
        }
        let Some((bi, _, ch)) = best else { break };
        let (s, e) = boxes[bi];
        let part = &mut items[s..e];
        part.sort_unstable_by_key(|(c, _)| (c[ch], key(*c)));
        let total: u64 = part.iter().map(|(_, n)| *n as u64).sum();
        let (mut acc, mut cut) = (0u64, 1);
        for (i, (_, count)) in part.iter().enumerate() {
            acc += *count as u64;
            if acc * 2 >= total {
                cut = i + 1;
                break;
            }
        }
        let cut = cut.clamp(1, part.len() - 1);
        boxes[bi] = (s, s + cut);
        boxes.push((s + cut, e));
    }
    boxes
        .iter()
        .map(|&(s, e)| {
            let (mut sum, mut total) = ([0u64; 3], 0u64);
            for &(c, n) in &items[s..e] {
                for i in 0..3 {
                    sum[i] += c[i] as u64 * n as u64;
                }
                total += n as u64;
            }
            [0, 1, 2].map(|i| ((sum[i] + total / 2) / total) as u8)
        })
        .collect()
}

/// (range, channel) of the channel in which the colours spread the most.
fn widest(items: &[Counted]) -> (u8, usize) {
    let mut lo = [255u8; 3];
    let mut hi = [0u8; 3];
    for (c, _) in items {
        for i in 0..3 {
            lo[i] = lo[i].min(c[i]);
            hi[i] = hi[i].max(c[i]);
        }
    }
    (0..3)
        .map(|i| (hi[i] - lo[i], i))
        .fold((0, 0), |a, b| if b.0 > a.0 { b } else { a })
}

// ---------------------------------------------------------------------------
// Dithering
// ---------------------------------------------------------------------------

/// Rows before a band that are dithered first (and thrown away), so the error state at the
/// band's first row is realistic and the bands join without a seam.
const WARM_UP_ROWS: usize = 16;

/// Runs `f(first_row, rows)` for every band of `BAND_ROWS` rows, on several threads. `rows` is
/// a scratch copy of the original rows starting `WARM_UP_ROWS` above the band (`first_row` is
/// the absolute index of its first row, so the serpentine direction agrees between bands);
/// only the band's own rows are copied back. The bands do not depend on the thread count, so
/// the result is the same everywhere.
fn bands(data: &mut [[u8; 4]], width: usize, f: impl Fn(usize, &mut [[u8; 4]]) + Sync) {
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    let source = data.to_vec();
    let work = Mutex::new(data.chunks_mut(BAND_ROWS * width).enumerate());
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                loop {
                    let job = work.lock().expect("band queue").next();
                    let Some((i, chunk)) = job else { break };
                    let first = i * BAND_ROWS;
                    let warm = WARM_UP_ROWS.min(first);
                    let from = (first - warm) * width;
                    let mut scratch = source[from..first * width + chunk.len()].to_vec();
                    f(first - warm, &mut scratch);
                    chunk.copy_from_slice(&scratch[warm * width..]);
                }
            });
        }
    });
}

/// Floyd-Steinberg over one band, serpentine (left to right, then right to left).
/// `get`: the value of a pixel; `quantize`: (wanted value, pixel) -> (value got, new pixel).
fn diffuse<const C: usize>(
    rows: &mut [[u8; 4]],
    first_row: usize,
    width: usize,
    get: impl Fn(&[u8; 4]) -> [f32; C],
    quantize: impl Fn([f32; C], [u8; 4]) -> ([f32; C], [u8; 4]),
) {
    // One padding cell on each side, so the neighbours never fall off the row.
    let mut cur = vec![[0f32; C]; width + 2];
    let mut next = vec![[0f32; C]; width + 2];
    for (y, row) in rows.chunks_mut(width).enumerate() {
        let forward = (first_row + y).is_multiple_of(2);
        next.fill([0.0; C]);
        for i in 0..width {
            let x = if forward { i } else { width - 1 - i };
            let px = &mut row[x];
            if px[3] == 0 {
                continue; // transparent: no colour, no error
            }
            let wanted = get(px);
            let mut v = [0f32; C];
            for c in 0..C {
                v[c] = (wanted[c] + cur[x + 1][c]).clamp(0.0, 255.0);
            }
            let (got, new_px) = quantize(v, *px);
            *px = new_px;
            let ahead = if forward { x + 2 } else { x };
            let behind = if forward { x } else { x + 2 };
            for c in 0..C {
                let e = v[c] - got[c];
                cur[ahead][c] += e * 7.0 / 16.0;
                next[behind][c] += e * 3.0 / 16.0;
                next[x + 1][c] += e * 5.0 / 16.0;
                next[ahead][c] += e / 16.0;
            }
        }
        std::mem::swap(&mut cur, &mut next);
    }
}

fn dither_rgb(rows: &mut [[u8; 4]], first_row: usize, width: usize, palette: &Palette) {
    diffuse::<3>(
        rows,
        first_row,
        width,
        |px| [px[0] as f32, px[1] as f32, px[2] as f32],
        |v, px| {
            let c = palette.colors[palette.nearest([
                v[0].round() as u8,
                v[1].round() as u8,
                v[2].round() as u8,
            ]) as usize];
            (
                [c[0] as f32, c[1] as f32, c[2] as f32],
                [c[0], c[1], c[2], px[3]],
            )
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    /// A smooth RGB gradient with a little noise.
    fn gradient(w: usize, h: usize) -> Pixels {
        let data = (0..w * h)
            .map(|i| {
                let (x, y) = (i % w, i / w);
                [
                    (x * 255 / w) as u8,
                    (y * 255 / h) as u8,
                    ((x * 7 + y * 13) % 256) as u8,
                    255,
                ]
            })
            .collect();
        Pixels::new(w, h, data)
    }

    fn distinct(p: &Pixels) -> usize {
        p.data
            .iter()
            .map(|c| [c[0], c[1], c[2]])
            .collect::<HashSet<_>>()
            .len()
    }

    #[test]
    fn result_has_at_most_n_colours() {
        let p = gradient(120, 90);
        for n in [8u16, 16, 64, 256] {
            for dither in [false, true] {
                let out = color_depth(&p, n, dither);
                assert!(distinct(&out) <= n as usize, "{n} dither={dither}");
                assert_eq!(out.size(), p.size());
            }
        }
        // And it really uses most of them.
        assert!(distinct(&color_depth(&p, 16, false)) >= 12);
    }

    #[test]
    fn two_colours_are_black_and_white() {
        let p = gradient(100, 50);
        for dither in [false, true] {
            let out = color_depth(&p, 2, dither);
            assert!(
                out.data
                    .iter()
                    .all(|c| (c[0] == 0 || c[0] == 255) && c[0] == c[1] && c[1] == c[2])
            );
            let white = out.data.iter().filter(|c| c[0] == 255).count();
            assert!(white > 500 && white < 4500, "both colours used: {white}");
        }
        // Without dither it is a plain threshold.
        let t = color_depth(
            &Pixels::new(2, 1, vec![[100, 100, 100, 255], [200, 200, 200, 255]]),
            2,
            false,
        );
        assert_eq!((t.data[0][0], t.data[1][0]), (0, 255));
    }

    #[test]
    fn few_colour_image_is_kept_exactly() {
        // Colours that share a 5-bit cell too.
        let colors = [
            [0, 0, 0],
            [1, 1, 1],
            [2, 0, 0],
            [250, 250, 250],
            [255, 0, 0],
            [10, 200, 30],
            [10, 201, 30],
        ];
        let data: Vec<[u8; 4]> = (0..700)
            .map(|i| {
                let c = colors[(i * 7 + i / 3) % colors.len()];
                [c[0], c[1], c[2], 255]
            })
            .collect();
        let p = Pixels::new(70, 10, data);
        assert_eq!(color_depth(&p, 8, false), p);
        assert_eq!(color_depth(&p, 16, false), p);
    }

    #[test]
    fn alpha_is_unchanged_and_transparent_pixels_are_skipped() {
        let mut p = gradient(40, 40);
        for (i, c) in p.data.iter_mut().enumerate() {
            c[3] = match i % 5 {
                0 => 0,
                1 => 77,
                _ => 255,
            };
        }
        for (n, dither) in [(16, false), (16, true), (2, false), (2, true)] {
            let out = color_depth(&p, n, dither);
            for (a, b) in p.data.iter().zip(&out.data) {
                assert_eq!(a[3], b[3]);
                if a[3] == 0 {
                    assert_eq!(a, b, "transparent pixel left alone");
                }
            }
        }
    }

    #[test]
    fn dithered_gradient_has_no_band_seams() {
        // Horizontal gradient, 2 colours: the share of white pixels must not depend on
        // the row's place in its 64-row band.
        let (w, h) = (256, 64 * 8);
        let data = (0..w * h)
            .map(|i| {
                let v = ((i % w) * 255 / (w - 1)) as u8;
                [v, v, v, 255]
            })
            .collect();
        let out = color_depth(&Pixels::new(w, h, data), 2, true);
        let mean = |rows: std::ops::Range<usize>| {
            let (mut sum, mut n) = (0.0, 0.0);
            for band in 1..8 {
                for r in rows.clone() {
                    let y = band * 64 + r;
                    sum += out.data[y * w..(y + 1) * w]
                        .iter()
                        .map(|c| c[0] as f32 / 255.0)
                        .sum::<f32>();
                    n += w as f32;
                }
            }
            sum / n
        };
        // How often a pixel differs from the one above it: across a band boundary it must
        // be like inside a band (cold-started bands would give independent patterns there).
        let vertical = |r: usize| {
            (1..8)
                .map(|band| {
                    let y = band * 64 + r;
                    (0..w)
                        .filter(|x| out.data[y * w + x][0] != out.data[(y - 1) * w + x][0])
                        .count()
                })
                .sum::<usize>() as f32
        };
        let (edge, inside) = (vertical(0), vertical(32));
        assert!((edge - inside).abs() < 0.2 * inside, "{edge} vs {inside}");
        let (first, middle) = (mean(0..4), mean(30..34));
        assert!((first - middle).abs() < 0.02, "{first} vs {middle}");
        assert!((first - 0.5).abs() < 0.03, "average brightness {first}");
    }

    #[test]
    fn same_input_same_output() {
        let p = gradient(150, 200);
        assert_eq!(color_depth(&p, 32, true), color_depth(&p, 32, true));
        assert_eq!(color_depth(&p, 2, true), color_depth(&p, 2, true));
    }

    #[test]
    fn dithering_keeps_the_average_brightness() {
        // Flat mid gray: without dither all pixels go to one colour; with it, a mix.
        let p = Pixels::new(64, 64, vec![[100, 100, 100, 255]; 64 * 64]);
        let out = color_depth(&p, 2, true);
        let mean = out.data.iter().map(|c| c[0] as f32).sum::<f32>() / out.data.len() as f32;
        assert!((mean - 100.0).abs() < 8.0, "{mean}");
    }
}
