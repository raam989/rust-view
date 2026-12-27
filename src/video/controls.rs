//! The playback bar over a video: play / pause, time, seek bar, speed, mute, volume.

use eframe::egui::{
    self, Align2, Color32, FontId, Pos2, Rect, Role, Sense, Shape, Stroke, Vec2, WidgetInfo, pos2,
    vec2,
};

use super::Props;
use crate::i18n::t;
use crate::viewer::playback_bar as parts;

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
    SetSpeed(f64),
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
/// clicked. `alpha` fades it in and out together with the info bar. `offer_speed`: show the
/// speed button (not during a slideshow).
///
/// In a narrow window the seek bar goes first, then the volume slider, then the time; the
/// play, speed and mute buttons stay.
pub fn show(
    ui: &mut egui::Ui,
    area: Rect,
    bottom_gap: f32,
    props: &Props,
    alpha: f32,
    accent: Color32,
    offer_speed: bool,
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
    let id = ui.scope_id().with("video_controls");
    let mid = bar.center().y;

    // Play / pause button.
    let button = Rect::from_center_size(pos2(bar.left() + 26.0, mid), Vec2::splat(32.0));
    let name = t(if props.paused {
        "playback.play"
    } else {
        "playback.pause"
    });
    let r = parts::icon_button(ui, &painter, button, id.with("play"), Some(&name), alpha);
    parts::play_pause_glyph(&painter, button.center(), props.paused, text_color);
    if r.clicked() {
        commands.push(Command::TogglePause);
    }

    // Time text.
    let duration = props.duration.unwrap_or(0.0);
    let time_text = format!("{} / {}", format_time(props.time), format_time(duration));
    let galley = painter.layout_no_wrap(time_text, FontId::monospace(12.5), text_color);
    let time_rect =
        Align2::LEFT_CENTER.anchor_size(pos2(button.right() + 10.0, mid), galley.size());

    // Right end: the speed button, the speaker (click: mute) and a short volume slider.
    let speed_room = if offer_speed { 48.0 + 8.0 } else { 0.0 };
    let volume_fits = time_rect.right() + 8.0 <= bar.right() - 140.0 - speed_room;
    let volume_rect = Rect::from_min_max(
        pos2(bar.right() - 110.0, mid - 10.0),
        pos2(bar.right() - 16.0, mid + 10.0),
    );
    let speaker_x = if volume_fits {
        volume_rect.left() - 18.0
    } else {
        bar.right() - 24.0
    };
    let speaker = Rect::from_center_size(pos2(speaker_x, mid), Vec2::splat(24.0));
    let time_fits = time_rect.right() + 8.0 <= speaker.left() - speed_room;
    if time_fits {
        painter.galley(time_rect.min, galley, text_color);
    }

    let r = ui.interact(speaker, id.with("mute"), Sense::click());
    r.widget_info(|| WidgetInfo::selected(Role::Button, true, props.muted, t("video.mute")));
    paint_speaker(&painter, speaker.center(), props.muted, text_color);
    if r.clicked() {
        commands.push(Command::ToggleMute);
    }
    if volume_fits {
        let level = if props.muted {
            0.0
        } else {
            (props.volume / 100.0).clamp(0.0, 1.0) as f32
        };
        let r = ui.interact(volume_rect, id.with("volume"), Sense::click_and_drag());
        r.widget_info(|| WidgetInfo::labeled(Role::Slider, true, t("video.volume")));
        parts::track(
            &painter,
            volume_rect,
            level,
            fade(accent),
            fade(parts::TRACK_EMPTY),
        );
        if (r.dragged() || r.clicked())
            && let Some(p) = r.interact_pointer_pos()
        {
            let f = ((p.x - volume_rect.left()) / volume_rect.width()).clamp(0.0, 1.0);
            commands.push(Command::SetVolume(f as f64 * 100.0));
        }
    }

    let mut left_of_seek = speaker.left() - 16.0;
    if offer_speed {
        let right = speaker.left() - 8.0;
        let speed = Rect::from_min_max(pos2(right - 48.0, mid - 12.0), pos2(right, mid + 12.0));
        let name = t("playback.speed_video");
        if let Some(s) = parts::speed_button(ui, &painter, speed, &name, props.speed, alpha, accent)
        {
            commands.push(Command::SetSpeed(s));
        }
        left_of_seek = speed.left() - 14.0;
    }

    // Seek bar between the time and the buttons on the right.
    let seek = Rect::from_min_max(
        pos2(time_rect.right() + 16.0, mid - 10.0),
        pos2(left_of_seek, mid + 10.0),
    );
    if volume_fits && seek.width() > 20.0 && duration > 0.0 {
        let r = ui.interact(seek, id.with("seek"), Sense::click_and_drag());
        r.widget_info(|| WidgetInfo::labeled(Role::Slider, true, t("video.seek")));
        let played = (props.time / duration).clamp(0.0, 1.0) as f32;
        parts::track(
            &painter,
            seek,
            played,
            fade(accent),
            fade(parts::TRACK_EMPTY),
        );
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
    use super::*;
    use crate::i18n::test_language;
    use crate::viewer::info_bar;

    fn props(time: f64) -> Props {
        Props {
            time,
            duration: Some(3723.0),
            volume: 80.0,
            loaded: true,
            ..Props::default()
        }
    }

    /// Draws the bar in a `width` wide window, with `events`: the commands and the named
    /// widgets.
    fn frame(
        ctx: &egui::Context,
        width: f32,
        props: &Props,
        offer_speed: bool,
        events: Vec<egui::Event>,
    ) -> (Vec<Command>, Vec<(String, Rect)>) {
        let area = Rect::from_min_size(Pos2::ZERO, vec2(width, 500.0));
        let input = egui::RawInput {
            screen_rect: Some(area),
            events,
            ..Default::default()
        };
        let mut commands = Vec::new();
        let mut output = ctx.run_ui(input, |ui| {
            commands = show(
                ui,
                area,
                info_bar::HEIGHT,
                props,
                1.0,
                Color32::LIGHT_BLUE,
                offer_speed,
            );
        });
        output.textures_delta.clear();
        let mut widgets = Vec::new();
        for (_, node) in output
            .platform_output
            .accesskit_update
            .into_iter()
            .flat_map(|u| u.nodes)
        {
            if let (Some(name), Some(b)) = (node.label().or_else(|| node.value()), node.bounds()) {
                let rect = Rect::from_min_max(
                    pos2(b.x0 as f32, b.y0 as f32),
                    pos2(b.x1 as f32, b.y1 as f32),
                );
                widgets.push((name.to_owned(), rect));
            }
        }
        (commands, widgets)
    }

    fn context() -> egui::Context {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        ctx
    }

    /// The widgets once the layout has settled.
    fn look(ctx: &egui::Context, width: f32, offer: bool) -> Vec<(String, Rect)> {
        for _ in 0..2 {
            frame(ctx, width, &props(1.0), offer, Vec::new());
        }
        frame(ctx, width, &props(1.0), offer, Vec::new()).1
    }

    fn click(ctx: &egui::Context, width: f32, name: &str) -> Vec<Command> {
        let at = look(ctx, width, true)
            .into_iter()
            .find(|(n, _)| n == name)
            .unwrap_or_else(|| panic!("no {name}"))
            .1
            .center();
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let mut commands = Vec::new();
        for events in [
            vec![egui::Event::PointerMoved(at)],
            vec![button(true)],
            vec![button(false)],
            Vec::new(),
        ] {
            commands.extend(frame(ctx, width, &props(1.0), true, events).0);
        }
        commands
    }

    #[test]
    fn the_buttons_and_the_speed_list_give_their_commands() {
        test_language::set("en");
        let ctx = context();
        assert_eq!(
            click(&ctx, 800.0, &t("playback.pause")),
            [Command::TogglePause]
        );
        assert_eq!(click(&ctx, 800.0, &t("video.mute")), [Command::ToggleMute]);
        assert_eq!(click(&ctx, 800.0, &t("playback.speed_video")), []);
        assert!(egui::Popup::is_id_open(&ctx, parts::speed_popup_id()));
        assert_eq!(
            click(&ctx, 800.0, &parts::speed_text(1.5)),
            [Command::SetSpeed(1.5)]
        );
        assert!(!egui::Popup::is_any_open(&ctx));
    }

    #[test]
    fn nothing_overlaps_at_any_width_in_any_language() {
        for lang in ["en", "hu", "de"] {
            test_language::set(lang);
            for offer in [true, false] {
                for width in [300.0, 360.0, 400.0, 500.0, 800.0, 1280.0] {
                    let ctx = context();
                    let widgets = look(&ctx, width, offer);
                    let bar = parts::bar_rect(
                        Rect::from_min_size(Pos2::ZERO, vec2(width, 500.0)),
                        info_bar::HEIGHT,
                    );
                    for (i, (name, a)) in widgets.iter().enumerate() {
                        if !bar.intersects(*a) || a.height() > parts::HEIGHT {
                            continue;
                        }
                        assert!(bar.contains_rect(*a), "{width}: {name} outside: {a}");
                        for (other, b) in &widgets[i + 1..] {
                            assert!(
                                b.height() > parts::HEIGHT || !a.shrink(0.5).intersects(*b),
                                "{lang} {width}: {name} {a} over {other} {b}"
                            );
                        }
                    }
                    let has = |key: &str| widgets.iter().any(|(n, _)| *n == t(key));
                    assert!(has("playback.pause") && has("video.mute"), "{width}");
                    assert_eq!(has("playback.speed_video"), offer, "{lang} {width}");
                    if width >= 500.0 {
                        assert!(has("video.seek") && has("video.volume"), "{width}");
                    }
                }
            }
        }
        // The seek bar goes first, the volume slider after it.
        test_language::set("en");
        let ctx = context();
        let widgets = look(&ctx, 300.0, true);
        let has = |key: &str| widgets.iter().any(|(n, _)| *n == t(key));
        assert!(!has("video.seek") && !has("video.volume"));
    }

    #[test]
    fn times_are_short_and_readable() {
        assert_eq!(format_time(0.0), "0:00");
        assert_eq!(format_time(65.9), "1:05");
        assert_eq!(format_time(3723.0), "1:02:03");
        assert_eq!(format_time(-3.0), "0:00");
        assert_eq!(format_time(f64::NAN), "0:00");
    }
}
