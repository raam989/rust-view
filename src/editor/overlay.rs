//! Drawing over the edited image: the crop frame and the straightening grid; and the mouse
//! handling of the crop frame.

use eframe::egui::{
    self, Color32, CursorIcon, PointerButton, Pos2, Rect, Response, Stroke, StrokeKind, Vec2, pos2,
    vec2,
};

use super::crop::{Aspect, CropTool, Grid, HandleSpot, Hit, turn};
use super::effect_tool::{HANDLE_GAP, HANDLE_RADIUS};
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

/// The same as `shade_around` for a turned hole.
fn shade_around_turned(painter: &egui::Painter, area: Rect, hole: Rect, angle: f32) {
    let far = area.size().length() + hole.center().distance(area.center()) + hole.size().length();
    let outer = Rect::from_center_size(hole.center(), Vec2::splat(far * 2.0));
    let mut mesh = egui::Mesh::default();
    for (min, max) in [
        (outer.min, pos2(outer.max.x, hole.min.y)),
        (pos2(outer.min.x, hole.max.y), outer.max),
        (pos2(outer.min.x, hole.min.y), pos2(hole.min.x, hole.max.y)),
        (pos2(hole.max.x, hole.min.y), pos2(outer.max.x, hole.max.y)),
    ] {
        let first = mesh.vertices.len() as u32;
        for p in [min, pos2(max.x, min.y), max, pos2(min.x, max.y)] {
            mesh.colored_vertex(hole.center() + turn(p - hole.center(), angle), SHADE);
        }
        mesh.add_triangle(first, first + 1, first + 2);
        mesh.add_triangle(first, first + 2, first + 3);
    }
    painter
        .with_clip_rect(area.intersect(painter.clip_rect()))
        .add(mesh);
}

/// A point of the (turned) frame `r`: -1..1 from the middle to the sides.
fn frame_point(r: Rect, angle: f32, x: f32, y: f32) -> Pos2 {
    let v = vec2(x * r.width() / 2.0, y * r.height() / 2.0);
    r.center() + turn(v, angle)
}

/// Where the rotation handle of `spot` is on screen; `r`: the unturned frame on screen.
fn spot_pos(r: Rect, angle: f32, spot: HandleSpot) -> Pos2 {
    let [x, y] = spot.side;
    let gap = if spot.inside { -HANDLE_GAP } else { HANDLE_GAP };
    frame_point(r, angle, x, y) + turn(vec2(x, y) * gap, angle)
}

/// The rotation handle: above the frame, or on the first side where it can be seen in
/// `area` (a selection may reach the edge of the window). None if none can.
fn rotation_handle(tool: &CropTool, map: Mapping, area: Rect) -> Option<(HandleSpot, Pos2)> {
    let r = map.to_screen(tool.sel?);
    let found = |spot| (spot, spot_pos(r, tool.angle, spot));
    if let Some(spot) = tool.turning() {
        return Some(found(spot));
    }
    let seen = area.shrink(HANDLE_RADIUS + 2.0);
    [false, true].into_iter().find_map(|inside| {
        [[0.0, -1.0], [0.0, 1.0], [1.0, 0.0], [-1.0, 0.0]]
            .into_iter()
            .map(|side| found(HandleSpot { side, inside }))
            .find(|(_, p)| seen.contains(*p))
    })
}

/// The selection frame: shade outside, thirds, handles and the size in pixels. `region`:
/// the shape for pixelate and blur, which can be turned; None for cropping.
pub fn paint_crop(
    painter: &egui::Painter,
    area: Rect,
    map: Mapping,
    tool: &CropTool,
    image: [usize; 2],
    region: Option<RegionShape>,
) {
    let (Some(sel), Some(px)) = (tool.sel, tool.px(image)) else {
        return;
    };
    let r = map.to_screen(sel);
    let angle = tool.angle;
    let at = |x: f32, y: f32| frame_point(r, angle, x, y);
    let visible = map.image_rect.intersect(area);
    let dark = Stroke::new(3.0, Color32::from_black_alpha(120));
    let corners = [at(-1.0, -1.0), at(1.0, -1.0), at(1.0, 1.0), at(-1.0, 1.0)];
    if angle == 0.0 {
        shade_around(painter, visible, r, SHADE);
    } else {
        shade_around_turned(painter, visible, r, angle);
    }
    let thin = Stroke::new(1.0, Color32::from_white_alpha(70));
    for f in [-1.0 / 3.0, 1.0 / 3.0] {
        painter.line_segment([at(f, -1.0), at(f, 1.0)], thin);
        painter.line_segment([at(-1.0, f), at(1.0, f)], thin);
    }
    let light = Stroke::new(1.0, Color32::WHITE);
    if angle == 0.0 {
        painter.rect_stroke(r, 0.0, dark, StrokeKind::Outside);
        painter.rect_stroke(r, 0.0, light, StrokeKind::Middle);
    } else {
        for stroke in [dark, light] {
            painter.add(egui::Shape::closed_line(corners.to_vec(), stroke));
        }
    }
    if region == Some(RegionShape::Ellipse) {
        for stroke in [dark, Stroke::new(1.5, Color32::WHITE)] {
            painter.add(egui::epaint::EllipseShape {
                angle: angle.to_radians(),
                ..egui::epaint::EllipseShape::stroke(r.center(), r.size() / 2.0, stroke)
            });
        }
    }
    let handle = region.and_then(|_| rotation_handle(tool, map, area));
    if let Some((spot, p)) = handle {
        let side = at(spot.side[0], spot.side[1]);
        painter.line_segment([side, p], dark);
        painter.line_segment([side, p], light);
        painter.circle(
            p,
            HANDLE_RADIUS,
            Color32::WHITE,
            Stroke::new(1.5, Color32::from_black_alpha(160)),
        );
    }
    for hx in [-1.0, 0.0, 1.0] {
        for hy in [-1.0, 0.0, 1.0] {
            if hx == 0.0 && hy == 0.0 {
                continue;
            }
            let h = Rect::from_center_size(at(hx, hy), vec2(HANDLE, HANDLE));
            painter.rect_filled(h, 1.0, Color32::WHITE);
            painter.rect_stroke(
                h,
                1.0,
                Stroke::new(1.0, Color32::from_black_alpha(160)),
                StrokeKind::Outside,
            );
        }
    }
    let label = if angle == 0.0 {
        format!("{} × {}", px.w, px.h)
    } else {
        format!("{:.0} × {:.0}  {angle:.0}°", sel.width(), sel.height())
    };
    let font = egui::FontId::proportional(12.0);
    let galley = painter.layout_no_wrap(label, font, Color32::WHITE);
    let size = galley.size();
    let around = Rect::from_points(&corners);
    let above = pos2(
        around.center().x - size.x / 2.0,
        around.top() - size.y - 6.0,
    );
    let below = pos2(above.x, around.bottom() + 6.0);
    // The label keeps clear of the rotation handle.
    let free = |pos: &Pos2| {
        let label = Rect::from_min_size(*pos, size).expand(HANDLE_RADIUS + 6.0);
        handle.is_none_or(|(spot, p)| {
            let side = at(spot.side[0], spot.side[1]);
            !label.contains(p) && !label.contains(side.lerp(p, 0.5))
        })
    };
    let fits_above = above.y - 2.0 > area.top();
    let fits_below = below.y + size.y + 2.0 < area.bottom();
    let pos = if fits_above && free(&above) {
        above
    } else if handle.is_none() || (fits_below && free(&below)) {
        below
    } else {
        around.center() - size / 2.0
    };
    let bg = Rect::from_min_size(pos, size).expand2(vec2(5.0, 2.0));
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

/// The resize cursor of a handle, in the direction where a turned frame has it.
fn resize_icon(hx: i8, hy: i8, angle: f32) -> CursorIcon {
    let own = (hy as f32).atan2(hx as f32).to_degrees();
    match ((own + angle) / 45.0).round().rem_euclid(4.0) as u8 {
        0 => CursorIcon::ResizeHorizontal,
        1 => CursorIcon::ResizeNwSe,
        2 => CursorIcon::ResizeVertical,
        _ => CursorIcon::ResizeNeSw,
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

/// Left button on the image: draw, move, resize or turn the selection. `turn_area`: where
/// the rotation handle may be, for a selection that can be turned (pixelate, blur).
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
    turn_area: Option<Rect>,
) -> bool {
    let tolerance = HANDLE / map.scale;
    let pointer = ctx.input(|i| i.pointer.interact_pos());
    let on_handle = |tool: &CropTool, p: Pos2| {
        turn_area
            .and_then(|area| rotation_handle(tool, map, area))
            .filter(|(_, at)| at.distance(p) <= HANDLE_RADIUS + 4.0)
            .map(|(spot, _)| spot)
    };
    let saved = (tool.aspect, tool.portrait);
    if circle {
        tool.aspect = Aspect::Ratio(1, 1);
        tool.portrait = false;
    }
    if !pan_mode
        && response.drag_started_by(PointerButton::Primary)
        && let Some(p) = ctx.input(|i| i.pointer.press_origin())
    {
        match on_handle(tool, p) {
            Some(spot) => tool.start_turn(map.to_image(p), spot),
            None => tool.start_drag(map.to_image(p), tolerance),
        }
    }
    if tool.dragging() {
        if let Some(p) = pointer {
            if tool.turning().is_some() {
                let shift = ctx.input(|i| i.modifiers.shift);
                tool.turn_to(map.to_image(p), if shift { 15.0 } else { 1.0 });
            } else {
                tool.drag_to(map.to_image(p), image, grid);
            }
        }
        if !response.dragged() || response.drag_stopped() {
            tool.end_drag();
        }
    } else if response.clicked_by(PointerButton::Primary)
        && let Some(p) = pointer
        && on_handle(tool, p).is_none()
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
            _ if tool.turning().is_some() => CursorIcon::Grabbing,
            _ if on_handle(tool, p).is_some() => CursorIcon::Grab,
            Hit::Inside if tool.dragging() => CursorIcon::Grabbing,
            Hit::Inside => CursorIcon::Grab,
            Hit::Handle(hx, hy) => resize_icon(hx, hy, tool.angle),
            Hit::New(_) => CursorIcon::Crosshair,
        };
        ctx.set_cursor_icon(icon);
    }
    if circle {
        (tool.aspect, tool.portrait) = saved;
    }
    tool.dragging()
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Rect = Rect::from_min_max(pos2(0.0, 0.0), pos2(400.0, 300.0));

    fn map() -> Mapping {
        Mapping {
            image_rect: AREA,
            scale: 0.5,
        }
    }

    fn tool(screen: Rect, angle: f32) -> CropTool {
        let mut tool = CropTool::default();
        tool.sel = Some(Rect::from_min_max(
            map().to_image(screen.min),
            map().to_image(screen.max),
        ));
        tool.angle = angle;
        tool
    }

    #[test]
    fn the_rotation_handle_is_always_where_it_can_be_seen() {
        let middle = Rect::from_min_max(pos2(100.0, 100.0), pos2(200.0, 200.0));
        let (spot, p) = rotation_handle(&tool(middle, 0.0), map(), AREA).unwrap();
        assert_eq!((spot.side, spot.inside), ([0.0, -1.0], false));
        assert_eq!(p, pos2(150.0, 100.0 - HANDLE_GAP));
        let (_, p) = rotation_handle(&tool(middle, 90.0), map(), AREA).unwrap();
        assert!(p.distance(pos2(200.0 + HANDLE_GAP, 150.0)) < 0.01, "{p:?}");
        // No room above: another side; the whole image selected: inside.
        let top = Rect::from_min_max(pos2(100.0, 5.0), pos2(200.0, 200.0));
        let (spot, _) = rotation_handle(&tool(top, 0.0), map(), AREA).unwrap();
        assert_eq!((spot.side, spot.inside), ([0.0, 1.0], false));
        let (spot, p) = rotation_handle(&tool(AREA, 0.0), map(), AREA).unwrap();
        assert!(spot.inside && AREA.contains(p), "{spot:?} {p:?}");
        // It does not change sides during the drag.
        let mut t = tool(top, 0.0);
        let first = rotation_handle(&t, map(), AREA).unwrap();
        t.start_turn(map().to_image(first.1), first.0);
        t.turn_to(map().to_image(pos2(20.0, 100.0)), 1.0);
        assert_ne!(t.angle, 0.0);
        assert_eq!(rotation_handle(&t, map(), AREA).unwrap().0, first.0);
    }

    #[test]
    fn resize_cursors_turn_with_the_frame() {
        assert_eq!(resize_icon(1, 0, 0.0), CursorIcon::ResizeHorizontal);
        assert_eq!(resize_icon(-1, -1, 0.0), CursorIcon::ResizeNwSe);
        assert_eq!(resize_icon(1, -1, 0.0), CursorIcon::ResizeNeSw);
        assert_eq!(resize_icon(1, 0, 90.0), CursorIcon::ResizeVertical);
        assert_eq!(resize_icon(1, 1, 45.0), CursorIcon::ResizeVertical);
        assert_eq!(resize_icon(0, 1, -50.0), CursorIcon::ResizeNwSe);
    }
}
