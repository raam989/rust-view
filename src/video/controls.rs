//! The playback bar over a video: play / pause, time, seek bar, mute, volume.

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Pos2, Rect, Sense, Shape, Stroke, Vec2, pos2, vec2,
};

use super::Props;

/// Height of the bar in points.
pub const HEIGHT: f32 = 44.0;

/// Something the user asked for on the bar.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Command {
    TogglePause,
    /// Jump to this time (seconds); `exact` once the mouse is released.
    SeekTo {
        seconds: f64,
        exact: bool,
    },
    ToggleMute,
    SetVolume(f64),
}

/// "1:05" or "1:02:03" for a time in seconds.
pub fn format_time(seconds: f64) -> String {
    let s = if seconds.is_finite() {
        seconds.max(0.0) as u64
    } else {
        0
    };
    let (h, m, s) = (s / 3600, s / 60 % 60, s % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// Draws the bar along the bottom of `area` (just above the info bar) and returns what was
/// clicked. `alpha` fades it in and out together with the info bar.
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
    let accent = fade(accent);
    let bar = Rect::from_min_max(
        pos2(area.left(), area.bottom() - bottom_gap - HEIGHT),
        pos2(area.right(), area.bottom() - bottom_gap),
    );
    let painter = ui.painter_at(bar);
    painter.rect_filled(bar, 0.0, fade(Color32::from_black_alpha(150)));
    let id = ui.scope_id().with("video_controls");
    let mid = bar.center().y;

    // Play / pause button.
    let button = Rect::from_center_size(pos2(bar.left() + 26.0, mid), Vec2::splat(32.0));
    let r = ui.interact(button, id.with("play"), Sense::click());
    if r.hovered() {
        painter.rect_filled(
            button,
            CornerRadius::same(6),
            fade(Color32::from_white_alpha(25)),
        );
    }
    if props.paused {
        // A triangle pointing right.
        let c = button.center();
        painter.add(Shape::convex_polygon(
            vec![
                c + vec2(-6.0, -9.0),
                c + vec2(10.0, 0.0),
                c + vec2(-6.0, 9.0),
            ],
            text_color,
            Stroke::NONE,
        ));
    } else {
        for dx in [-5.0, 5.0] {
            let r = Rect::from_center_size(button.center() + vec2(dx, 0.0), vec2(4.0, 18.0));
            painter.rect_filled(r, 1.0, text_color);
        }
    }
    if r.clicked() {
        commands.push(Command::TogglePause);
    }

    // Time text.
    let duration = props.duration.unwrap_or(0.0);
    let time_text = format!("{} / {}", format_time(props.time), format_time(duration));
    let font = FontId::monospace(12.5);
    let time_pos = pos2(button.right() + 10.0, mid);
    let time_rect = painter.text(time_pos, Align2::LEFT_CENTER, time_text, font, text_color);

    // Volume: speaker (click: mute) and a short slider at the right end.
    let volume_rect = Rect::from_min_max(
        pos2(bar.right() - 110.0, mid - 10.0),
        pos2(bar.right() - 16.0, mid + 10.0),
    );
    let speaker = Rect::from_center_size(pos2(volume_rect.left() - 18.0, mid), Vec2::splat(24.0));
    let r = ui.interact(speaker, id.with("mute"), Sense::click());
    paint_speaker(&painter, speaker.center(), props.muted, text_color);
    if r.clicked() {
        commands.push(Command::ToggleMute);
    }
    let level = if props.muted {
        0.0
    } else {
        (props.volume / 100.0).clamp(0.0, 1.0) as f32
    };
    let r = ui.interact(volume_rect, id.with("volume"), Sense::click_and_drag());
    paint_track(
        &painter,
        volume_rect,
        level,
        accent,
        fade(Color32::from_gray(90)),
    );
    if (r.dragged() || r.clicked())
        && let Some(p) = r.interact_pointer_pos()
    {
        let f = ((p.x - volume_rect.left()) / volume_rect.width()).clamp(0.0, 1.0);
        commands.push(Command::SetVolume(f as f64 * 100.0));
    }

    // Seek bar between the time and the speaker.
    let seek = Rect::from_min_max(
        pos2(time_rect.right() + 16.0, mid - 10.0),
        pos2(speaker.left() - 16.0, mid + 10.0),
    );
    if seek.width() > 20.0 && duration > 0.0 {
        let r = ui.interact(seek, id.with("seek"), Sense::click_and_drag());
        let played = (props.time / duration).clamp(0.0, 1.0) as f32;
        paint_track(&painter, seek, played, accent, fade(Color32::from_gray(90)));
        let released = r.drag_stopped() || r.clicked();
        if (r.dragged() || released)
            && let Some(p) = r.interact_pointer_pos()
        {
            let f = ((p.x - seek.left()) / seek.width()).clamp(0.0, 1.0) as f64;
            commands.push(Command::SeekTo {
                seconds: f * duration,
                exact: released,
            });
        }
        if r.hovered() || r.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
    }
    commands
}

/// A thin rounded track filled up to `fraction`, with a round knob.
fn paint_track(painter: &egui::Painter, rect: Rect, fraction: f32, fill: Color32, empty: Color32) {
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

/// A small loudspeaker; crossed out when muted.
fn paint_speaker(painter: &egui::Painter, c: Pos2, muted: bool, color: Color32) {
    painter.add(Shape::convex_polygon(
        vec![
            c + vec2(-8.0, -3.0),
            c + vec2(-4.0, -3.0),
            c + vec2(1.0, -8.0),
            c + vec2(1.0, 8.0),
            c + vec2(-4.0, 3.0),
            c + vec2(-8.0, 3.0),
        ],
        color,
        Stroke::NONE,
    ));
    let stroke = Stroke::new(1.5, color);
    if muted {
        painter.line_segment([c + vec2(4.0, -4.0), c + vec2(10.0, 4.0)], stroke);
        painter.line_segment([c + vec2(4.0, 4.0), c + vec2(10.0, -4.0)], stroke);
    } else {
        painter.add(Shape::Path(egui::epaint::PathShape::line(
            (0..=8)
                .map(|i| {
                    let a = -0.9 + 1.8 * i as f32 / 8.0;
                    c + vec2(3.0 + 6.0 * a.cos(), 6.0 * a.sin())
                })
                .collect(),
            stroke,
        )));
    }
}

#[cfg(test)]
mod tests {
    use super::format_time;

    #[test]
    fn times_are_short_and_readable() {
        assert_eq!(format_time(0.0), "0:00");
        assert_eq!(format_time(65.9), "1:05");
        assert_eq!(format_time(3723.0), "1:02:03");
        assert_eq!(format_time(-3.0), "0:00");
        assert_eq!(format_time(f64::NAN), "0:00");
    }
}
