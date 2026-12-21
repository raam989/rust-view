//! The image being edited: full resolution, upright, straight (not premultiplied) RGBA.

use eframe::egui::ColorImage;

use crate::decode::Orientation;

/// An integer rectangle in image pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PxRect {
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub h: usize,
}

impl PxRect {
    pub fn right(&self) -> usize {
        self.x + self.w
    }
    pub fn bottom(&self) -> usize {
        self.y + self.h
    }
    pub fn contains_rect(&self, other: &PxRect) -> bool {
        other.x >= self.x
            && other.y >= self.y
            && other.right() <= self.right()
            && other.bottom() <= self.bottom()
    }
}

/// Pixels of the edited image.
#[derive(Clone, PartialEq)]
pub struct Pixels {
    pub width: usize,
    pub height: usize,
    pub data: Vec<[u8; 4]>,
}

impl std::fmt::Debug for Pixels {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Pixels({}x{})", self.width, self.height)
    }
}

impl Pixels {
    pub fn new(width: usize, height: usize, data: Vec<[u8; 4]>) -> Self {
        debug_assert_eq!(data.len(), width * height);
        Self {
            width,
            height,
            data,
        }
    }

    /// From a decoded (premultiplied) image in file orientation: turned upright.
    pub fn from_decoded(image: &ColorImage, orientation: Orientation) -> Self {
        let (turned, [w, h]) = orientation.apply(image.pixels(), image.resolution());
        let data = turned
            .into_iter()
            .map(|c| c.to_srgba_unmultiplied())
            .collect();
        Self::new(w, h, data)
    }

    pub fn size(&self) -> [usize; 2] {
        [self.width, self.height]
    }

    pub fn bytes(&self) -> usize {
        self.data.len() * 4
    }

    pub fn has_alpha(&self) -> bool {
        self.data.iter().any(|p| p[3] != 255)
    }

    /// For the GPU: premultiplied.
    pub fn to_color_image(&self) -> ColorImage {
        ColorImage::from_rgba_unmultiplied(self.size(), self.data.as_flattened())
    }

    /// Rotates by 90° steps or flips.
    pub fn turn(&self, op: Orientation) -> Self {
        let (data, [w, h]) = op.apply(&self.data, self.size());
        Self::new(w, h, data)
    }

    /// Cuts out `r` (clamped to the image).
    pub fn crop(&self, r: PxRect) -> Self {
        let x = r.x.min(self.width.saturating_sub(1));
        let y = r.y.min(self.height.saturating_sub(1));
        let w = r.w.clamp(1, self.width - x);
        let h = r.h.clamp(1, self.height - y);
        let mut data = Vec::with_capacity(w * h);
        for row in y..y + h {
            let start = row * self.width + x;
            data.extend_from_slice(&self.data[start..start + w]);
        }
        Self::new(w, h, data)
    }
}

/// Runs `f(first_row, rows)` on several threads, each on its own band of `out`.
pub fn par_rows<T: Send>(out: &mut [T], width: usize, f: impl Fn(usize, &mut [T]) + Sync) {
    let height = out.len() / width.max(1);
    let threads = std::thread::available_parallelism()
        .map_or(4, |n| n.get())
        .min(height.max(1));
    let band = height.div_ceil(threads).max(1);
    std::thread::scope(|s| {
        for (i, chunk) in out.chunks_mut(band * width).enumerate() {
            let f = &f;
            s.spawn(move || f(i * band, chunk));
        }
    });
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A small image whose pixels encode their position (x in red, y in green).
    pub(crate) fn numbered(w: usize, h: usize) -> Pixels {
        let data = (0..h)
            .flat_map(|y| (0..w).map(move |x| [x as u8, y as u8, 0, 255]))
            .collect();
        Pixels::new(w, h, data)
    }

    #[test]
    fn turn_right_moves_the_left_column_to_the_top() {
        let p = numbered(3, 2);
        let r = p.turn(Orientation::Rotate90);
        assert_eq!(r.size(), [2, 3]);
        // Top row after a clockwise turn = left column, bottom to top.
        assert_eq!(r.data[0], [0, 1, 0, 255]);
        assert_eq!(r.data[1], [0, 0, 0, 255]);
    }

    #[test]
    fn crop_takes_the_region() {
        let p = numbered(4, 4);
        let c = p.crop(PxRect {
            x: 1,
            y: 2,
            w: 2,
            h: 2,
        });
        assert_eq!(c.size(), [2, 2]);
        assert_eq!(
            c.data,
            vec![
                [1, 2, 0, 255],
                [2, 2, 0, 255],
                [1, 3, 0, 255],
                [2, 3, 0, 255]
            ]
        );
    }

    #[test]
    fn par_rows_covers_every_row() {
        let mut out = vec![0usize; 7 * 13];
        par_rows(&mut out, 7, |first, rows| {
            for (i, row) in rows.chunks_mut(7).enumerate() {
                row.fill(first + i);
            }
        });
        for y in 0..13 {
            assert!(out[y * 7..(y + 1) * 7].iter().all(|&v| v == y));
        }
    }
}
