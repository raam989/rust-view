//! Splitting images larger than the GPU texture limit into tiles.

use eframe::egui::{ColorImage, Pos2, Rect};

/// Largest texture side we use. Every GPU we target supports at least this.
pub const MAX_TILE_SIDE: usize = 8192;

/// One piece of an image and its place in the whole image, in 0..1 coordinates.
pub struct TilePixels {
    pub image: ColorImage,
    pub uv: Rect,
}

/// Splits `image` into tiles of at most `max_side` pixels. A small image stays one tile (no copy).
pub fn split(image: ColorImage, max_side: usize) -> Vec<TilePixels> {
    let [w, h] = image.resolution();
    if w <= max_side && h <= max_side {
        return vec![TilePixels {
            image,
            uv: Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
        }];
    }
    let mut tiles = Vec::new();
    for y in (0..h).step_by(max_side) {
        for x in (0..w).step_by(max_side) {
            let (tw, th) = ((w - x).min(max_side), (h - y).min(max_side));
            let part = image.region_by_pixels([x, y], [tw, th]);
            let uv = Rect::from_min_max(
                Pos2::new(x as f32 / w as f32, y as f32 / h as f32),
                Pos2::new((x + tw) as f32 / w as f32, (y + th) as f32 / h as f32),
            );
            tiles.push(TilePixels { image: part, uv });
        }
    }
    tiles
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::Color32;

    #[test]
    fn splits_into_covering_tiles() {
        let image = ColorImage::new([10, 7], vec![Color32::RED; 70]);
        let tiles = split(image, 4);
        assert_eq!(tiles.len(), 6); // 3 columns x 2 rows
        let pixels: usize = tiles
            .iter()
            .map(|t| t.image.width() * t.image.height())
            .sum();
        assert_eq!(pixels, 70);
        let last = tiles.last().unwrap();
        assert_eq!(last.image.resolution(), [2, 3]);
        assert_eq!(last.uv.max, Pos2::new(1.0, 1.0));
    }
}
