//! The effect tools (colour corrections, sharpen, blur...): settings, and the live preview.
//!
//! The preview works on a shrunk copy of the image (the "proxy"), off the UI thread: the
//! effect is applied to the proxy whenever a setting changes and the result goes into a
//! texture that is drawn in place of the image. "Latest wins": while a job runs, newer
//! settings wait (nothing queues up); when it ends, a new job starts with the latest ones.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};

use eframe::egui::{self, Color32, Rect, TextureHandle, TextureOptions, pos2, vec2};
use serde::{Deserialize, Serialize};

use super::Editor;
use super::effects::watermark::{self, Placed, Placement, Watermark, WatermarkContent};
use super::effects::{Effect, EffectKind};
use super::overlay::Mapping;
use super::pixels::Pixels;

/// The colour counts the colour depth tool offers.
pub const DEPTH_CHOICES: [u16; 5] = [2, 8, 16, 64, 256];

/// Longest side of the proxy, at most (pixels).
const MAX_PROXY_SIDE: usize = 2560;

/// The effect tools' settings, for every image; saved in settings.json.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EffectSettings {
    /// -100..100
    pub brightness: i32,
    /// -100..100
    pub contrast: i32,
    /// 0.1..5, 1 = unchanged
    pub gamma: f32,
    /// -100..100
    pub saturation: i32,
    /// Percent, 0..500
    pub sharpen_amount: u32,
    /// Pixels, 0.5..10
    pub sharpen_radius: f32,
    /// Pixels, 0.5..50
    pub blur_radius: f32,
    /// 2, 8, 16, 64 or 256
    pub depth_colors: u16,
    pub depth_dither: bool,
    // The watermark (M7.4).
    /// Image instead of text.
    pub wm_image: bool,
    pub wm_text: String,
    /// Empty: the system's default font.
    pub wm_font: String,
    pub wm_bold: bool,
    pub wm_color: [u8; 3],
    /// Font size, percent of the picture's height.
    pub wm_text_size: f32,
    /// The watermark image file (loaded when the tool opens; not stored in the settings).
    pub wm_image_path: String,
    /// Image width, percent of the picture's width.
    pub wm_image_size: f32,
    pub wm_placement: Placement,
    /// Distance from the edge (anchors), percent of the picture's shorter side.
    pub wm_margin: f32,
    pub wm_opacity: u8,
    /// Turn, degrees clockwise (-180..180).
    pub wm_rotation: f32,
}

impl Default for EffectSettings {
    fn default() -> Self {
        Self {
            brightness: 0,
            contrast: 0,
            gamma: 1.0,
            saturation: 0,
            sharpen_amount: 100,
            sharpen_radius: 1.0,
            blur_radius: 2.0,
            depth_colors: 256,
            depth_dither: true,
            wm_image: false,
            wm_text: String::new(),
            wm_font: String::new(),
            wm_bold: false,
            wm_color: [255, 255, 255],
            wm_text_size: 5.0,
            wm_image_path: String::new(),
            wm_image_size: 20.0,
            wm_placement: Placement::Anchor(8),
            wm_margin: 2.0,
            wm_opacity: 70,
            wm_rotation: 0.0,
        }
    }
}

impl EffectSettings {
    /// Values from settings.json brought into their allowed ranges.
    pub fn sanitized(mut self) -> Self {
        let d = Self::default();
        let ok =
            |v: f32, lo: f32, hi: f32, def: f32| if v.is_finite() { v.clamp(lo, hi) } else { def };
        self.brightness = self.brightness.clamp(-100, 100);
        self.contrast = self.contrast.clamp(-100, 100);
        self.saturation = self.saturation.clamp(-100, 100);
        self.gamma = ok(self.gamma, 0.1, 5.0, d.gamma);
        self.sharpen_amount = self.sharpen_amount.min(500);
        self.sharpen_radius = ok(self.sharpen_radius, 0.5, 10.0, d.sharpen_radius);
        self.blur_radius = ok(self.blur_radius, 0.5, 50.0, d.blur_radius);
        self.wm_text_size = ok(self.wm_text_size, 1.0, 50.0, d.wm_text_size);
        self.wm_image_size = ok(self.wm_image_size, 1.0, 100.0, d.wm_image_size);
        self.wm_margin = ok(self.wm_margin, 0.0, 20.0, d.wm_margin);
        self.wm_opacity = self.wm_opacity.clamp(1, 100);
        self.wm_rotation = watermark::wrap_degrees(self.wm_rotation);
        self.wm_placement = self.wm_placement.sanitized();
        self.wm_text.truncate(500);
        if !DEPTH_CHOICES.contains(&self.depth_colors) {
            self.depth_colors = d.depth_colors;
        }
        self
    }

    /// The effect of `kind` with its current settings. `logo`: the loaded watermark image
    /// (the settings only know its path).
    pub fn effect(&self, kind: EffectKind, logo: Option<&Logo>) -> Effect {
        match kind {
            EffectKind::Adjust => Effect::Adjust {
                brightness: self.brightness,
                contrast: self.contrast,
                gamma: self.gamma,
                saturation: self.saturation,
            },
            EffectKind::Sharpen => Effect::Sharpen {
                amount: self.sharpen_amount,
                radius: self.sharpen_radius,
            },
            EffectKind::Blur => Effect::Blur {
                radius: self.blur_radius,
            },
            EffectKind::ColorDepth => Effect::ColorDepth {
                colors: self.depth_colors,
                dither: self.depth_dither,
            },
            EffectKind::Watermark => Effect::Watermark(self.watermark(logo)),
        }
    }

    fn watermark(&self, logo: Option<&Logo>) -> Watermark {
        let content = if self.wm_image {
            WatermarkContent::Image {
                path: self.wm_image_path.clone().into(),
                pixels: logo
                    .filter(|l| l.path == self.wm_image_path)
                    .and_then(|l| l.pixels.clone()),
                size_pct: self.wm_image_size,
            }
        } else {
            WatermarkContent::Text {
                text: self.wm_text.clone(),
                font: if self.wm_font.is_empty() {
                    crate::fonts::default_family()
                } else {
                    self.wm_font.clone()
                },
                bold: self.wm_bold,
                color: self.wm_color,
                size_pct: self.wm_text_size,
            }
        };
        Watermark {
            content,
            placement: self.wm_placement,
            margin_pct: self.wm_margin,
            opacity_pct: self.wm_opacity,
            rotation_deg: self.wm_rotation,
        }
    }

    /// Puts the settings of `kind` back to their defaults.
    pub fn reset(&mut self, kind: EffectKind) {
        let d = Self::default();
        match kind {
            EffectKind::Adjust => {
                self.brightness = d.brightness;
                self.contrast = d.contrast;
                self.gamma = d.gamma;
                self.saturation = d.saturation;
            }
            EffectKind::Sharpen => {
                self.sharpen_amount = d.sharpen_amount;
                self.sharpen_radius = d.sharpen_radius;
            }
            EffectKind::Blur => self.blur_radius = d.blur_radius,
            EffectKind::ColorDepth => {
                self.depth_colors = d.depth_colors;
                self.depth_dither = d.depth_dither;
            }
            // The text, font, colour and the image stay; only the numbers and the place reset.
            EffectKind::Watermark => {
                self.wm_text_size = d.wm_text_size;
                self.wm_image_size = d.wm_image_size;
                self.wm_placement = d.wm_placement;
                self.wm_margin = d.wm_margin;
                self.wm_opacity = d.wm_opacity;
                self.wm_rotation = d.wm_rotation;
            }
        }
    }
}

/// The shrunk copy of the image the preview works on.
struct Proxy {
    /// The editor step it was made from.
    revision: u64,
    /// The side limit it was made for.
    limit: usize,
    pixels: Arc<Pixels>,
    /// Proxy width / image width (1.0: the image itself).
    k: f32,
}

/// The preview of the active effect tool (lives in the `Editor`).
#[derive(Default)]
pub struct EffectState {
    proxy: Option<Proxy>,
    building: Option<Receiver<Proxy>>,
    /// A preview render: the revision and effect it is for, and its result.
    job: Option<(u64, Effect, Receiver<egui::ColorImage>)>,
    texture: Option<TextureHandle>,
    /// What the texture shows.
    shown: Option<(u64, Effect)>,
    /// The "Original" button is held: show the unchanged image.
    pub show_original: bool,
    /// The watermark image file (kept when the tool closes).
    pub logo: Logo,
    /// Size of the laid out watermark text at font size 1, for the text it was made for.
    text_unit: Option<(TextKey, Option<[f32; 2]>)>,
    /// The watermark's frame in image pixels, with the image size (for the frame and the
    /// mouse): refreshed every frame by `update`.
    pub frame: Option<(Placed, [usize; 2])>,
    /// Dragging the watermark (or its rotate handle).
    drag: Option<Drag>,
}

/// What the mouse is dragging.
#[derive(Debug, Clone, Copy)]
enum Drag {
    /// Moving: pointer position minus the watermark's centre, image pixels.
    Move(egui::Vec2),
    /// Turning around the centre.
    Rotate,
}

/// Distance of the rotate handle above the frame, and its radius (screen points).
/// The rotation handle: distance above the frame and radius (screen points). The text
/// tool uses the same handle.
pub(super) const HANDLE_GAP: f32 = 26.0;
pub(super) const HANDLE_RADIUS: f32 = 6.0;

/// Text, font and boldness of the watermark text (what its size depends on).
type TextKey = (String, String, bool);

/// The watermark image, loaded in the background.
#[derive(Default)]
pub struct Logo {
    /// The file the pixels (or the failure) are for.
    pub path: String,
    pub pixels: Option<Arc<Pixels>>,
    /// The file could not be read.
    pub failed: bool,
    loading: Option<(String, Receiver<Option<Arc<Pixels>>>)>,
}

impl Logo {
    /// A logo that is already loaded (the batch window loads it itself).
    pub fn loaded(path: String, pixels: Arc<Pixels>) -> Self {
        Self {
            path,
            pixels: Some(pixels),
            failed: false,
            loading: None,
        }
    }

    /// Starts loading `path` if it is not the loaded one; collects a finished load.
    fn sync(&mut self, path: &str) {
        if let Some((wanted, rx)) = &self.loading
            && let Ok(result) = rx.try_recv()
        {
            self.failed = result.is_none();
            self.pixels = result;
            self.path = wanted.clone();
            self.loading = None;
        }
        let busy_with = self.loading.as_ref().map(|(p, _)| p.as_str());
        if path.is_empty() {
            self.path.clear();
            self.pixels = None;
            self.failed = false;
        } else if path != self.path && busy_with != Some(path) {
            let (tx, rx) = channel();
            let file = std::path::PathBuf::from(path);
            self.loading = Some((path.to_owned(), rx));
            std::thread::spawn(move || {
                let loaded = crate::decode::decode(&file, None)
                    .ok()
                    .map(|d| Arc::new(Pixels::from_decoded(&d.image, d.orientation)));
                let _ = tx.send(loaded);
                crate::wake::wake();
            });
        }
    }

    pub fn is_loading(&self) -> bool {
        self.loading.is_some()
    }
}

impl EffectState {
    /// The preview should be drawn now (instead of the image).
    pub fn texture(&self) -> Option<&TextureHandle> {
        self.texture.as_ref().filter(|_| !self.show_original)
    }

    /// Work is going on, or the first preview is not there yet (screenshots wait for it).
    #[cfg(feature = "dev-tools")]
    pub fn pending(&self) -> bool {
        self.texture.is_none()
            || self.building.is_some()
            || self.job.is_some()
            || self.logo.is_loading()
    }

    /// Drops the proxy and the texture (the tool was closed).
    pub fn close(&mut self) {
        let logo = std::mem::take(&mut self.logo);
        *self = Self {
            logo,
            ..Self::default()
        };
    }
}

/// Builds the proxy of `pixels` on a background thread.
fn build_proxy(pixels: Arc<Pixels>, revision: u64, limit: usize) -> Receiver<Proxy> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let long = pixels.width.max(pixels.height);
        let proxy = if long <= limit {
            Proxy {
                revision,
                limit,
                pixels,
                k: 1.0,
            }
        } else {
            let k = limit as f32 / long as f32;
            let w = ((pixels.width as f32 * k).round() as usize).max(1);
            let h = ((pixels.height as f32 * k).round() as usize).max(1);
            Proxy {
                revision,
                limit,
                k: w as f32 / pixels.width as f32,
                pixels: Arc::new(super::ops::resize(&pixels, w, h)),
            }
        };
        let _ = tx.send(proxy);
        crate::wake::wake();
    });
    rx
}

/// Keeps the preview up to date. Call once per frame while an effect tool is active.
pub fn update(
    ctx: &egui::Context,
    editor: &mut Editor,
    area: Rect,
    kind: EffectKind,
    settings: &EffectSettings,
) {
    let revision = editor.revision();
    let busy = editor.busy();
    let current = if busy { None } else { editor.current() };
    let ppp = ctx.pixels_per_point();
    let limit = ((area.width().max(area.height()) * ppp).ceil() as usize).clamp(64, MAX_PROXY_SIDE);
    let size = editor.size();
    let st = &mut editor.effect;
    if kind == EffectKind::Watermark {
        let path = if settings.wm_image {
            settings.wm_image_path.as_str()
        } else {
            ""
        };
        st.logo.sync(path);
    }
    let effect = &settings.effect(kind, Some(&st.logo));
    st.refresh_frame(effect, size);

    // 1. The proxy: a finished build, a stale one dropped (the editor step changed).
    if let Some(rx) = &st.building
        && let Ok(proxy) = rx.try_recv()
    {
        st.building = None;
        if proxy.revision == revision {
            st.proxy = Some(proxy);
        }
    }
    if let Some(p) = &st.proxy {
        let too_small = p.k < 1.0 && limit as f32 > p.limit as f32 * 1.3;
        if p.revision != revision {
            st.proxy = None;
            st.texture = None;
            st.shown = None;
        } else if too_small {
            st.proxy = None;
            st.shown = None; // render again from the sharper proxy
        }
    }
    if st.proxy.is_none()
        && st.building.is_none()
        && let Some(current) = current
    {
        st.building = Some(build_proxy(current, revision, limit));
    }

    // 2. A finished preview into the texture.
    let mut finished = None;
    if let Some((rev, fx, rx)) = &st.job
        && let Ok(image) = rx.try_recv()
    {
        finished = Some((*rev, fx.clone(), image));
    }
    if let Some((rev, fx, image)) = finished {
        st.job = None;
        if rev == revision {
            match &mut st.texture {
                Some(t) => t.set(image, TextureOptions::LINEAR),
                None => {
                    st.texture =
                        Some(ctx.load_texture("effect-preview", image, TextureOptions::LINEAR))
                }
            }
            st.shown = Some((rev, fx));
        }
    }

    // 3. Settings changed (or no preview yet): render again with the latest ones.
    if st.job.is_none()
        && let Some(p) = &st.proxy
        && p.revision == revision
        && st.shown.as_ref() != Some(&(revision, effect.clone()))
    {
        let (tx, rx) = channel();
        let (pixels, k) = (Arc::clone(&p.pixels), p.k);
        let fx = effect.scaled(k);
        std::thread::spawn(move || {
            let _ = tx.send(fx.apply(&pixels).to_color_image());
            crate::wake::wake();
        });
        st.job = Some((revision, effect.clone(), rx));
    }
}

impl EffectState {
    /// Works out the watermark's place in the image (cheap: the text layout is cached).
    fn refresh_frame(&mut self, effect: &Effect, size: Option<[usize; 2]>) {
        self.frame = None;
        let (Effect::Watermark(w), Some(img)) = (effect, size) else {
            return;
        };
        let unit = match &w.content {
            WatermarkContent::Text {
                text, font, bold, ..
            } => {
                let key = (text.clone(), font.clone(), *bold);
                if self.text_unit.as_ref().is_none_or(|(k, _)| *k != key) {
                    let unit = watermark::text_unit(text, font, *bold);
                    self.text_unit = Some((key, unit));
                }
                self.text_unit.as_ref().and_then(|(_, u)| *u)
            }
            WatermarkContent::Image { .. } => None,
        };
        self.frame = w.placed(img, unit).map(|p| (p, img));
    }
}

/// Mouse input on the image for the tools that need it: the watermark is moved with the
/// left button (a click puts its centre there). Returns true if the settings changed.
pub fn input(
    ctx: &egui::Context,
    response: &egui::Response,
    map: Mapping,
    editor: &mut Editor,
    kind: EffectKind,
    settings: &mut EffectSettings,
    pan: bool,
) -> bool {
    use egui::{CursorIcon, PointerButton};
    let st = &mut editor.effect;
    if kind != EffectKind::Watermark || pan || st.show_original {
        st.drag = None;
        return false;
    }
    let Some((frame, img)) = st.frame else {
        return false;
    };
    let pointer = response
        .interact_pointer_pos()
        .or_else(|| ctx.input(|i| i.pointer.hover_pos()));
    let on_image = pointer.is_some_and(|p| map.image_rect.contains(p));
    let at_handle = {
        let h = frame.handle(HANDLE_GAP / map.scale);
        let screen = map.image_rect.min + vec2(h[0], h[1]) * map.scale;
        pointer.is_some_and(|p| p.distance(screen) <= HANDLE_RADIUS + 4.0)
    };
    let mut set_centre = |c: egui::Pos2| {
        settings.wm_placement = Placement::Custom {
            x: (c.x / img[0] as f32).clamp(0.0, 1.0),
            y: (c.y / img[1] as f32).clamp(0.0, 1.0),
        }
        .sanitized();
    };
    let mut changed = false;
    if response.drag_started_by(PointerButton::Primary) {
        if at_handle {
            st.drag = Some(Drag::Rotate);
        } else if on_image {
            let p = map.to_image(pointer.unwrap_or_default());
            // On the watermark: keep the grip; elsewhere: the centre jumps under the pointer.
            let centre = egui::pos2(frame.centre[0], frame.centre[1]);
            let grip = if frame.contains([p.x, p.y]) {
                centre - p
            } else {
                egui::Vec2::ZERO
            };
            st.drag = Some(Drag::Move(grip));
        }
    }
    if let Some(drag) = st.drag {
        if response.dragged_by(PointerButton::Primary) {
            if let Some(p) = pointer {
                let p = map.to_image(p);
                match drag {
                    Drag::Move(grip) => set_centre(p + grip),
                    Drag::Rotate => {
                        let angle = watermark::angle_towards(frame.centre, [p.x, p.y]);
                        let step = if ctx.input(|i| i.modifiers.shift) {
                            15.0
                        } else {
                            1.0
                        };
                        settings.wm_rotation =
                            watermark::wrap_degrees((angle / step).round() * step);
                    }
                }
                changed = true;
            }
            ctx.set_cursor_icon(CursorIcon::Grabbing);
        } else {
            st.drag = None;
        }
    } else if response.clicked_by(PointerButton::Primary) && on_image && !at_handle {
        set_centre(map.to_image(pointer.unwrap_or_default()));
        changed = true;
    } else if response.hovered() && at_handle {
        ctx.set_cursor_icon(CursorIcon::Grab);
    } else if on_image && response.hovered() {
        let p = map.to_image(pointer.unwrap_or_default());
        if frame.contains([p.x, p.y]) {
            ctx.set_cursor_icon(CursorIcon::Grab);
        }
    }
    changed
}

/// Paints the preview (or the unchanged image while "Original" is held) and, for the
/// watermark, a thin frame around it. `fallback`: paints the normal image.
pub fn paint(
    painter: &egui::Painter,
    map: Mapping,
    editor: &Editor,
    kind: EffectKind,
    fallback: impl FnOnce(),
) {
    match editor.effect.texture() {
        Some(texture) => {
            painter.image(
                texture.id(),
                map.image_rect,
                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                Color32::WHITE,
            );
        }
        None => fallback(),
    }
    if kind == EffectKind::Watermark
        && !editor.effect.show_original
        && let Some((placed, _)) = editor.effect.frame
    {
        let to_screen = |p: [f32; 2]| map.image_rect.min + vec2(p[0], p[1]) * map.scale;
        let corners = placed.corners().map(to_screen);
        let h = to_screen(placed.handle(HANDLE_GAP / map.scale));
        let top_middle = corners[0].lerp(corners[1], 0.5);
        for (width, color) in [(3.0, Color32::from_black_alpha(110)), (1.0, Color32::WHITE)] {
            let stroke = egui::Stroke::new(width, color);
            painter.add(egui::Shape::closed_line(corners.to_vec(), stroke));
            painter.line_segment([top_middle, h], stroke);
        }
        painter.circle(
            h,
            HANDLE_RADIUS,
            Color32::WHITE,
            egui::Stroke::new(1.5, Color32::from_black_alpha(160)),
        );
    }
}
