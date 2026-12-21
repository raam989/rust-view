//! Developer actions and screenshots (`--action`, `--screenshot`, `--window-size`): what the
//! automated checks drive. None of this runs in a normal start.

use std::path::PathBuf;
use std::time::Instant;

use eframe::egui;

use super::RustViewApp;
use crate::editor::retouch::RegionShape;
use crate::viewer::input::Action;

/// Mouse events made by developer actions (`click-window:FX,FY`), given to egui before the
/// next frame like real input.
pub(super) static INJECTED: std::sync::Mutex<Vec<egui::Event>> = std::sync::Mutex::new(Vec::new());

/// Developer options for checking the UI without a human (see `--screenshot`).
#[derive(Default)]
pub struct DevOptions {
    pub screenshot: Option<PathBuf>,
    pub open_settings: bool,
    /// `--window-size WxH` (points).
    pub window_size: Option<[f32; 2]>,
    /// Actions to run once the first image is on screen (`--action`).
    pub actions: Vec<String>,
    /// Time of the last action (the screenshot waits for dialogs to fade in).
    pub last_action: Option<Instant>,
}

impl DevOptions {
    /// Any developer option is on (`--screenshot`, `--action`, `--settings`): such a run never
    /// writes the user's settings.
    pub fn is_dev_run(&self) -> bool {
        self.screenshot.is_some() || !self.actions.is_empty() || self.open_settings
    }
}

/// Developer action `scroll-cmd:DY`: a smooth (pixel) scroll of DY points with ⌘ held, over
/// the middle of the window, as Logi Options+ or a trackpad would send it.
fn dev_scroll_cmd(name: &str, ctx: &egui::Context) -> bool {
    let (prefix, modifiers) = if name.starts_with("scroll-cmd:") {
        ("scroll-cmd:", egui::Modifiers::COMMAND)
    } else if name.starts_with("wheel:") {
        ("wheel:", egui::Modifiers::NONE)
    } else {
        ("scroll:", egui::Modifiers::NONE)
    };
    let wheel = prefix == "wheel:";
    let Some(dy) = name
        .strip_prefix(prefix)
        .and_then(|v| v.parse::<f32>().ok())
    else {
        return false;
    };
    let pos = ctx.content_rect().center();
    if let Ok(mut events) = INJECTED.lock() {
        events.push(egui::Event::PointerMoved(pos));
        events.push(egui::Event::MouseWheel {
            unit: if wheel {
                egui::MouseWheelUnit::Line
            } else {
                egui::MouseWheelUnit::Point
            },
            delta: egui::vec2(0.0, dy),
            phase: egui::TouchPhase::Move,
            source: if wheel {
                egui::MouseWheelSource::Wheel
            } else {
                egui::MouseWheelSource::Trackpad
            },
            modifiers,
        });
    }
    ctx.request_repaint();
    true
}

/// Developer action `click-window:FX,FY` (fractions of the window): a left click there.
fn dev_click(name: &str, ctx: &egui::Context) -> bool {
    let (arg, kind) = if let Some(a) = name.strip_prefix("click-window:") {
        (a, 0)
    } else if let Some(a) = name.strip_prefix("mouse-down:") {
        (a, 1)
    } else if let Some(a) = name.strip_prefix("mouse-move:") {
        (a, 2)
    } else if let Some(a) = name.strip_prefix("mouse-up:") {
        (a, 3)
    } else {
        return false;
    };
    let Some((x, y)) = arg
        .split_once(',')
        .and_then(|(x, y)| Some((x.parse::<f32>().ok()?, y.parse::<f32>().ok()?)))
    else {
        log::warn!("bad developer action {name}");
        return true;
    };
    let rect = ctx.content_rect();
    let pos = rect.min + egui::vec2(rect.width() * x, rect.height() * y);
    let button = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    if let Ok(mut events) = INJECTED.lock() {
        match kind {
            0 => events.extend([egui::Event::PointerMoved(pos), button(true), button(false)]),
            1 => events.extend([egui::Event::PointerMoved(pos), button(true)]),
            2 => events.push(egui::Event::PointerMoved(pos)),
            _ => events.extend([egui::Event::PointerMoved(pos), button(false)]),
        }
    }
    ctx.request_repaint();
    true
}

/// The action behind a `--action` name.
fn dev_action(name: &str) -> Option<Action> {
    use crate::decode::Orientation;
    Some(match name {
        "trash" => Action::Trash,
        "rename" => Action::Rename,
        "undo" => Action::Undo,
        "copy-image" => Action::CopyImage,
        "copy-path" => Action::CopyPath,
        "r" => Action::Turn(Orientation::Rotate90),
        "l" => Action::Turn(Orientation::Rotate270),
        "h" => Action::Turn(Orientation::FlipH),
        "next" => Action::Next,
        "sort-date" => Action::SortBy(crate::settings::SortBy::Date),
        "sort-name" => Action::SortBy(crate::settings::SortBy::Name),
        "edit" => Action::ToggleEdit,
        "redo" => Action::Redo,
        "confirm" => Action::Confirm,
        "save" => Action::Save,
        "grid" => Action::ToggleGrid,
        "info" => Action::ToggleInfo,
        "esc" => Action::Escape,
        "guide-grid" => Action::ToggleGuideGrid,
        "fullscreen" => Action::ToggleFullscreen,
        _ => return None,
    })
}

impl RustViewApp {
    pub(super) fn dev_pump(&mut self, ctx: &egui::Context) {
        let editor_idle = self
            .edit
            .editor
            .as_ref()
            .is_none_or(|e| e.ready() && !e.busy());
        if let Some(t) = self.dev.last_action
            && t > Instant::now()
        {
            ctx.request_repaint_after(t - Instant::now());
            return;
        }
        if (self.drawn.is_some() || self.grid.is_some())
            && self.frames > 5
            && editor_idle
            && self.grid_op.is_none()
            && !self.dev.actions.is_empty()
        {
            let name = self.dev.actions.remove(0);
            self.dev.last_action = Some(Instant::now());
            // `wait:MS`: the screenshot waits that much longer (time to change files by hand).
            if let Some(ms) = name
                .strip_prefix("wait:")
                .and_then(|m| m.parse::<u64>().ok())
            {
                self.dev.last_action = Some(Instant::now() + std::time::Duration::from_millis(ms));
                return;
            }
            match dev_action(&name) {
                Some(action) => self.run(action, ctx),
                None if self.dev_exif_date(&name, ctx) => {}
                None if self.dev_iptc(&name, ctx) => {}
                None if self.dev_batch(&name, ctx) => {}
                None if self.dev_search(&name) => {}
                None if self.dev_slideshow(&name, ctx) => {}
                None if self.dev_screenshot(&name) => {}
                None if name == "settings" => self.settings_open = true,
                None if name == "key-esc" || name == "key-esc-down" => {
                    let presses: &[bool] = if name == "key-esc" {
                        &[true, false]
                    } else {
                        &[true]
                    };
                    if let Ok(mut events) = INJECTED.lock() {
                        for &pressed in presses {
                            events.push(egui::Event::Key {
                                key: egui::Key::Escape,
                                physical_key: None,
                                pressed,
                                repeat: false,
                                modifiers: egui::Modifiers::NONE,
                            });
                        }
                    }
                    ctx.request_repaint();
                }
                None if name == "help" => self.help_open = true,
                None if name == "about" => self.about_open = true,
                None if name == "update-demo" => crate::update::pretend_newer("9.9.9"),
                None if let Some(q) = name.strip_prefix("help-search:") => {
                    self.help_open = true;
                    self.help_search = q.to_owned();
                }
                None if name == "file-types" => {
                    self.settings_open = true;
                    self.default_apps.refresh();
                    self.default_apps.window_open = true;
                }
                None if self.dev_print(&name) => {}
                None if self.dev_save_as(&name) => {}
                None if dev_click(&name, ctx) => {}
                None if dev_scroll_cmd(&name, ctx) => {}
                None if self.dev_grid_action(&name, ctx) => {}
                None => self.dev_edit_action(&name, ctx),
            }
        }
    }

    /// Developer actions of the editor (`--action select`, `straighten`, `resize50`...).
    /// Developer action `pick-color:FX,FY`: arms the eyedropper and clicks at that fraction
    /// of the image.
    fn dev_pick_color(&mut self, name: &str, ctx: &egui::Context) {
        let parsed = name
            .strip_prefix("pick-color:")
            .and_then(|a| a.split_once(','))
            .and_then(|(x, y)| Some((x.parse::<f32>().ok()?, y.parse::<f32>().ok()?)));
        let (Some((fx, fy)), Some(map)) = (parsed, self.edit.last_map) else {
            log::warn!("bad developer action {name} (or no image drawn yet)");
            return;
        };
        self.settings.draw.picking = true;
        let rect = map.image_rect;
        let pos = rect.min + egui::vec2(rect.width() * fx, rect.height() * fy);
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        if let Ok(mut events) = INJECTED.lock() {
            events.extend([egui::Event::PointerMoved(pos), button(true), button(false)]);
        }
        ctx.request_repaint();
    }

    fn dev_edit_action(&mut self, name: &str, ctx: &egui::Context) {
        use crate::editor::toolbar::Command;
        let Some(editor) = self.edit.editor.as_mut() else {
            log::warn!("unknown --action {name}");
            return;
        };
        let size = editor.size().unwrap_or([1, 1]);
        match name {
            "select" => {
                let r = crate::editor::pixels::PxRect {
                    x: size[0] / 5,
                    y: size[1] / 5,
                    w: size[0] * 3 / 5,
                    h: size[1] * 3 / 5,
                };
                let grid = editor.crop_grid(self.settings.lossless_crop);
                editor.crop.set_px(r, size, grid);
            }
            "straighten" => {
                self.edit_command(Command::Straighten, ctx);
                if let Some(e) = self.edit.editor.as_mut() {
                    e.tool = crate::editor::Tool::Straighten {
                        degrees: 8.0,
                        auto_crop: true,
                    };
                }
            }
            "resize50" => editor.apply(crate::editor::ops::Op::Resize {
                width: size[0] / 2,
                height: size[1] / 2,
            }),
            "grayscale" | "sepia" | "negative" | "autolevels" => {
                use crate::editor::effects::InstantEffect;
                let fx = match name {
                    "grayscale" => InstantEffect::Grayscale,
                    "sepia" => InstantEffect::Sepia,
                    "negative" => InstantEffect::Negative,
                    _ => InstantEffect::AutoLevels,
                };
                self.edit_command(Command::Instant(fx), ctx);
            }
            "adjust-tool"
            | "sharpen-tool"
            | "blur-tool"
            | "depth-tool"
            | "adjust-demo"
            | "depth-demo"
            | "depth-bw-demo"
            | "watermark-tool"
            | "watermark-demo"
            | "watermark-custom-demo"
            | "watermark-rotate-demo"
            | "watermark-rotate-anchor-demo" => {
                use crate::editor::effects::EffectKind;
                let kind = match name {
                    "sharpen-tool" => EffectKind::Sharpen,
                    "blur-tool" => EffectKind::Blur,
                    "depth-tool" | "depth-demo" | "depth-bw-demo" => EffectKind::ColorDepth,
                    "watermark-tool"
                    | "watermark-demo"
                    | "watermark-custom-demo"
                    | "watermark-rotate-demo"
                    | "watermark-rotate-anchor-demo" => EffectKind::Watermark,
                    _ => EffectKind::Adjust,
                };
                self.edit_command(Command::EffectTool(kind), ctx);
                if name == "adjust-demo" {
                    let e = &mut self.settings.effects;
                    (e.brightness, e.contrast, e.saturation) = (30, 20, 40);
                    // Not written to the user's settings.json.
                    self.effects_saved = self.settings.effects.clone();
                }
                if name.starts_with("watermark-") && name != "watermark-tool" {
                    use crate::editor::effects::watermark::Placement;
                    let e = &mut self.settings.effects;
                    e.wm_image = false;
                    e.wm_text = "© Test 2026".into();
                    e.wm_opacity = 60;
                    e.wm_rotation = if name == "watermark-rotate-anchor-demo" {
                        30.0
                    } else {
                        0.0
                    };
                    e.wm_placement = if name == "watermark-rotate-demo" {
                        e.wm_rotation = 30.0;
                        Placement::Custom { x: 0.5, y: 0.5 }
                    } else if name == "watermark-custom-demo" {
                        Placement::Custom { x: 0.3, y: 0.3 }
                    } else {
                        Placement::Anchor(8)
                    };
                    self.effects_saved = self.settings.effects.clone();
                }
                if name == "depth-demo" || name == "depth-bw-demo" {
                    let e = &mut self.settings.effects;
                    (e.depth_colors, e.depth_dither) =
                        (if name == "depth-demo" { 16 } else { 2 }, true);
                    self.effects_saved = self.settings.effects.clone();
                }
            }
            image if image.starts_with("watermark-image:") => {
                // `--action watermark-image:FILE`: the tool with an image watermark, bottom
                // right (the file path follows the colon).
                use crate::editor::effects::{EffectKind, watermark::Placement};
                self.edit_command(Command::EffectTool(EffectKind::Watermark), ctx);
                let e = &mut self.settings.effects;
                e.wm_image = true;
                e.wm_image_path = image["watermark-image:".len()..].to_owned();
                e.wm_image_size = 25.0;
                e.wm_opacity = 80;
                e.wm_placement = Placement::Anchor(8);
                self.effects_saved = self.settings.effects.clone();
            }
            "resize-dialog" => self.edit_command(Command::Resize, ctx),
            "draw-demo" | "retouch-demo" | "round-pixelate-demo" | "erase-demo" => {
                for op in dev_paint_ops(name, size) {
                    self.apply_paint(op);
                }
            }
            // `text-draft-rotated`: the same draft turned by 30 degrees (rotation handle check).
            // `pixelate-rect:X,Y,W,H`: pixelate that part of the image (fractions 0..1).
            rect if rect.starts_with("pixelate-rect:") => {
                let v: Vec<f32> = rect["pixelate-rect:".len()..]
                    .split(',')
                    .filter_map(|n| n.trim().parse().ok())
                    .collect();
                if let [x, y, w, h] = v[..] {
                    let [iw, ih] = size.map(|n| n as f32);
                    let op = crate::editor::paint::PaintOp::Pixelate {
                        rect: crate::editor::pixels::PxRect {
                            x: (iw * x) as usize,
                            y: (ih * y) as usize,
                            w: (iw * w) as usize,
                            h: (ih * h) as usize,
                        },
                        block: (iw / 70.0).max(4.0) as usize,
                        shape: RegionShape::default(),
                    };
                    self.apply_paint(crate::editor::ops::Op::Paint(std::sync::Arc::new(op)));
                } else {
                    log::warn!("bad --action {name}");
                }
            }
            "text-draft" | "text-draft-rotated" => {
                use crate::editor::draw_tool::PaintTool;
                self.edit_command(
                    Command::Tool(crate::editor::Tool::Paint(PaintTool::Text)),
                    ctx,
                );
                if let Some(e) = self.edit.editor.as_mut() {
                    e.draw.text = Some(crate::editor::draw_tool::TextDraft::new(
                        [size[0] as f32 * 0.1, size[1] as f32 * 0.6],
                        "Rust-View ✓\nárvíztűrő", // unicode sample
                    ));
                    if name == "text-draft-rotated"
                        && let Some(d) = e.draw.text.as_mut()
                    {
                        d.angle = 30.0;
                    }
                }
            }
            tool if tool.starts_with("tool-") => {
                use crate::editor::draw_tool::PaintTool;
                let wanted = &tool[5..];
                let found = PaintTool::ALL
                    .into_iter()
                    .find(|p| format!("{p:?}").eq_ignore_ascii_case(wanted));
                match found {
                    Some(p) => self.edit_command(Command::Tool(crate::editor::Tool::Paint(p)), ctx),
                    None => log::warn!("unknown --action {name}"),
                }
            }
            "close" => self.edit_command(Command::Close, ctx),
            pick if pick.starts_with("pick-color:") => self.dev_pick_color(pick, ctx),
            _ => log::warn!("unknown --action {name}"),
        }
    }

    /// `--screenshot FILE`: once something is on screen and animations settled, saves the
    /// window content as PNG and quits.
    pub(super) fn screenshot_step(&mut self, ctx: &egui::Context, ready: bool) {
        let Some(file) = self.dev.screenshot.clone() else {
            return;
        };
        let editor_busy = self.edit.editor.as_ref().is_some_and(|e| {
            !e.ready()
                || e.busy()
                || (matches!(e.tool, crate::editor::Tool::Effect(_)) && e.effect.pending())
        });
        let ready = ready
            && self.dev.actions.is_empty()
            && !editor_busy
            && self
                .dev
                .last_action
                .is_none_or(|t| t.elapsed().as_secs_f32() > 0.6);
        ctx.request_repaint();
        match &self.screenshot_state {
            None if ready && self.frames > 30 => {
                let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
                let flag = std::sync::Arc::clone(&done);
                ctx.request_screenshot(move |image| {
                    let [w, h] = image.resolution();
                    let bytes: Vec<u8> = image
                        .pixels()
                        .iter()
                        .flat_map(|c| c.to_srgba_unmultiplied())
                        .collect();
                    match image::RgbaImage::from_raw(w as u32, h as u32, bytes)
                        .map(|img| img.save(&file))
                    {
                        Some(Ok(())) => log::info!("screenshot saved: {}", file.display()),
                        other => log::error!("screenshot failed: {other:?}"),
                    }
                    flag.store(true, std::sync::atomic::Ordering::SeqCst);
                    crate::wake::wake();
                });
                self.screenshot_state = Some((self.frames, done));
            }
            Some((_, done)) if done.load(std::sync::atomic::Ordering::SeqCst) => {
                self.edit.quitting = true; // no "save changes?" question
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            _ => {}
        }
    }
}

/// Developer drawing steps (`--action draw-demo`, `retouch-demo`, `erase-demo`), placed
/// relative to the image `size`.
fn dev_paint_ops(name: &str, size: [usize; 2]) -> Vec<crate::editor::ops::Op> {
    use crate::editor::ops::Op;
    use crate::editor::paint::{PaintOp, ShapeKind, Style};
    use crate::editor::pixels::PxRect;
    let [w, h] = size.map(|v| v as f32);
    let p = |x: f32, y: f32| [w * x, h * y];
    let style = |color, opacity, fill| Style {
        color,
        opacity,
        width: (w / 150.0).max(2.0),
        fill,
    };
    let rect = |x: f32, y: f32, rw: f32, rh: f32| PxRect {
        x: (w * x) as usize,
        y: (h * y) as usize,
        w: (w * rw) as usize,
        h: (h * rh) as usize,
    };
    let brush = (w / 30.0).max(6.0);
    let ops = match name {
        "draw-demo" => vec![
            PaintOp::Brush {
                points: (0..40)
                    .map(|i| {
                        let t = i as f32 / 39.0;
                        p(0.08 + t * 0.3, 0.15 + (t * 9.0).sin() * 0.05)
                    })
                    .collect(),
                style: style([230, 40, 40], 1.0, false),
            },
            PaintOp::Shape {
                kind: ShapeKind::Arrow,
                from: p(0.5, 0.15),
                to: p(0.8, 0.35),
                style: style([255, 210, 0], 1.0, false),
            },
            PaintOp::Shape {
                kind: ShapeKind::Rect,
                from: p(0.1, 0.35),
                to: p(0.35, 0.55),
                style: style([40, 120, 255], 1.0, false),
            },
            PaintOp::Shape {
                kind: ShapeKind::Ellipse,
                from: p(0.45, 0.45),
                to: p(0.7, 0.7),
                style: style([40, 200, 80], 0.5, true),
            },
            PaintOp::Text {
                at: p(0.1, 0.72),
                spec: crate::editor::text::TextSpec {
                    text: "Rust-View M6 ✓\nárvíztűrő tükörfúrógép".into(), // unicode sample
                    family: crate::fonts::default_family(),
                    size: h / 14.0,
                    bold: true,
                    color: [255, 255, 255],
                    opacity: 1.0,
                    background: Some([20, 20, 20]),
                },
                angle: 0.0,
            },
        ],
        "round-pixelate-demo" => vec![
            PaintOp::Pixelate {
                rect: rect(0.3, 0.25, 0.4, 0.5),
                block: (w / 40.0).max(4.0) as usize,
                shape: RegionShape::Ellipse,
            },
            PaintOp::Blur {
                rect: rect(0.05, 0.05, 0.2, 0.25),
                radius: (w / 60.0).max(3.0) as usize,
                shape: RegionShape::Ellipse,
            },
        ],
        "retouch-demo" => vec![
            PaintOp::Pixelate {
                rect: rect(0.05, 0.05, 0.25, 0.3),
                block: (w / 60.0).max(4.0) as usize,
                shape: Default::default(),
            },
            PaintOp::Blur {
                rect: rect(0.35, 0.05, 0.25, 0.3),
                radius: (w / 100.0).max(3.0) as usize,
                shape: Default::default(),
            },
            PaintOp::Clone {
                points: vec![p(0.7, 0.2), p(0.9, 0.2)],
                offset: [-w * 0.6, h * 0.5],
                width: brush,
            },
            PaintOp::Heal {
                points: vec![p(0.3, 0.75), p(0.45, 0.8)],
                width: brush,
            },
        ],
        // Paint a red line, then erase its middle.
        _ => vec![
            PaintOp::Brush {
                points: vec![p(0.1, 0.5), p(0.9, 0.5)],
                style: style([230, 40, 40], 1.0, false),
            },
            PaintOp::Erase {
                points: vec![p(0.4, 0.5), p(0.6, 0.5)],
                width: brush,
            },
        ],
    };
    ops.into_iter()
        .map(|op| Op::Paint(std::sync::Arc::new(op)))
        .collect()
}
