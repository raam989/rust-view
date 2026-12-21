//! The eyedropper: reads one pixel of the edited image as a drawing colour.

use eframe::egui::{self, Pos2, Stroke, pos2};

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

/// The dropper icon, drawn by hand (no font has a glyph for it everywhere).
pub fn paint_icon(painter: &egui::Painter, rect: egui::Rect, color: egui::Color32) {
    let c = rect.center();
    let at = |x: f32, y: f32| pos2(c.x + x, c.y + y);
    let stroke = Stroke::new(1.6, color);
    // the glass tube, the bulb on top and the tip
    painter.line_segment([at(-5.0, 5.0), at(3.0, -3.0)], Stroke::new(3.0, color));
    painter.circle_stroke(at(5.0, -5.0), 2.6, stroke);
    painter.line_segment([at(-6.5, 6.5), at(-5.0, 5.0)], stroke);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::pixels::tests::numbered;
    use eframe::egui::{Rect, vec2};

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
