//! The two layouts of the toolbar, run without a window: egui lays them out and gets
//! pointer events as it would from the system.

use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{self, Event, Modifiers, PointerButton, Pos2, Rect, Sense, pos2, vec2};

use super::row::{self, Control};
use super::{Command, TOP_HEIGHT, TOP_MARGIN, Toolbar, show, show_top, take_escape};
use crate::decode::Orientation;
use crate::editor::draw_tool::{DrawEvent, DrawSettings, PaintTool, TextDraft};
use crate::editor::effect_tool::EffectSettings;
use crate::editor::effects::EffectKind;
use crate::editor::ops::Op;
use crate::editor::overlay::Mapping;
use crate::editor::pixels::{Pixels, PxRect};
use crate::editor::{Editor, Tool};
use crate::i18n::{t, test_language};
use crate::settings::PanelPosition;
use crate::viewer::view::{Frame, View};

const WINDOW: [f32; 2] = [1000.0, 700.0];

/// An editor with its toolbar in a window that does not exist.
struct App {
    ctx: egui::Context,
    editor: Editor,
    lossless: bool,
    draw: DrawSettings,
    effects: EffectSettings,
    collapsed: bool,
    position: PanelPosition,
    window: [f32; 2],
    time: f64,
}

/// What one frame gave.
struct Shown {
    /// The space left for the image.
    area: Rect,
    map: Mapping,
    commands: Vec<Command>,
    events: Vec<DrawEvent>,
    /// Every named widget on screen, as a screen reader would get it.
    widgets: Vec<(String, Rect)>,
}

impl App {
    fn new(name: &str) -> Self {
        let dir = crate::files::tests::test_dir(name);
        let file = dir.join("a.png");
        image::RgbaImage::from_fn(200, 120, |x, y| image::Rgba([x as u8, y as u8, 5, 255]))
            .save(&file)
            .unwrap();
        let mut app = Self {
            ctx: egui::Context::default(),
            editor: Editor::open(file, None, 64 << 20),
            lossless: false,
            draw: DrawSettings::default(),
            effects: EffectSettings::default(),
            collapsed: false,
            position: PanelPosition::Left,
            window: WINDOW,
            time: 0.0,
        };
        app.ctx.enable_accesskit();
        app.settle();
        app
    }

    /// Waits for the background work of the editor.
    fn settle(&mut self) {
        let start = Instant::now();
        while self.editor.busy() || !self.editor.ready() {
            self.editor.poll(&self.ctx);
            assert!(start.elapsed() < Duration::from_secs(20), "editor stuck");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// One frame: the panel in its position, then the canvas with the tool's mouse input.
    fn frame(&mut self, events: Vec<Event>) -> Shown {
        self.time += 0.1;
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.window.into())),
            time: Some(self.time),
            events,
            ..Default::default()
        };
        let ctx = self.ctx.clone();
        let mut shown = None;
        let mut output = ctx.run_ui(input, |ui| {
            let palette = crate::theme::theme_for("VD", "dark", true).palette;
            let commands = match self.position {
                PanelPosition::Left => {
                    egui::Panel::left("edit_panel")
                        .exact_size(240.0)
                        .show(ui, |ui| {
                            show(
                                ui,
                                &mut self.editor,
                                &mut self.lossless,
                                &mut self.draw,
                                &mut self.effects,
                                &palette,
                                &mut self.collapsed,
                            )
                        })
                        .inner
                }
                PanelPosition::Top => {
                    egui::Panel::top("edit_top")
                        .exact_size(TOP_HEIGHT)
                        .frame(egui::Frame::new().inner_margin(TOP_MARGIN))
                        .show(ui, |ui| {
                            show_top(
                                ui,
                                &mut self.editor,
                                &mut self.lossless,
                                &mut self.draw,
                                &mut self.effects,
                                &palette,
                            )
                        })
                        .inner
                }
            };
            let area = ui.available_rect_before_wrap();
            let response = ui.interact(area, ui.scope_id().with("canvas"), Sense::click_and_drag());
            let [w, h] = self.editor.size().unwrap();
            let frame = Frame {
                area,
                image: vec2(w as f32, h as f32),
                pixels_per_point: 1.0,
                enlarge: false,
                fit_limit: 1.0,
            };
            let view = View::default();
            let map = Mapping {
                image_rect: view.image_rect(&frame),
                scale: view.scale(&frame),
            };
            let size = [w, h];
            let ctx = ui.ctx().clone();
            let mut events = Vec::new();
            match self.editor.tool {
                tool if tool.selects() => {
                    crate::editor::overlay::crop_input(
                        &ctx,
                        &response,
                        map,
                        &mut self.editor.crop,
                        size,
                        None,
                        false,
                        false,
                        (tool != Tool::Crop).then_some(area),
                    );
                }
                Tool::Paint(tool) => {
                    events = crate::editor::draw_tool::input(
                        &ctx,
                        &response,
                        map,
                        &mut self.editor,
                        tool,
                        &mut self.draw,
                        false,
                    );
                }
                _ => {}
            }
            shown = Some(Shown {
                area,
                map,
                commands,
                events,
                widgets: Vec::new(),
            });
        });
        // There is no screen to upload the font textures to.
        output.textures_delta.clear();
        let mut shown = shown.expect("the frame ran");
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
    fn look(&mut self) -> Shown {
        self.frame(Vec::new());
        self.frame(Vec::new());
        self.frame(Vec::new())
    }

    fn find(&mut self, name: &str) -> Option<Rect> {
        let widgets = self.look().widgets;
        widgets.iter().find(|(n, _)| n == name).map(|&(_, r)| r)
    }

    /// Clicks the widget with this name; returns the commands it gave.
    fn click(&mut self, name: &str) -> Vec<Command> {
        let at = self
            .find(name)
            .unwrap_or_else(|| panic!("no {name}"))
            .center();
        let button = |pressed| Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        let mut commands = self.frame(vec![Event::PointerMoved(at)]).commands;
        for events in [vec![button(true)], vec![button(false)], Vec::new()] {
            commands.extend(self.frame(events).commands);
        }
        commands
    }

    /// Does what the app does with these commands.
    fn run(&mut self, commands: &[Command]) {
        for &command in commands {
            match command {
                Command::Crop => {
                    let size = self.editor.size().unwrap();
                    let r = self.editor.crop.px(size).unwrap();
                    self.editor.apply(Op::Crop(r));
                }
                Command::ApplyEffect => {
                    let Tool::Effect(kind) = self.editor.tool else {
                        panic!("no effect tool");
                    };
                    let effect = self.effects.effect(kind, Some(&self.editor.effect.logo));
                    self.editor.tool = Tool::Crop;
                    self.editor.apply(Op::Effect(Arc::new(effect)));
                }
                other => panic!("{other:?}"),
            }
        }
        self.settle();
    }

    /// Drags from one image point to another, as the mouse would on the screen.
    fn drag(&mut self, from: [f32; 2], to: [f32; 2]) -> Vec<DrawEvent> {
        // A new layout needs a frame before it can be aimed at.
        self.frame(Vec::new());
        let map = self.frame(Vec::new()).map;
        let screen = |p: [f32; 2]| map.image_rect.min + vec2(p[0], p[1]) * map.scale;
        let (a, b) = (screen(from), screen(to));
        let middle = a + (b - a) * 0.5;
        let button = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        let mut out = Vec::new();
        for events in [
            vec![Event::PointerMoved(a)],
            vec![button(a, true)],
            vec![Event::PointerMoved(middle)],
            vec![Event::PointerMoved(b)],
            vec![button(b, false)],
            Vec::new(),
        ] {
            out.extend(self.frame(events).events);
        }
        out
    }

    fn pixels(&self) -> Arc<Pixels> {
        self.editor.current().expect("an image")
    }
}

#[test]
fn switching_the_layout_keeps_the_editor() {
    let mut app = App::new("toolbar-switch");
    app.editor
        .apply(Op::Turn(crate::decode::Orientation::Rotate90));
    app.settle();
    let selection = PxRect {
        x: 10,
        y: 20,
        w: 30,
        h: 40,
    };
    app.editor
        .crop
        .set_px(selection, app.editor.size().unwrap(), None);
    app.editor.tool = Tool::Paint(PaintTool::Text);
    app.editor.draw.text = Some(TextDraft::new([5.0, 5.0], "text in progress"));
    for position in [PanelPosition::Left, PanelPosition::Top, PanelPosition::Left] {
        app.position = position;
        app.frame(Vec::new());
        let shown = app.frame(Vec::new());
        assert!(shown.commands.is_empty(), "{position:?}");
        assert_eq!(app.editor.tool, Tool::Paint(PaintTool::Text));
        assert_eq!(
            app.editor.crop.px(app.editor.size().unwrap()),
            Some(selection)
        );
        assert_eq!(
            app.editor.draw.text.as_ref().map(|d| d.text.as_str()),
            Some("text in progress")
        );
        let history = app.editor.history().unwrap();
        assert!(history.can_undo() && !history.can_redo() && app.editor.dirty());
    }
}

/// Every tool and effect.
fn all_tools() -> Vec<Tool> {
    let straighten = Tool::Straighten {
        degrees: 3.0,
        auto_crop: true,
    };
    [Tool::Crop, straighten]
        .into_iter()
        .chain(
            [
                EffectKind::Adjust,
                EffectKind::Sharpen,
                EffectKind::Blur,
                EffectKind::ColorDepth,
                EffectKind::Watermark,
            ]
            .map(Tool::Effect),
        )
        .chain(PaintTool::ALL.map(Tool::Paint))
        .collect()
}

#[test]
fn the_top_panel_has_one_height_for_every_tool() {
    test_language::set("hu");
    let mut app = App::new("toolbar-height");
    app.position = PanelPosition::Top;
    app.draw.recent = vec![[1, 2, 3]; 8];
    let mut tops = Vec::new();
    for width in [1000.0, 1440.0] {
        app.window = [width, 700.0];
        for tool in all_tools() {
            app.editor.tool = tool;
            tops.push(app.look().area.top());
            // With the More window open, where there is one.
            app.editor.more = Some(tool);
            let shown = app.look();
            assert_eq!(shown.area.bottom(), 700.0);
            tops.push(shown.area.top());
        }
    }
    // While an edit runs the spinner shows.
    app.editor.tool = Tool::Crop;
    app.editor
        .apply(Op::Turn(crate::decode::Orientation::Rotate90));
    assert!(app.editor.busy());
    tops.push(app.frame(Vec::new()).area.top());
    assert!(tops.iter().all(|&t| t == tops[0]), "{tops:?}");
    // The panel's separator line may take a point of its own.
    assert!((tops[0] - TOP_HEIGHT).abs() <= 1.0, "{tops:?}");
}

/// The widgets of the second row, left to right.
fn second_row(shown: &Shown) -> Vec<(String, Rect)> {
    let mut row: Vec<_> = shown
        .widgets
        .iter()
        .filter(|(n, r)| {
            // Nameless nodes are the insides of a text box.
            !n.is_empty() && r.center().y > 38.0 && r.bottom() <= TOP_HEIGHT && r.width() < 600.0
        })
        .cloned()
        .collect();
    row.sort_by(|a, b| a.1.left().total_cmp(&b.1.left()));
    // A shortened label is reported with and without the cut.
    row.dedup_by_key(|(_, r)| *r);
    row
}

#[test]
fn the_actions_stay_in_the_window_and_nothing_overlaps() {
    for lang in ["en", "hu", "de"] {
        test_language::set(lang);
        let mut app = App::new(&format!("toolbar-actions-{lang}"));
        app.position = PanelPosition::Top;
        app.draw.recent = vec![[1, 2, 3]; 8];
        app.draw.text_background = true;
        for width in [1000.0, 1440.0] {
            app.window = [width, 700.0];
            for tool in all_tools() {
                app.editor.tool = tool;
                let shown = app.look();
                let row = second_row(&shown);
                let case = format!("{lang} {width} {tool:?}");
                for (name, rect) in &row {
                    assert!(rect.right() <= width, "{case}: {name} {rect:?}");
                }
                for pair in row.windows(2) {
                    assert!(
                        pair[0].1.right() <= pair[1].1.left() + 0.5,
                        "{case}: {pair:?}"
                    );
                }
                if matches!(tool, Tool::Straighten { .. } | Tool::Effect(_)) {
                    for key in ["edit.apply", "files.cancel"] {
                        let name = t(key);
                        assert!(row.iter().any(|(n, _)| *n == name), "{case}: no {name}");
                    }
                }
            }
        }
    }
}

#[test]
fn the_actions_are_a_little_after_the_options() {
    test_language::set("hu");
    let mut app = App::new("toolbar-near");
    app.position = PanelPosition::Top;
    app.window = [1920.0, 900.0];
    for (tool, first) in [
        (Tool::Crop, "edit.crop"),
        (Tool::Effect(EffectKind::Adjust), "edit.reset"),
        (Tool::Effect(EffectKind::Blur), "edit.reset"),
        (Tool::Paint(PaintTool::Blur), "edit.apply"),
    ] {
        app.editor.tool = tool;
        let row = second_row(&app.look());
        let name = t(first);
        let at = row.iter().rposition(|(n, _)| *n == name).unwrap();
        let gap = row[at].1.left() - row[at - 1].1.right();
        assert!((20.0..60.0).contains(&gap), "{tool:?}: {gap} {row:?}");
    }
}

#[test]
fn no_control_is_wider_than_measured_whatever_its_value() {
    for lang in ["en", "hu", "de"] {
        test_language::set(lang);
        let mut app = App::new(&format!("toolbar-measure-{lang}"));
        app.draw.recent = vec![[1, 2, 3]; 8];
        app.draw.text_background = true;
        app.draw.font = "A font family with a very long name indeed".into();
        app.effects.wm_font = app.draw.font.clone();
        for extreme in [false, true] {
            if extreme {
                (app.draw.width, app.draw.retouch_width) = (400.0, 400.0);
                (app.draw.block, app.draw.blur, app.draw.font_size) = (200, 200, 2000.0);
                (app.effects.brightness, app.effects.contrast) = (-100, -100);
                (app.effects.saturation, app.effects.gamma) = (-100, 5.0);
                (app.effects.sharpen_amount, app.effects.sharpen_radius) = (500, 10.0);
                (app.effects.blur_radius, app.effects.wm_rotation) = (50.0, -180.0);
                (app.effects.wm_text_size, app.effects.wm_margin) = (50.0, 20.0);
                app.effects.wm_image_path = "/no/such/a-long-file-name-of-a-logo.png".into();
            }
            for image in [false, true] {
                app.effects.wm_image = image;
                for tool in all_tools() {
                    app.editor.tool = tool;
                    check_widths(&mut app, &format!("{lang} {extreme} {image} {tool:?}"));
                }
            }
        }
    }
}

/// Draws every row control of the active tool alone and compares its size with the measure.
fn check_widths(app: &mut App, case: &str) {
    let ctx = app.ctx.clone();
    let palette = crate::theme::theme_for("VD", "dark", true).palette;
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
        let mut bar = Toolbar {
            editor: &mut app.editor,
            lossless: &mut app.lossless,
            draw: &mut app.draw,
            effects: &mut app.effects,
            palette: &palette,
            commands: Vec::new(),
        };
        ui.spacing_mut().item_spacing.x = 4.0;
        for (control, priority) in row::controls(&bar) {
            if priority.is_none() {
                continue;
            }
            let width = control.width(ui, &bar);
            let drawn = ui
                .horizontal(|ui| row::item(ui, &mut bar, control, width).rect.width())
                .inner;
            assert!(
                drawn <= width + 0.5,
                "{case} {control:?}: {drawn} > {width}"
            );
            assert!(drawn > 0.0 || control == Control::WmPlace);
        }
    });
    output.textures_delta.clear();
}

#[test]
fn a_slider_value_does_not_move_its_neighbours() {
    test_language::set("hu");
    let mut app = App::new("toolbar-still");
    app.position = PanelPosition::Top;
    app.editor.tool = Tool::Effect(EffectKind::Adjust);
    // Only the places of the named widgets that are not number boxes.
    let places = |app: &mut App| {
        let labels = [
            "edit.brightness",
            "edit.contrast",
            "edit.more",
            "edit.apply",
        ]
        .map(t);
        let widgets = app.look().widgets;
        labels.map(|l| widgets.iter().find(|(n, _)| *n == l).map(|&(_, r)| r))
    };
    let before = places(&mut app);
    assert!(before.iter().all(Option::is_some), "{before:?}");
    (app.effects.brightness, app.effects.contrast) = (-100, 100);
    app.effects.gamma = 5.0;
    assert_eq!(places(&mut app), before);
}

#[test]
fn an_option_changes_the_same_setting_in_both_layouts() {
    test_language::set("en");
    for position in [PanelPosition::Left, PanelPosition::Top] {
        let mut app = App::new(&format!("toolbar-options-{position:?}"));
        app.window = [1440.0, 900.0];
        app.position = position;
        app.editor.tool = Tool::Paint(PaintTool::Rect);
        app.click(&t("edit.fill"));
        assert!(app.draw.fill, "{position:?}");
        app.editor.tool = Tool::Paint(PaintTool::Text);
        app.click("B");
        app.click(&t("edit.background"));
        assert!(app.draw.bold && app.draw.text_background, "{position:?}");
        app.editor.tool = Tool::Paint(PaintTool::Blur);
        app.click(&t("edit.shape_ellipse"));
        assert_eq!(
            app.draw.region_shape,
            crate::editor::retouch::RegionShape::Ellipse
        );
        app.editor.tool = Tool::Effect(EffectKind::ColorDepth);
        app.click(&t("edit.dither"));
        assert!(!app.effects.depth_dither, "{position:?}");
    }
}

#[test]
fn crop_and_effects_from_the_top_row_give_the_same_pixels() {
    test_language::set("en");
    let mut results = Vec::new();
    for position in [PanelPosition::Left, PanelPosition::Top] {
        let mut app = App::new(&format!("toolbar-apply-{position:?}"));
        app.position = position;
        // Tall enough to show the whole left panel.
        app.window = [1000.0, 1000.0];
        let selection = PxRect {
            x: 20,
            y: 10,
            w: 90,
            h: 60,
        };
        let size = app.editor.size().unwrap();
        app.editor.crop.set_px(selection, size, None);
        let commands = app.click(&t("edit.crop"));
        assert_eq!(commands, [Command::Crop], "{position:?}");
        app.run(&commands);
        assert_eq!(app.editor.size(), Some([90, 60]));
        app.editor.tool = Tool::Effect(EffectKind::Adjust);
        app.effects.brightness = 40;
        app.effects.saturation = -50;
        let commands = app.click(&t("edit.apply"));
        assert_eq!(commands, [Command::ApplyEffect], "{position:?}");
        app.run(&commands);
        results.push(app.pixels().data.clone());
    }
    assert!(results[0] == results[1]);
}

#[test]
fn the_more_window_opens_closes_and_keeps_the_mouse_from_the_image() {
    test_language::set("en");
    let mut app = App::new("toolbar-more");
    app.position = PanelPosition::Top;
    app.window = [520.0, 600.0];
    let title = t("edit.more_title");
    assert!(app.find(&title).is_none());
    app.click(&t("edit.more"));
    assert_eq!(app.editor.more, Some(Tool::Crop));
    let window = app.find(&title).expect("the window");
    // A drag that starts inside the window is not for the canvas.
    let from = window.center_bottom() + vec2(0.0, 30.0);
    let button = |pos, pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    for events in [
        vec![Event::PointerMoved(from)],
        vec![button(from, true)],
        vec![Event::PointerMoved(from - vec2(150.0, -10.0))],
        vec![button(from - vec2(150.0, -10.0), false)],
    ] {
        app.frame(events);
    }
    assert!(app.editor.crop.sel.is_none(), "{window:?}");
    // The button closes it, and so does another tool.
    app.click(&t("edit.more"));
    assert_eq!(app.editor.more, None);
    app.click(&t("edit.more"));
    app.editor.tool = Tool::Paint(PaintTool::Text);
    app.look();
    assert_eq!(app.editor.more, None);
    assert!(app.find(&title).is_none());
    // No button where everything fits.
    app.window = [1440.0, 700.0];
    app.editor.tool = Tool::Paint(PaintTool::Brush);
    assert!(app.find(&t("edit.more")).is_none());
}

#[test]
fn the_same_drag_on_the_image_gives_the_same_pixels_in_both_layouts() {
    let mut results = Vec::new();
    for (name, position) in [
        ("toolbar-map-left", PanelPosition::Left),
        ("toolbar-map-top", PanelPosition::Top),
    ] {
        let mut app = App::new(name);
        app.position = position;
        app.editor.tool = Tool::Paint(PaintTool::Brush);
        for event in app.drag([20.0, 15.0], [150.0, 90.0]) {
            if let DrawEvent::Apply(op) = event {
                app.editor.apply(op);
            }
        }
        app.settle();
        let painted = app.pixels().data.clone();
        app.editor.tool = Tool::Crop;
        app.drag([30.0, 10.0], [130.0, 80.0]);
        let size = app.editor.size().unwrap();
        let rect = app.editor.crop.px(size).expect("a selection");
        results.push((painted, rect, app.frame(Vec::new()).map.image_rect.min));
    }
    let [
        (left_pixels, left_rect, left_at),
        (top_pixels, top_rect, top_at),
    ] = <[_; 2]>::try_from(results).ok().unwrap();
    assert_ne!(left_at, top_at, "the image really sits elsewhere");
    assert_ne!(left_pixels, App::new("toolbar-map-plain").pixels().data);
    assert!(left_pixels == top_pixels, "the strokes differ");
    assert_eq!(left_rect, top_rect);
    assert_eq!(
        (left_rect.x, left_rect.y, left_rect.w, left_rect.h),
        (30, 10, 100, 70)
    );
}

#[test]
fn the_round_handle_turns_the_selection_of_pixelate_but_not_of_crop() {
    for tool in [PaintTool::Pixelate, PaintTool::Blur] {
        let mut app = App::new(&format!("toolbar-turn-{tool:?}"));
        app.editor.tool = Tool::Paint(tool);
        app.drag([60.0, 50.0], [120.0, 70.0]);
        let scale = app.frame(Vec::new()).map.scale;
        let gap = crate::editor::effect_tool::HANDLE_GAP / scale;
        // From above the frame to the right of its middle: a quarter turn.
        app.drag([90.0, 50.0 - gap], [90.0 + 40.0, 60.0]);
        assert_eq!(app.editor.crop.angle, 90.0, "{tool:?}");
        assert_eq!(app.editor.crop.sel.unwrap().center(), pos2(90.0, 60.0));
    }
    // The same drag with the crop tool draws a new frame.
    let mut app = App::new("toolbar-turn-crop");
    app.editor.tool = Tool::Crop;
    app.drag([60.0, 50.0], [120.0, 70.0]);
    let gap = crate::editor::effect_tool::HANDLE_GAP / app.frame(Vec::new()).map.scale;
    app.drag([90.0, 50.0 - gap], [130.0, 60.0]);
    assert_eq!(app.editor.crop.angle, 0.0);
    assert_ne!(app.editor.crop.sel.unwrap().center(), pos2(90.0, 60.0));
}

#[test]
fn both_layouts_have_a_button_that_switches() {
    // The place of the button is found by walking the panel with clicks.
    for (name, position, region) in [
        (
            "toolbar-button-left",
            PanelPosition::Left,
            Rect::from_min_max(pos2(0.0, 0.0), pos2(120.0, 40.0)),
        ),
        (
            "toolbar-button-top",
            PanelPosition::Top,
            Rect::from_min_max(pos2(800.0, 0.0), pos2(1000.0, 36.0)),
        ),
    ] {
        let mut app = App::new(name);
        app.position = position;
        app.frame(Vec::new());
        let mut found = false;
        let mut x = region.left() + 4.0;
        while x < region.right() && !found {
            let at = pos2(x, region.center().y);
            let button = |pressed| Event::PointerButton {
                pos: at,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            };
            app.collapsed = false;
            app.frame(vec![Event::PointerMoved(at), button(true)]);
            let shown = app.frame(vec![button(false)]);
            found = shown.commands.contains(&Command::SwitchPanel);
            x += 8.0;
        }
        assert!(found, "{position:?}");
    }
}

/// Which level the first row is drawn at, read from what is on screen.
fn drawn_level(app: &mut App) -> u8 {
    let widgets = app.look().widgets;
    let first_row = |key: &str| {
        let name = t(key);
        widgets
            .iter()
            .find(|(n, r)| *n == name && r.center().y < 36.0)
            .map(|&(_, r)| r)
    };
    let more = first_row("edit.more_commands").is_some();
    let effects = first_row("edit.effects").is_some();
    match first_row("edit.straighten") {
        Some(r) if !more && r.width() > 30.0 => 0,
        Some(_) if !more => 1,
        None if more && effects => 2,
        None if more => 3,
        other => panic!("{other:?} more {more} effects {effects}"),
    }
}

#[test]
fn a_narrower_window_moves_the_groups_into_the_menu_step_by_step() {
    for lang in ["en", "hu", "de"] {
        test_language::set(lang);
        let mut app = App::new(&format!("toolbar-narrow-{lang}"));
        app.position = PanelPosition::Top;
        let mut levels = Vec::new();
        for width in (640..=1920).rev().step_by(8) {
            app.window = [width as f32, 600.0];
            let level = drawn_level(&mut app);
            assert!(levels.last().is_none_or(|&l| l <= level), "{lang} {width}");
            levels.push(level);
            // Nothing in the row is under the Save group, unless even the menu is not enough.
            let widgets = app.look().widgets;
            let rect = |key: &str| {
                let name = t(key);
                widgets.iter().find(|(n, _)| *n == name).map(|&(_, r)| r)
            };
            let save = rect("edit.save").expect("Save");
            for key in ["edit.done", "settings.title", "edit.panel_to_left"] {
                let found = widgets.iter().any(|(n, r)| {
                    n.starts_with(&t(key)) && r.right() <= width as f32 && r.center().y < 36.0
                });
                assert!(found, "{lang} {width}: {key}");
            }
            if width >= 800 {
                let before = if level >= 2 {
                    rect("edit.more_commands").expect("the menu button").left()
                } else {
                    save.left()
                };
                let erase = rect("edit.tool_erase").expect("the last tool");
                assert!(
                    erase.right() <= before,
                    "{lang} {width}: {erase:?} {before}"
                );
                if level < 3 {
                    let effects = rect("edit.effects").expect("Effects");
                    assert!(effects.right() <= before, "{lang} {width}: {effects:?}");
                }
            }
        }
        levels.dedup();
        assert_eq!(levels, [0, 1, 2, 3], "{lang}");
    }
}

#[test]
fn every_command_is_reachable_at_every_level() {
    test_language::set("en");
    let mut app = App::new("toolbar-commands");
    app.position = PanelPosition::Top;
    for (width, level) in [(1600.0, 0), (1150.0, 1), (940.0, 2), (800.0, 3)] {
        app.window = [width, 700.0];
        assert_eq!(drawn_level(&mut app), level, "{width}");
        let entries = [
            ("edit.turn_left", Command::Turn(Orientation::Rotate270)),
            ("edit.turn_right", Command::Turn(Orientation::Rotate90)),
            ("edit.flip_h", Command::Turn(Orientation::FlipH)),
            ("edit.flip_v", Command::Turn(Orientation::FlipV)),
            ("edit.straighten", Command::Straighten),
            ("edit.resize", Command::Resize),
        ];
        for (key, command) in entries {
            // The turn buttons' accessible names carry their key.
            let name = match command {
                Command::Turn(o) if level < 2 => format!("{}  {}", t(key), turn_key(o)),
                _ => t(key),
            };
            if level >= 2 {
                app.click(&t("edit.more_commands"));
                // The menu's entries are named with their key.
                let widgets = app.look().widgets;
                let entry = widgets
                    .iter()
                    .filter(|(n, r)| n.contains(&name) && r.center().y > 36.0)
                    .map(|(n, _)| n.clone())
                    .next()
                    .unwrap_or_else(|| panic!("{width}: no {name}"));
                assert_eq!(app.click(&entry), [command], "{width}");
            } else {
                assert_eq!(app.click(&name), [command], "{width}");
            }
        }
        // The grid: stays open, and shows its state.
        if level >= 2 {
            app.click(&t("edit.more_commands"));
        }
        app.draw.guide_grid = false;
        app.click("6");
        app.click("3");
        assert!(app.draw.guide_grid && app.draw.guide_parts == 3, "{width}");
        app.click(&t("edit.guide_grid"));
        assert!(!app.draw.guide_grid, "{width}");
        // Effects: in the row, or a submenu.
        let effects = app.look().widgets;
        let effects = effects
            .iter()
            .find(|(n, _)| n.starts_with(&t("edit.effects")))
            .map(|(n, _)| n.clone())
            .unwrap_or_else(|| panic!("{width}: no Effects"));
        app.click(&effects);
        // A menu entry without a shortcut is named with a trailing space.
        let item = format!("{} ", t(EffectKind::Watermark.label_key()));
        let commands = app.click(&item);
        assert_eq!(
            commands,
            [Command::EffectTool(EffectKind::Watermark)],
            "{width}"
        );
        // A command closes the menu.
        assert!(app.find(&t("edit.flip_h")).is_none() || level < 2);
    }
}

fn turn_key(o: Orientation) -> &'static str {
    match o {
        Orientation::Rotate270 => "L",
        Orientation::Rotate90 => "R",
        Orientation::FlipH => "H",
        _ => "V",
    }
}

#[test]
fn esc_takes_the_popup_first_then_the_more_window() {
    let mut app = App::new("toolbar-esc");
    app.editor.more = Some(Tool::Crop);
    assert!(take_escape(&mut app.editor, true));
    assert_eq!(app.editor.more, Some(Tool::Crop));
    assert!(take_escape(&mut app.editor, false));
    assert_eq!(app.editor.more, None);
    assert!(!take_escape(&mut app.editor, false));
}

#[test]
fn switching_the_panel_closes_the_more_window() {
    let mut app = App::new("toolbar-more-switch");
    app.position = PanelPosition::Top;
    app.window = [520.0, 600.0];
    app.editor.more = Some(Tool::Crop);
    app.look();
    assert_eq!(app.editor.more, Some(Tool::Crop));
    app.position = PanelPosition::Left;
    app.frame(Vec::new());
    app.position = PanelPosition::Top;
    app.look();
    assert_eq!(app.editor.more, None);
}
