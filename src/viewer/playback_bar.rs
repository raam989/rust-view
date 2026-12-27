//! Drawing parts shared by the playback bars (video, animation): the bar itself, icon
//! buttons, the play / pause glyph, the slider track and the speed button with its list.

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Id, Painter, Pos2, Rect, Response, Role, Sense,
    Shape, Stroke, Vec2, WidgetInfo, pos2, vec2,
};

use super::animation::SPEEDS;
use crate::i18n::t;

/// Height of a playback bar in points.
pub const HEIGHT: f32 = 44.0;

/// The colour of the empty part of a slider.
pub const TRACK_EMPTY: Color32 = Color32::from_gray(90);

/// The place of a playback bar: across `area`, `bottom_gap` above its bottom.
pub fn bar_rect(area: Rect, bottom_gap: f32) -> Rect {
    Rect::from_min_max(
        pos2(area.left(), area.bottom() - bottom_gap - HEIGHT),
        pos2(area.right(), area.bottom() - bottom_gap),
    )
}

/// The dark, see-through background of a bar.
pub fn background(painter: &Painter, bar: Rect, alpha: f32) {
    painter.rect_filled(
        bar,
        0.0,
        Color32::from_black_alpha(150).gamma_multiply(alpha),
    );
}

/// The click area of an icon button with its hover highlight; the caller draws the icon.
/// `name` is what a screen reader says.
pub fn icon_button(
    ui: &egui::Ui,
    painter: &Painter,
    rect: Rect,
    id: Id,
    name: Option<&str>,
    alpha: f32,
) -> Response {
    let response = ui.interact(rect, id, Sense::click());
    if response.hovered() {
        painter.rect_filled(
            rect,
            CornerRadius::same(6),
            Color32::from_white_alpha(25).gamma_multiply(alpha),
        );
    }
    if let Some(name) = name {
        response.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
    }
    response
}

/// A triangle (paused: press to play) or two bars (playing: press to pause).
pub fn play_pause_glyph(painter: &Painter, c: Pos2, paused: bool, color: Color32) {
    if paused {
        // A triangle pointing right.
        painter.add(Shape::convex_polygon(
            vec![
                c + vec2(-6.0, -9.0),
                c + vec2(10.0, 0.0),
                c + vec2(-6.0, 9.0),
            ],
            color,
            Stroke::NONE,
        ));
    } else {
        for dx in [-5.0, 5.0] {
            let r = Rect::from_center_size(c + vec2(dx, 0.0), vec2(4.0, 18.0));
            painter.rect_filled(r, 1.0, color);
        }
    }
}

/// A thin rounded track filled up to `fraction`, with a round knob.
pub fn track(painter: &Painter, rect: Rect, fraction: f32, fill: Color32, empty: Color32) {
    let track = Rect::from_center_size(rect.center(), vec2(rect.width(), 4.0));
    painter.rect_filled(track, 2.0, empty);
    let x = track.left() + track.width() * fraction;
    painter.rect_filled(
        Rect::from_min_max(track.min, pos2(x, track.max.y)),
        2.0,
        fill,
    );
    painter.circle_filled(pos2(x, track.center().y), 6.0, fill);
}

/// The id of the speed list: the bar must stay while it is open, and Esc closes it.
pub fn speed_popup_id() -> Id {
    Id::unique("playback_speed_list")
}

/// "1x", "0,25x": with the language's decimal separator.
pub fn speed_text(speed: f64) -> String {
    format!("{speed}x").replace('.', &t("format.decimal_separator"))
}

/// The button showing the speed (in the accent colour when it is not 1x); a click opens
/// the list of speeds above it. Returns the speed picked there. `name` is its tooltip (the
/// keys differ: a video's arrows are the volume).
pub fn speed_button(
    ui: &egui::Ui,
    painter: &Painter,
    rect: Rect,
    name: &str,
    speed: f64,
    alpha: f32,
    accent: Color32,
) -> Option<f64> {
    let id = ui.scope_id().with("speed_button");
    let response = icon_button(ui, painter, rect, id, Some(name), alpha).on_hover_text(name);
    let color = if speed == 1.0 {
        Color32::from_gray(0xe8)
    } else {
        accent
    };
    painter.text(
        rect.center(),
        Align2::CENTER_CENTER,
        speed_text(speed),
        FontId::proportional(13.0),
        color.gamma_multiply(alpha),
    );
    let mut picked = None;
    egui::Popup::menu(&response)
        .id(speed_popup_id())
        .align(egui::RectAlign::TOP)
        .gap(6.0)
        .show(|ui| {
            ui.set_min_width(56.0);
            ui.spacing_mut().item_spacing = Vec2::new(0.0, 2.0);
            for s in SPEEDS {
                if ui.selectable_label(s == speed, speed_text(s)).clicked() {
                    picked = Some(s);
                }
            }
        });
    picked
}
