//! The image on screen: textures, drawing, zoom and pan.

pub mod animation;
pub mod info_bar;
pub mod input;
pub mod tiles;
pub mod view;

use eframe::egui::{
    self, Color32, ColorImage, Mesh, Pos2, Rect, TextureHandle, TextureOptions, Vec2,
};

use crate::decode::Orientation;
use crate::decode::animation::Frame;
use crate::loader::Prepared;
use animation::Playback;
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
    /// The file may be animated: its frames are decoded once it is shown.
    pub may_animate: bool,
    /// The frames were requested (or arrived).
    pub frames_requested: bool,
    /// Frames of an animated image (arrive after the first frame).
    pub animation: Option<Playback>,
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
            may_animate: prepared.may_animate,
            frames_requested: false,
            animation: None,
            uploaded_frame: 0,
        }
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

    /// Attaches the frames of an animation. Ignored if they do not fit the texture
    /// (a tiled giant animation plays as a still image).
    pub fn set_animation(&mut self, frames: Vec<Frame>) {
        let fits = match self.tiles.as_slice() {
            [tile] => frames
                .iter()
                .all(|f| f.image.resolution() == tile.texture.resolution()),
            _ => false,
        };
        if fits {
            self.animation = Some(Playback::new(frames));
            self.uploaded_frame = 0;
        } else {
            log::warn!("animation frames do not fit the texture, shown as still image");
        }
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
