//! The image on screen: textures, drawing, zoom and pan.

pub mod animation;
pub mod animation_bar;
pub mod folder_slider;
pub mod frame_export;
pub mod info_bar;
pub mod input;
pub mod linked;
pub mod playback_bar;
pub mod tiles;
pub mod view;

use eframe::egui::{
    self, Color32, ColorImage, Mesh, Pos2, Rect, TextureHandle, TextureOptions, Vec2,
};

use std::sync::Arc;

use crate::decode::animation::Frame;
use crate::decode::{self, Orientation};
use crate::loader::Prepared;
use animation::Playback;
use frame_export::VisibleFrame;
use tiles::TilePixels;

/// Texture settings for images.
const TEXTURE_OPTIONS: TextureOptions = TextureOptions {
    magnification: egui::TextureFilter::Nearest,
    minification: egui::TextureFilter::Linear,
    mipmap_mode: Some(egui::TextureFilter::Linear),
    ..TextureOptions::LINEAR
};

struct Tile {
    texture: TextureHandle,
    /// Place of the tile in the stored image, 0..1.
    uv: Rect,
}

/// How many pixels fit into `max_bytes` of textures, counted as `memory_bytes` does.
pub fn texture_pixels(max_bytes: usize) -> usize {
    max_bytes / 4 / 4 * 3
}

/// Why an animation is not shown whole.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum AnimationLimit {
    /// Only the first this many frames fit into memory.
    FirstFrames(usize),
    /// Too large to play at all.
    StillOnly,
}

/// The image currently on screen.
pub struct ShownImage {
    tiles: Vec<Tile>,
    /// Upright size in pixels at the file's full resolution.
    pub display_size: [usize; 2],
    /// Stored (texture) width divided by the original width: 1.0 = full resolution.
    pub texture_scale: f32,
    pub orientation: Orientation,
    pub format: &'static str,
    pub has_alpha: bool,
    pub file_size: u64,
    /// A full resolution decode was requested (for zooming in).
    pub full_requested: bool,
    /// The byte limit of a compared pair that made this version smaller than it could be.
    pub held_at: Option<usize>,
    /// The file may be animated: its frames are decoded once it is shown.
    pub may_animate: bool,
    /// The frames were requested (or arrived).
    pub frames_requested: bool,
    /// Frames of an animated image (arrive after the first frame).
    pub animation: Option<Playback>,
    /// Set when the file's animation is too large to show whole.
    pub animation_limit: Option<AnimationLimit>,
    /// Frame index whose pixels are in the texture.
    uploaded_frame: usize,
}

impl ShownImage {
    /// Uploads the decoded tiles to the GPU.
    pub fn upload(ctx: &egui::Context, path: &std::path::Path, prepared: Prepared) -> Self {
        let name = path.to_string_lossy().into_owned();
        let tiles = prepared
            .tiles
            .into_iter()
            .enumerate()
            .map(|(i, TilePixels { image, uv })| Tile {
                texture: ctx.load_texture(format!("{name}#{i}"), image, TEXTURE_OPTIONS),
                uv,
            })
            .collect();
        Self {
            tiles,
            display_size: prepared.orientation.display_size(prepared.original_size),
            texture_scale: prepared.texture_width as f32 / prepared.original_size[0].max(1) as f32,
            orientation: prepared.orientation,
            format: prepared.format,
            has_alpha: prepared.has_alpha,
            file_size: prepared.file_size,
            full_requested: !prepared.refinable,
            held_at: None,
            may_animate: prepared.may_animate,
            frames_requested: false,
            animation: None,
            animation_limit: None,
            uploaded_frame: 0,
        }
    }

    /// This version was made smaller to fit into `max_bytes`: the same limit cannot bring
    /// anything more.
    pub fn hold_at(&mut self, max_bytes: usize) {
        self.held_at = Some(max_bytes);
        self.full_requested = true;
    }

    /// Whether a full resolution request can still bring something sharper, under
    /// `max_bytes` of texture memory if there is a limit.
    pub fn wants_full(&self, max_bytes: Option<usize>) -> bool {
        let raised = self
            .held_at
            .is_some_and(|held| max_bytes.is_none_or(|max| max > held));
        (!self.full_requested || raised)
            && max_bytes.is_none_or(|max| {
                let [w, h] = self.display_size;
                decode::largest_within(self.format, [w, h], texture_pixels(max))
                    > self.texture_pixels()
            })
    }

    /// Smaller than the file because the full picture does not fit into `max_bytes`.
    pub fn reduced_by(&self, max_bytes: usize) -> bool {
        let [w, h] = self.display_size;
        self.format != "SVG" && self.texture_pixels() < w * h && texture_pixels(max_bytes) < w * h
    }

    fn texture_pixels(&self) -> usize {
        self.tiles
            .iter()
            .map(|t| t.texture.resolution()[0] * t.texture.resolution()[1])
            .sum()
    }

    /// Approximate memory: GPU textures (4 bytes per pixel plus one third for the mipmaps)
    /// and the frames of an animation.
    pub fn memory_bytes(&self) -> usize {
        let gpu: usize = self
            .tiles
            .iter()
            .map(|t| t.texture.resolution()[0] * t.texture.resolution()[1] * 4 * 4 / 3)
            .sum();
        gpu + self.animation.as_ref().map_or(0, Playback::bytes)
    }

    /// Attaches the frames of an animation; `cut`: the file has more than these. A tiled
    /// giant animation (frames that do not fit the texture) plays as a still image.
    pub fn set_animation(&mut self, frames: Vec<Frame>, cut: bool) {
        if frames.len() < 2 {
            self.animation_limit = cut.then_some(AnimationLimit::StillOnly);
            return;
        }
        let fits = match self.tiles.as_slice() {
            [tile] => frames
                .iter()
                .all(|f| f.image.resolution() == tile.texture.resolution()),
            _ => false,
        };
        if fits {
            self.animation_limit = cut.then_some(AnimationLimit::FirstFrames(frames.len()));
            self.animation = Some(Playback::new(frames));
            self.uploaded_frame = 0;
        } else {
            log::warn!("animation frames do not fit the texture, shown as still image");
            self.animation_limit = Some(AnimationLimit::StillOnly);
        }
    }

    /// The animation frame in the texture now, with how it is turned on screen. None for a
    /// still image (and until the frames are decoded).
    pub fn visible_frame(&self) -> Option<VisibleFrame> {
        let playback = self.animation.as_ref()?;
        let frame = playback.frames.get(self.uploaded_frame)?;
        Some(VisibleFrame {
            image: Arc::clone(&frame.image),
            orientation: self.orientation,
            index: self.uploaded_frame,
            count: playback.frames.len(),
        })
    }

    /// Moves the animation to the frame due at `now` and uploads it if it changed.
    /// Returns the seconds until the next frame (None: not animated or paused).
    pub fn animate(&mut self, now: f64) -> Option<f64> {
        let playback = self.animation.as_mut()?;
        playback.advance(now);
        if playback.index != self.uploaded_frame {
            let image = playback.frames[playback.index].image.clone();
            self.tiles[0].texture.set(image, TEXTURE_OPTIONS);
            self.uploaded_frame = playback.index;
        }
        playback.wait(now)
    }

    /// Turns the image on screen by `op` (after a lossless rotation of the file, or as a
    /// view-only rotation). The texture stays; only the drawing changes.
    pub fn reorient(&mut self, op: Orientation) {
        let stored = self.orientation.display_size(self.display_size);
        self.orientation = self.orientation.then(op);
        self.display_size = self.orientation.display_size(stored);
    }

    pub fn display_size_vec(&self) -> Vec2 {
        Vec2::new(self.display_size[0] as f32, self.display_size[1] as f32)
    }

    /// Draws the image into `rect` (screen coordinates), applying the EXIF orientation.
    pub fn paint(&self, painter: &egui::Painter, rect: Rect) {
        self.paint_rotated(painter, rect, 0.0);
    }

    /// Like `paint`, turned by `degrees` (clockwise) around the centre of `rect`
    /// (the preview of straightening; the GPU does the turning).
    pub fn paint_rotated(&self, painter: &egui::Painter, rect: Rect, degrees: f32) {
        let (sin, cos) = degrees.to_radians().sin_cos();
        let c = rect.center();
        let to_screen = |(x, y): (f32, f32)| {
            let p = Pos2::new(
                rect.left() + x * rect.width(),
                rect.top() + y * rect.height(),
            );
            let d = p - c;
            Pos2::new(c.x + d.x * cos - d.y * sin, c.y + d.x * sin + d.y * cos)
        };
        for tile in &self.tiles {
            let corners = [
                (tile.uv.min.x, tile.uv.min.y, 0.0, 0.0),
                (tile.uv.max.x, tile.uv.min.y, 1.0, 0.0),
                (tile.uv.max.x, tile.uv.max.y, 1.0, 1.0),
                (tile.uv.min.x, tile.uv.max.y, 0.0, 1.0),
            ];
            let mut mesh = Mesh::with_texture(tile.texture.id());
            for (u, v, tu, tv) in corners {
                let pos = to_screen(self.orientation.display_uv(u, v));
                mesh.vertices.push(egui::epaint::Vertex {
                    pos,
                    uv: Pos2::new(tu, tv),
                    color: Color32::WHITE,
                });
            }
            mesh.add_triangle(0, 1, 2);
            mesh.add_triangle(0, 2, 3);
            painter.add(mesh);
        }
    }
}

impl ShownImage {
    /// Draws every tile once, 1 point large and practically invisible, in a corner of `area`.
    pub fn warm_up(&self, painter: &egui::Painter, area: Rect) {
        let spot = Rect::from_min_size(area.min, Vec2::splat(1.0));
        let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
        for tile in &self.tiles {
            painter.image(tile.texture.id(), spot, uv, Color32::from_white_alpha(1));
        }
    }
}

/// A repeating checkerboard drawn behind transparent images.
pub struct Checkerboard {
    texture: TextureHandle,
}

impl Checkerboard {
    pub fn new(ctx: &egui::Context) -> Self {
        let (a, b) = crate::theme::CHECKER;
        let image = ColorImage::new([2, 2], vec![a, b, b, a]);
        Self {
            texture: ctx.load_texture("checkerboard", image, TextureOptions::NEAREST_REPEAT),
        }
    }

    pub fn paint(&self, painter: &egui::Painter, rect: Rect) {
        let cell = 8.0;
        let uv = Rect::from_min_max(
            Pos2::ZERO,
            Pos2::new(rect.width() / (2.0 * cell), rect.height() / (2.0 * cell)),
        );
        painter.image(self.texture.id(), rect, uv, Color32::WHITE);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(ctx: &egui::Context, size: [usize; 2]) -> ShownImage {
        let image = ColorImage::filled(size, Color32::BLACK);
        ShownImage::upload(
            ctx,
            std::path::Path::new("a.gif"),
            Prepared {
                tiles: tiles::split(image, tiles::MAX_TILE_SIDE),
                original_size: size,
                texture_width: size[0],
                orientation: Orientation::Normal,
                format: "GIF",
                has_alpha: false,
                file_size: 1,
                refinable: false,
                may_animate: true,
            },
        )
    }

    fn frames(n: usize, size: [usize; 2]) -> Vec<Frame> {
        (0..n)
            .map(|i| Frame {
                image: Arc::new(ColorImage::filled(size, Color32::from_gray(i as u8 * 10))),
                delay_ms: 100,
            })
            .collect()
    }

    #[test]
    fn the_copied_frame_is_the_visible_one() {
        let ctx = egui::Context::default();
        let mut image = shown(&ctx, [3, 2]);
        assert!(image.visible_frame().is_none(), "frames not decoded yet");
        image.set_animation(frames(5, [3, 2]), false);
        image.animate(0.0);
        image.animation.as_mut().unwrap().step(3);
        // Not yet uploaded: the screen still shows the first one.
        assert_eq!(image.visible_frame().unwrap().index, 0);
        image.animate(0.1);
        image.reorient(Orientation::Rotate90);
        let frame = image.visible_frame().unwrap();
        assert_eq!((frame.index, frame.count), (3, 5));
        assert_eq!(frame.upright().resolution(), [2, 3]);
        assert_eq!(frame.upright().pixels()[0], Color32::from_gray(30));
    }

    #[test]
    fn too_large_animations_say_so() {
        let ctx = egui::Context::default();
        let limit = |frames: Vec<Frame>, cut: bool| {
            let mut image = shown(&ctx, [3, 2]);
            image.set_animation(frames, cut);
            (image.animation.is_some(), image.animation_limit)
        };
        assert_eq!(limit(frames(3, [3, 2]), false), (true, None));
        assert_eq!(
            limit(frames(3, [3, 2]), true),
            (true, Some(AnimationLimit::FirstFrames(3)))
        );
        let still = (false, Some(AnimationLimit::StillOnly));
        assert_eq!(limit(frames(1, [3, 2]), true), still);
        assert_eq!(limit(Vec::new(), true), still);
        // Frames that do not fit the texture.
        assert_eq!(limit(frames(3, [4, 4]), false), still);
        assert_eq!(limit(frames(1, [3, 2]), false), (false, None));
    }

    #[test]
    fn a_held_version_is_not_asked_for_again_under_the_same_limit() {
        let ctx = egui::Context::default();
        let bytes = |pixels: usize| pixels * 16 / 3 + 16;
        // A reduced JPEG, half of 800 x 400.
        let mut image = shown(&ctx, [400, 200]);
        image.display_size = [800, 400];
        image.format = "JPEG";
        image.full_requested = false;
        assert!(image.wants_full(None));
        // Nothing larger than what is shown fits: not even asked once.
        assert!(!image.wants_full(Some(bytes(400 * 200))));
        assert!(image.wants_full(Some(bytes(600 * 300))));
        image.hold_at(bytes(200_000));
        assert!(!image.wants_full(Some(bytes(200_000))));
        // A raised limit or a single picture can bring more.
        assert!(image.wants_full(Some(bytes(400_000))));
        assert!(image.wants_full(None));
        // Sharp already, or asked for: nothing changes without a limit.
        let mut full = shown(&ctx, [3, 2]);
        full.full_requested = true;
        assert!(!full.wants_full(None));
    }
}
