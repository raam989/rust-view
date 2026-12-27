//! The folder slider on the info bar: where it goes, which picture a place on it means, and
//! how it looks. The bar itself handles the mouse (see `info_bar`).

use eframe::egui::{
    self, Align2, Color32, FontId, LayerId, Order, Painter, Pos2, Rect, Stroke, Vec2,
};

use crate::viewer::info_bar::elide_middle;

/// Narrower than this (points) the slider is left out.
const MIN_WIDTH: f32 = 120.0;
/// Room kept between the slider and what is before and after it.
const GAP: f32 = 16.0;
const HANDLE: f32 = 5.0;

/// Where the slider goes on `bar`: between `text_right` and `limit` (the Edit button or the
/// right margin). None if too little is left.
pub fn free_rect(bar: Rect, text_right: f32, limit: f32) -> Option<Rect> {
    let (left, right) = (text_right + GAP, limit - GAP);
    (right - left >= MIN_WIDTH)
        .then(|| Rect::from_min_max(Pos2::new(left, bar.top()), Pos2::new(right, bar.bottom())))
}

/// The ends of the line: the handle stays inside `rect`.
fn ends(rect: Rect) -> (f32, f32) {
    (rect.left() + HANDLE, rect.right() - HANDLE)
}

/// Where the handle is for picture `index` (from 0) of `len`.
pub fn x_of(index: usize, len: usize, rect: Rect) -> f32 {
    let (left, right) = ends(rect);
    let last = len.saturating_sub(1).max(1);
    left + (right - left) * index.min(last) as f32 / last as f32
}

/// The picture at `x`; everything beyond an end is the first or the last one.
pub fn index_at(x: f32, len: usize, rect: Rect) -> usize {
    let (left, right) = ends(rect);
    let last = len.saturating_sub(1);
    let part = ((x - left) / (right - left)).clamp(0.0, 1.0);
    (part * last as f32).round() as usize
}

/// The thin line and, with `handle` (its x), the handle.
pub fn paint(painter: &Painter, rect: Rect, handle: Option<f32>, alpha: f32, accent: Color32) {
    let fade = |c: Color32| c.gamma_multiply(alpha);
    let (left, right) = ends(rect);
    let y = rect.center().y;
    painter.line_segment(
        [Pos2::new(left, y), Pos2::new(right, y)],
        Stroke::new(2.0, fade(Color32::from_white_alpha(70))),
    );
    if let Some(x) = handle {
        painter.line_segment(
            [Pos2::new(left, y), Pos2::new(x, y)],
            Stroke::new(2.0, fade(accent)),
        );
        painter.circle_filled(Pos2::new(x, y), HANDLE, fade(Color32::from_gray(0xe8)));
    }
}

/// The bubble above the handle while dragging: "1240 / 2000 · IMG_1240.jpg". It stays
/// inside `area`; a long name is shortened.
pub fn bubble(ctx: &egui::Context, area: Rect, at: Pos2, index: usize, len: usize, name: &str) {
    let painter = ctx.layer_painter(LayerId::new(
        Order::Tooltip,
        egui::Id::unique("folder_slider_bubble"),
    ));
    let font = FontId::proportional(13.0);
    let color = Color32::from_gray(0xe8);
    let width = |s: &str| {
        painter
            .layout_no_wrap(s.to_owned(), font.clone(), color)
            .size()
            .x
    };
    let head = format!("{} / {len} · ", index + 1);
    let room = area.width() - 8.0 - 16.0 - width(&head);
    let text = format!("{head}{}", elide_middle(name, room.max(0.0), width));
    let size = Vec2::new(width(&text) + 16.0, 22.0);
    let left = (at.x - size.x / 2.0)
        .min(area.right() - 4.0 - size.x)
        .max(area.left() + 4.0);
    let rect = Rect::from_min_size(Pos2::new(left, at.y - size.y), size);
    painter.rect_filled(rect, 6.0, Color32::from_black_alpha(215));
    painter.text(rect.center(), Align2::CENTER_CENTER, text, font, color);
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{pos2, vec2};

    fn bar() -> Rect {
        Rect::from_min_size(pos2(0.0, 572.0), vec2(800.0, 28.0))
    }

    #[test]
    fn the_slider_takes_the_free_room_or_nothing() {
        let rect = free_rect(bar(), 300.0, 700.0).unwrap();
        assert_eq!((rect.left(), rect.right()), (316.0, 684.0));
        assert_eq!((rect.top(), rect.bottom()), (572.0, 600.0));
        assert!(free_rect(bar(), 100.0, 100.0 + 32.0 + 120.0).is_some());
        assert!(free_rect(bar(), 100.0, 100.0 + 32.0 + 119.0).is_none());
        assert!(free_rect(bar(), 700.0, 600.0).is_none());
    }

    #[test]
    fn the_first_and_the_last_picture_are_at_the_ends() {
        let rect = free_rect(bar(), 300.0, 452.0).unwrap();
        assert_eq!(rect.width(), MIN_WIDTH);
        for len in [2, 3, 2000] {
            assert_eq!(index_at(rect.left(), len, rect), 0, "{len}");
            assert_eq!(index_at(rect.left() - 500.0, len, rect), 0);
            assert_eq!(index_at(rect.right(), len, rect), len - 1);
            assert_eq!(index_at(rect.right() + 500.0, len, rect), len - 1);
            assert_eq!(index_at(x_of(0, len, rect), len, rect), 0);
            assert_eq!(index_at(x_of(len - 1, len, rect), len, rect), len - 1);
        }
        assert_eq!(index_at(rect.center().x - 1.0, 2, rect), 0);
        assert_eq!(index_at(rect.center().x + 1.0, 2, rect), 1);
        assert_eq!(x_of(1, 3, rect), rect.center().x);
        // A list that shrank meanwhile: the handle stays on the line.
        assert_eq!(x_of(9, 3, rect), x_of(2, 3, rect));
        assert_eq!(index_at(rect.right(), 0, rect), 0);
    }
}
