//! The animation's bar without a window: egui lays it out over a stand-in for the image
//! and gets pointer events as it would from the system.

use eframe::egui::{self, Event, Modifiers, PointerButton, Pos2, Rect, Sense, pos2, vec2};

use super::{Command, Props, show};
use crate::i18n::{t, test_language};
use crate::viewer::info_bar;
use crate::viewer::playback_bar::{self, speed_text};

const PROPS: Props = Props {
    index: 0,
    count: 120,
    paused: false,
    looping: true,
    speed: 1.0,
    scrubbing: false,
};

struct Bar {
    ctx: egui::Context,
    props: Props,
    width: f32,
    time: f64,
}

#[derive(Default)]
struct Shown {
    commands: Vec<Command>,
    widgets: Vec<(String, Rect)>,
    /// The image under the bar got a click, a double click or a drag.
    image_hit: bool,
}

impl Bar {
    fn new(width: f32) -> Self {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        Self {
            ctx,
            props: PROPS,
            width,
            time: 0.0,
        }
    }

    fn area(&self) -> Rect {
        Rect::from_min_size(Pos2::ZERO, vec2(self.width, 500.0))
    }

    fn frame(&mut self, events: Vec<Event>) -> Shown {
        self.time += 0.05;
        let area = self.area();
        let input = egui::RawInput {
            screen_rect: Some(area),
            time: Some(self.time),
            events,
            ..Default::default()
        };
        let mut shown = Shown::default();
        let props = self.props;
        let mut output = self.ctx.run_ui(input, |ui| {
            let image = ui.interact(area, ui.scope_id().with("image"), Sense::click_and_drag());
            shown.image_hit = image.clicked()
                || image.double_clicked()
                || image.dragged()
                || image.secondary_clicked();
            shown.commands = show(
                ui,
                area,
                info_bar::HEIGHT,
                &props,
                1.0,
                egui::Color32::LIGHT_BLUE,
            );
        });
        // There is no screen to upload the font textures to.
        output.textures_delta.clear();
        if let Some(update) = output.platform_output.accesskit_update {
            for (_, node) in update.nodes {
                let name = node.label().or_else(|| node.value());
                if let (Some(name), Some(b)) = (name, node.bounds()) {
                    let rect = Rect::from_min_max(
                        pos2(b.x0 as f32, b.y0 as f32),
                        pos2(b.x1 as f32, b.y1 as f32),
                    );
                    shown.widgets.push((name.to_owned(), rect));
                }
            }
        }
        shown
    }

    /// The widgets after the layout has settled.
    fn look(&mut self) -> Vec<(String, Rect)> {
        self.frame(Vec::new());
        self.frame(Vec::new());
        self.frame(Vec::new()).widgets
    }

    fn find(&mut self, name: &str) -> Option<Rect> {
        self.look()
            .into_iter()
            .find(|(n, _)| n == name)
            .map(|(_, r)| r)
    }

    /// Frames with these events one after another: the commands, and whether the image
    /// below noticed anything.
    fn play(&mut self, events: Vec<Event>) -> (Vec<Command>, bool) {
        let mut commands = Vec::new();
        let mut hit = false;
        for events in events.into_iter().map(|e| vec![e]).chain([Vec::new()]) {
            let shown = self.frame(events);
            commands.extend(shown.commands);
            hit |= shown.image_hit;
        }
        (commands, hit)
    }

    fn click(&mut self, name: &str) -> Vec<Command> {
        let at = self
            .find(name)
            .unwrap_or_else(|| panic!("no {name}"))
            .center();
        let (commands, hit) = self.play(click_at(at, PointerButton::Primary));
        assert!(!hit, "{name}: the click reached the image");
        commands
    }
}

fn button(pos: Pos2, button: PointerButton, pressed: bool) -> Event {
    Event::PointerButton {
        pos,
        button,
        pressed,
        modifiers: Modifiers::NONE,
    }
}

fn click_at(at: Pos2, b: PointerButton) -> Vec<Event> {
    vec![
        Event::PointerMoved(at),
        button(at, b, true),
        button(at, b, false),
    ]
}

#[test]
fn the_buttons_give_their_commands() {
    test_language::set("en");
    let mut bar = Bar::new(800.0);
    assert_eq!(bar.click(&t("playback.pause")), [Command::TogglePause]);
    bar.props.paused = true;
    assert_eq!(bar.click(&t("playback.play")), [Command::TogglePause]);
    assert_eq!(bar.click(&t("playback.prev_frame")), [Command::Step(-1)]);
    assert_eq!(bar.click(&t("playback.next_frame")), [Command::Step(1)]);
    assert_eq!(bar.click(&t("playback.loop")), [Command::ToggleLoop]);
}

#[test]
fn the_speed_list_opens_above_the_button_and_picks() {
    for lang in ["en", "hu"] {
        test_language::set(lang);
        let mut bar = Bar::new(400.0);
        let at = bar.find(&t("playback.speed")).unwrap();
        assert_eq!(bar.click(&t("playback.speed")), []);
        assert!(egui::Popup::is_id_open(
            &bar.ctx,
            playback_bar::speed_popup_id()
        ));
        for speed in crate::viewer::animation::SPEEDS {
            let item = bar.find(&speed_text(speed)).expect("listed");
            // (The button shows "1x" too.)
            if speed != 1.0 {
                assert!(item.bottom() <= at.top(), "{speed} below the button");
                assert!(bar.area().contains_rect(item), "{speed} outside: {item}");
            }
        }
        let half = speed_text(0.5);
        assert_eq!(half, if lang == "hu" { "0,5x" } else { "0.5x" });
        assert_eq!(bar.click(&half), [Command::SetSpeed(0.5)]);
        assert!(!egui::Popup::is_any_open(&bar.ctx));
    }
}

#[test]
fn the_slider_seeks_and_releases() {
    test_language::set("en");
    let mut bar = Bar::new(800.0);
    let slider = bar.find(&t("playback.slider")).unwrap();
    let start = pos2(slider.left() + 1.0, slider.center().y);
    let end = pos2(slider.right() + 200.0, slider.center().y - 100.0);

    // A click: there and let go.
    let (commands, hit) = bar.play(click_at(slider.center(), PointerButton::Primary));
    assert!(commands.contains(&Command::Seek(60)), "{commands:?}");
    assert_eq!(commands.last(), Some(&Command::Release));
    assert!(!hit);

    // A drag that leaves the bar still belongs to the slider.
    let mut commands = bar
        .play(vec![
            Event::PointerMoved(start),
            button(start, PointerButton::Primary, true),
        ])
        .0;
    assert!(commands.contains(&Command::Seek(0)), "{commands:?}");
    assert!(!commands.contains(&Command::Release));
    bar.props.scrubbing = true;
    let (dragged, hit) = bar.play(vec![Event::PointerMoved(end)]);
    assert_eq!(dragged.last(), Some(&Command::Seek(119)), "{dragged:?}");
    assert!(!hit);
    commands = bar.play(vec![button(end, PointerButton::Primary, false)]).0;
    assert!(commands.contains(&Command::Release), "{commands:?}");
}

#[test]
fn nothing_on_the_bar_reaches_the_image() {
    test_language::set("en");
    let mut bar = Bar::new(800.0);
    bar.look();
    // An empty spot of the bar: between the counter and the slider.
    let slider = bar.find(&t("playback.slider")).unwrap();
    let spot = pos2(slider.left() - 8.0, slider.center().y);
    for b in [
        PointerButton::Primary,
        PointerButton::Secondary,
        PointerButton::Middle,
    ] {
        // Twice: a double click too.
        for _ in 0..2 {
            let (commands, hit) = bar.play(click_at(spot, b));
            assert_eq!(commands, []);
            assert!(!hit, "{b:?}");
        }
        let (_, hit) = bar.play(vec![
            Event::PointerMoved(spot),
            button(spot, b, true),
            Event::PointerMoved(spot - vec2(0.0, 150.0)),
            button(spot - vec2(0.0, 150.0), b, false),
        ]);
        assert!(!hit, "{b:?} drag");
    }
    // Above the bar the image gets the mouse as before.
    let above = pos2(spot.x, 100.0);
    assert!(bar.play(click_at(above, PointerButton::Primary)).1);
}

fn check_layout(widgets: &[(String, Rect)], area: Rect) {
    let bar = playback_bar::bar_rect(area, info_bar::HEIGHT);
    let inside: Vec<_> = widgets
        .iter()
        .filter(|(_, r)| bar.intersects(*r) && r.height() <= playback_bar::HEIGHT)
        .collect();
    for (i, (name, a)) in inside.iter().enumerate() {
        assert!(bar.expand(0.5).contains_rect(*a), "{name} outside: {a}");
        for (other, b) in &inside[i + 1..] {
            assert!(!a.shrink(0.5).intersects(*b), "{name} {a} over {other} {b}");
        }
    }
}

#[test]
fn nothing_overlaps_at_any_width_in_any_language() {
    for lang in ["en", "hu", "de"] {
        test_language::set(lang);
        for width in [220.0, 280.0, 340.0, 400.0, 800.0, 1280.0] {
            let mut bar = Bar::new(width);
            bar.props.count = 3200;
            bar.props.speed = 0.25;
            let widgets = bar.look();
            check_layout(&widgets, bar.area());
            let has = |key: &str| widgets.iter().any(|(n, _)| *n == t(key));
            for key in ["playback.pause", "playback.next_frame", "playback.speed"] {
                assert!(has(key), "{lang} {width}: no {key}");
            }
            if width >= 400.0 {
                assert!(has("playback.slider") && has("playback.loop"), "{width}");
            }
        }
    }
    // The slider goes first, the loop switch after it.
    test_language::set("en");
    let mut bar = Bar::new(300.0);
    assert!(bar.find(&t("playback.slider")).is_none());
    assert!(bar.find(&t("playback.loop")).is_some());
    let mut bar = Bar::new(220.0);
    assert!(bar.find(&t("playback.loop")).is_none());
}

#[test]
fn nothing_moves_while_playing() {
    test_language::set("en");
    let mut bar = Bar::new(400.0);
    bar.props.count = 120;
    let places = |bar: &mut Bar| {
        let mut all: Vec<Rect> = bar.look().into_iter().map(|(_, r)| r).collect();
        all.sort_by(|a, b| a.min.x.total_cmp(&b.min.x));
        all
    };
    let first = places(&mut bar);
    for index in [9, 99, 119] {
        bar.props.index = index;
        assert_eq!(places(&mut bar), first, "frame {index}");
    }
}
