//! Drawing over the edited image: the crop frame and the straightening grid; and the mouse
//! handling of the crop frame.

use eframe::egui::{
    self, Color32, CursorIcon, PointerButton, Pos2, Rect, Response, Stroke, StrokeKind, pos2, vec2,
};

use super::crop::{Aspect, CropTool, Grid, Hit};
use super::retouch::RegionShape;

/// Darkening outside the selection.
const SHADE: Color32 = Color32::from_black_alpha(140);
/// Handle size on screen (points).
const HANDLE: f32 = 8.0;

/// Screen ↔ image pixel conversion for the drawn image.
#[derive(Debug, Clone, Copy)]
pub struct Mapping {
    /// Where the whole image is drawn.
    pub image_rect: Rect,
    /// Screen points per image pixel.
    pub scale: f32,
}

impl Mapping {
    pub fn to_image(self, p: Pos2) -> Pos2 {
        ((p - self.image_rect.min) / self.scale).to_pos2()
    }

    pub fn to_screen(self, r: Rect) -> Rect {
        Rect::from_min_max(
            self.image_rect.min + r.min.to_vec2() * self.scale,
            self.image_rect.min + r.max.to_vec2() * self.scale,
        )
    }
}

/// Fills `area` except `hole` with `color`.
fn shade_around(painter: &egui::Painter, area: Rect, hole: Rect, color: Color32) {
    let hole = hole.intersect(area);
    let parts = [
        Rect::from_min_max(area.min, pos2(area.max.x, hole.min.y)),
        Rect::from_min_max(pos2(area.min.x, hole.max.y), area.max),
        Rect::from_min_max(pos2(area.min.x, hole.min.y), pos2(hole.min.x, hole.max.y)),
        Rect::from_min_max(pos2(hole.max.x, hole.min.y), pos2(area.max.x, hole.max.y)),
    ];
    for r in parts {
        if r.is_positive() {
            painter.rect_filled(r, 0.0, color);
        }
    }
}

/// The crop frame: shade outside, thirds, handles and the size in pixels.
pub fn paint_crop(
    painter: &egui::Painter,
    area: Rect,
    map: Mapping,
    tool: &CropTool,
    image: [usize; 2],
    shape: RegionShape,
) {
    let (Some(sel), Some(px)) = (tool.sel, tool.px(image)) else {
        return;
    };
    let r = map.to_screen(sel);
    shade_around(painter, map.image_rect.intersect(area), r, SHADE);
    let thin = Stroke::new(1.0, Color32::from_white_alpha(70));
    for i in 1..3 {
        let f = i as f32 / 3.0;
        let x = r.left() + r.width() * f;
        let y = r.top() + r.height() * f;
        painter.line_segment([pos2(x, r.top()), pos2(x, r.bottom())], thin);
        painter.line_segment([pos2(r.left(), y), pos2(r.right(), y)], thin);
    }
    painter.rect_stroke(
        r,
        0.0,
        Stroke::new(3.0, Color32::from_black_alpha(120)),
        StrokeKind::Outside,
    );
    painter.rect_stroke(r, 0.0, Stroke::new(1.0, Color32::WHITE), StrokeKind::Middle);
    if shape == RegionShape::Ellipse {
        let radius = r.size() / 2.0;
        painter.add(egui::Shape::ellipse_stroke(
            r.center(),
            radius,
            Stroke::new(3.0, Color32::from_black_alpha(120)),
        ));
        painter.add(egui::Shape::ellipse_stroke(
            r.center(),
            radius,
            Stroke::new(1.5, Color32::WHITE),
        ));
    }
    for hx in [-1.0, 0.0, 1.0] {
        for hy in [-1.0, 0.0, 1.0] {
            if hx == 0.0 && hy == 0.0 {
                continue;
            }
            let c = r.center() + vec2(hx * r.width() / 2.0, hy * r.height() / 2.0);
            let h = Rect::from_center_size(c, vec2(HANDLE, HANDLE));
            painter.rect_filled(h, 1.0, Color32::WHITE);
            painter.rect_stroke(
                h,
                1.0,
                Stroke::new(1.0, Color32::from_black_alpha(160)),
                StrokeKind::Outside,
            );
        }
    }
    let label = format!("{} × {}", px.w, px.h);
    let font = egui::FontId::proportional(12.0);
    let galley = painter.layout_no_wrap(label, font, Color32::WHITE);
    let above = r.top() - galley.size().y - 8.0 > area.top();
    let pos = if above {
        pos2(
            r.center().x - galley.size().x / 2.0,
            r.top() - galley.size().y - 6.0,
        )
    } else {
        pos2(r.center().x - galley.size().x / 2.0, r.bottom() + 6.0)
    };
    let bg = Rect::from_min_size(pos, galley.size()).expand2(vec2(5.0, 2.0));
    painter.rect_filled(bg, 3.0, Color32::from_black_alpha(170));
    painter.galley(pos, galley, Color32::WHITE);
}

/// The guide grid's choices: parts each way.
pub const GUIDE_PARTS: [u8; 4] = [3, 4, 6, 8];

/// The guide grid: divides `rect` (the image on screen) into `parts` × `parts` equal parts.
/// A light line beside a dark one, so it shows on light and dark images alike.
pub fn paint_guide_grid(painter: &egui::Painter, rect: Rect, parts: u8) {
    let parts = parts.clamp(2, 16) as usize;
    let light = Stroke::new(1.0, Color32::from_white_alpha(150));
    let dark = Stroke::new(1.0, Color32::from_black_alpha(110));
    for i in 1..parts {
        let f = i as f32 / parts as f32;
        let x = (rect.left() + rect.width() * f).round() + 0.5;
        let y = (rect.top() + rect.height() * f).round() + 0.5;
        painter.line_segment(
            [pos2(x + 1.0, rect.top()), pos2(x + 1.0, rect.bottom())],
            dark,
        );
        painter.line_segment([pos2(x, rect.top()), pos2(x, rect.bottom())], light);
        painter.line_segment(
            [pos2(rect.left(), y + 1.0), pos2(rect.right(), y + 1.0)],
            dark,
        );
        painter.line_segment([pos2(rect.left(), y), pos2(rect.right(), y)], light);
    }
}

/// Straightening: a grid over the area and, with auto crop, the part that remains.
pub fn paint_straighten(
    painter: &egui::Painter,
    area: Rect,
    map: Mapping,
    kept: Option<[usize; 2]>,
) {
    if let Some([w, h]) = kept {
        let size = vec2(w as f32, h as f32) * map.scale;
        let r = Rect::from_center_size(map.image_rect.center(), size);
        shade_around(painter, area, r, Color32::from_black_alpha(110));
        painter.rect_stroke(r, 0.0, Stroke::new(1.0, Color32::WHITE), StrokeKind::Middle);
    }
    let step = 48.0;
    let line = Stroke::new(1.0, Color32::from_white_alpha(60));
    let c = area.center();
    let n = (area.width().max(area.height()) / step / 2.0).ceil() as i32;
    for i in -n..=n {
        let x = c.x + i as f32 * step;
        let y = c.y + i as f32 * step;
        if x >= area.left() && x <= area.right() {
            painter.line_segment([pos2(x, area.top()), pos2(x, area.bottom())], line);
        }
        if y >= area.top() && y <= area.bottom() {
            painter.line_segment([pos2(area.left(), y), pos2(area.right(), y)], line);
        }
    }
}

/// Left button on the image: draw, move or resize the crop selection.
/// Returns true while the selection is being dragged.
#[allow(clippy::too_many_arguments)]
pub fn crop_input(
    ctx: &egui::Context,
    response: &Response,
    map: Mapping,
    tool: &mut CropTool,
    image: [usize; 2],
    grid: Option<Grid>,
    pan_mode: bool,
    circle: bool,
) -> bool {
    let tolerance = HANDLE / map.scale;
    let pointer = ctx.input(|i| i.pointer.interact_pos());
    let saved = (tool.aspect, tool.portrait);
    if circle {
        tool.aspect = Aspect::Ratio(1, 1);
        tool.portrait = false;
    }
    if !pan_mode
        && response.drag_started_by(PointerButton::Primary)
        && let Some(p) = ctx.input(|i| i.pointer.press_origin())
    {
        tool.start_drag(map.to_image(p), tolerance);
    }
    if tool.dragging() {
        if let Some(p) = pointer {
            tool.drag_to(map.to_image(p), image, grid);
        }
        if !response.dragged() || response.drag_stopped() {
            tool.end_drag();
        }
    } else if response.clicked_by(PointerButton::Primary)
        && let Some(p) = pointer
        && matches!(tool.hit(map.to_image(p), tolerance), Hit::New(_))
    {
        // A click outside the selection removes it.
        tool.sel = None;
    }
    if response.hovered()
        && !pan_mode
        && let Some(p) = ctx.input(|i| i.pointer.hover_pos())
    {
        let icon = match tool.hit(map.to_image(p), tolerance) {
            Hit::Inside if tool.dragging() => CursorIcon::Grabbing,
            Hit::Inside => CursorIcon::Grab,
            Hit::Handle(-1, -1) | Hit::Handle(1, 1) => CursorIcon::ResizeNwSe,
            Hit::Handle(1, -1) | Hit::Handle(-1, 1) => CursorIcon::ResizeNeSw,
            Hit::Handle(_, 0) => CursorIcon::ResizeHorizontal,
            Hit::Handle(0, _) => CursorIcon::ResizeVertical,
            _ => CursorIcon::Crosshair,
        };
        ctx.set_cursor_icon(icon);
    }
    if circle {
        (tool.aspect, tool.portrait) = saved;
    }
    tool.dragging()
}
