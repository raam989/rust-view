//! The playback bar of an animated image: play / pause, previous and next frame, the frame
//! number, a frame slider, the speed and the loop switch.

use eframe::egui::{
    self, Align2, Color32, FontId, Painter, Pos2, Rect, Role, Sense, Shape, Stroke, Vec2,
    WidgetInfo, pos2, vec2,
};

use super::playback_bar as parts;
use crate::i18n::t;

/// The narrowest frame slider worth drawing.
const MIN_SLIDER: f32 = 40.0;

/// What the bar shows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Props {
    /// Frame on screen, from 0.
    pub index: usize,
    pub count: usize,
    pub paused: bool,
    pub looping: bool,
    pub speed: f64,
    /// The slider is being dragged.
    pub scrubbing: bool,
}

/// Something the user asked for on the bar.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Command {
    TogglePause,
    /// One frame forward (+1) or back (-1).
    Step(isize),
    /// The slider shows this frame (from 0); the playback stands until `Release`.
    Seek(usize),
    /// The slider was let go.
    Release,
    SetSpeed(f64),
    ToggleLoop,
}

/// Draws the bar along the bottom of `area` (just above the info bar) and returns what was
/// asked for. `alpha` fades it in and out together with the info bar. The whole bar takes
/// the mouse, so nothing on it reaches the image below.
pub fn show(
    ui: &mut egui::Ui,
    area: Rect,
    bottom_gap: f32,
    props: &Props,
    alpha: f32,
    accent: Color32,
) -> Vec<Command> {
    let mut commands = Vec::new();
    if alpha <= 0.0 {
        return commands;
    }
    let fade = |c: Color32| c.gamma_multiply(alpha);
    let text_color = fade(Color32::from_gray(0xe8));
    let bar = parts::bar_rect(area, bottom_gap);
    let painter = ui.painter_at(bar);
    parts::background(&painter, bar, alpha);
    let id = ui.scope_id().with("animation_controls");
    let mid = bar.center().y;
    ui.interact(bar, id.with("bar"), Sense::click_and_drag());

    let square = |x: f32, size: f32| Rect::from_center_size(pos2(x, mid), Vec2::splat(size));
    let button = |rect: Rect, key: &str, tip: &str| {
        parts::icon_button(ui, &painter, rect, id.with(key), Some(&t(tip)), alpha)
            .on_hover_text(t(tip))
    };

    let play = square(bar.left() + 26.0, 32.0);
    let tip = if props.paused {
        "playback.play"
    } else {
        "playback.pause"
    };
    if button(play, "play", tip).clicked() {
        commands.push(Command::TogglePause);
    }
    parts::play_pause_glyph(&painter, play.center(), props.paused, text_color);

    for (x, key, tip, delta) in [
        (60.0, "prev", "playback.prev_frame", -1),
        (90.0, "next", "playback.next_frame", 1),
    ] {
        let rect = square(bar.left() + x, 28.0);
        if button(rect, key, tip).clicked() {
            commands.push(Command::Step(delta));
        }
        paint_step(&painter, rect.center(), delta as f32, text_color);
    }

    // The frame number, padded to the width of the count: nothing moves while playing.
    // In a tiny window it is left out too, so that the speed button has its place.
    let count = props.count.to_string();
    let counter = format!("{:>w$} / {count}", props.index + 1, w = count.len());
    let galley = painter.layout_no_wrap(counter.clone(), FontId::monospace(12.5), text_color);
    let mut counter_rect =
        Align2::LEFT_CENTER.anchor_size(pos2(bar.left() + 114.0, mid), galley.size());
    let counter_fits = counter_rect.right() + 8.0 <= bar.right() - 10.0 - 48.0;
    if counter_fits {
        painter.galley(counter_rect.min, galley, text_color);
        ui.interact(counter_rect, id.with("counter"), Sense::hover())
            .widget_info(|| WidgetInfo::labeled(Role::Label, true, &counter));
    } else {
        counter_rect.set_right(bar.left() + 104.0);
    }

    // From the right: the loop switch (left out when there is no room), then the speed.
    let mut right = bar.right() - 10.0;
    let loop_fits = counter_fits && right - 28.0 - 6.0 - 48.0 >= counter_rect.right() + 8.0;
    if loop_fits {
        let rect = square(right - 14.0, 28.0);
        if props.looping {
            painter.rect_filled(rect, 6.0, fade(Color32::from_white_alpha(35)));
        }
        let name = t("playback.loop");
        let tip = t(if props.looping {
            "playback.loop_on"
        } else {
            "playback.loop_off"
        });
        let r = parts::icon_button(ui, &painter, rect, id.with("loop"), None, alpha);
        r.widget_info(|| WidgetInfo::selected(Role::Button, true, props.looping, &name));
        if r.on_hover_text(tip).clicked() {
            commands.push(Command::ToggleLoop);
        }
        let color = if props.looping {
            fade(accent)
        } else {
            fade(Color32::from_gray(0x8c))
        };
        paint_loop(&painter, rect.center(), props.looping, color);
        right = rect.left() - 6.0;
    }
    let speed = Rect::from_min_max(pos2(right - 48.0, mid - 12.0), pos2(right, mid + 12.0));
    let name = t("playback.speed");
    if let Some(s) = parts::speed_button(ui, &painter, speed, &name, props.speed, alpha, accent) {
        commands.push(Command::SetSpeed(s));
    }

    // The frame slider takes what is left between the number and the speed.
    let slider = Rect::from_min_max(
        pos2(counter_rect.right() + 16.0, mid - 10.0),
        pos2(speed.left() - 14.0, mid + 10.0),
    );
    if slider.width() >= MIN_SLIDER && props.count > 1 {
        let r = ui.interact(slider, id.with("slider"), Sense::click_and_drag());
        r.widget_info(|| WidgetInfo::labeled(Role::Slider, true, t("playback.slider")));
        let last = (props.count - 1) as f32;
        parts::track(
            &painter,
            slider,
            props.index as f32 / last,
            fade(accent),
            fade(parts::TRACK_EMPTY),
        );
        let held = r.is_pointer_button_down_on();
        if (held || r.clicked())
            && let Some(p) = r.interact_pointer_pos()
        {
            let f = ((p.x - slider.left()) / slider.width()).clamp(0.0, 1.0);
            commands.push(Command::Seek((f * last).round() as usize));
        }
        if r.clicked() || (props.scrubbing && !held) {
            commands.push(Command::Release);
        }
        if r.hovered() || held {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
    } else if props.scrubbing {
        commands.push(Command::Release);
    }
    commands
}

/// "Previous / next frame": a triangle against a bar; `dir` is -1 or 1.
fn paint_step(painter: &Painter, c: Pos2, dir: f32, color: Color32) {
    let at = |x: f32, y: f32| c + vec2(x * dir, y);
    let mut triangle = vec![at(-6.0, -7.0), at(3.0, 0.0), at(-6.0, 7.0)];
    if dir < 0.0 {
        triangle.reverse();
    }
    painter.add(Shape::convex_polygon(triangle, color, Stroke::NONE));
    painter.rect_filled(Rect::from_two_pos(at(4.0, -7.0), at(7.0, 7.0)), 0.5, color);
}

/// Two arrows chasing each other; struck through when looping is off.
fn paint_loop(painter: &Painter, c: Pos2, on: bool, color: Color32) {
    let stroke = Stroke::new(1.6, color);
    for dir in [1.0, -1.0] {
        let at = |x: f32, y: f32| c + vec2(x * dir, y * dir);
        painter.add(Shape::line(
            vec![at(-8.0, 0.0), at(-8.0, -3.0), at(-6.0, -5.0), at(4.0, -5.0)],
            stroke,
        ));
        let head = vec![at(3.0, -8.5), at(8.0, -5.0), at(3.0, -1.5)];
        painter.add(Shape::convex_polygon(head, color, Stroke::NONE));
    }
    if !on {
        painter.line_segment(
            [c + vec2(-8.0, 9.0), c + vec2(8.0, -9.0)],
            Stroke::new(1.8, color),
        );
    }
}

#[cfg(test)]
mod tests;
