//! The eyedropper: reads one pixel of the edited image as a drawing colour.

use eframe::egui::Pos2;

use super::overlay::Mapping;
use super::pixels::Pixels;

/// The colour (alpha ignored, so opaque) of the image pixel under the screen point `p`.
/// Points a hair outside the image are clamped to its edge pixels.
pub fn sample(image: &Pixels, map: Mapping, p: Pos2) -> Option<[u8; 3]> {
    if image.width == 0 || image.height == 0 {
        return None;
    }
    let q = map.to_image(p);
    let x = (q.x.floor().max(0.0) as usize).min(image.width - 1);
    let y = (q.y.floor().max(0.0) as usize).min(image.height - 1);
    let [r, g, b, _] = image.data[y * image.width + x];
    Some([r, g, b])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::pixels::tests::numbered;
    use eframe::egui::{Rect, pos2, vec2};

    fn map(scale: f32) -> Mapping {
        Mapping {
            image_rect: Rect::from_min_size(pos2(100.0, 50.0), vec2(40.0, 40.0) * scale),
            scale,
        }
    }

    #[test]
    fn samples_the_pixel_under_the_pointer_at_any_zoom() {
        let image = numbered(40, 40);
        // 1:1
        assert_eq!(
            sample(&image, map(1.0), pos2(112.5, 60.5)),
            Some([12, 10, 0])
        );
        // zoomed in 4x: screen (100+4*7+1, 50+4*3+3) is pixel (7, 3)
        assert_eq!(sample(&image, map(4.0), pos2(129.0, 65.0)), Some([7, 3, 0]));
        // zoomed out to half
        assert_eq!(
            sample(&image, map(0.5), pos2(110.0, 60.0)),
            Some([20, 20, 0])
        );
    }

    #[test]
    fn clamps_to_the_edge_pixels() {
        let image = numbered(40, 40);
        assert_eq!(sample(&image, map(1.0), pos2(99.9, 49.0)), Some([0, 0, 0]));
        assert_eq!(
            sample(&image, map(1.0), pos2(140.0, 90.0)),
            Some([39, 39, 0])
        );
        assert_eq!(
            sample(&image, map(2.0), pos2(179.99, 129.99)),
            Some([39, 39, 0])
        );
    }

    #[test]
    fn alpha_is_ignored() {
        let image = Pixels::new(1, 1, vec![[9, 8, 7, 0]]);
        assert_eq!(sample(&image, map(1.0), pos2(100.0, 50.0)), Some([9, 8, 7]));
    }
}
