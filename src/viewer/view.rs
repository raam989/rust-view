//! Zoom and pan state of the viewer.
//!
//! Units: `scale` is screen points per image pixel; `offset` is where the image center is,
//! relative to the center of the viewing area, in points.

use eframe::egui::{Pos2, Rect, Vec2};

/// Largest zoom: one image pixel = 32 physical pixels.
/// The largest zoom (physical pixels per image pixel); SVG full renders need no more detail.
pub const MAX_PHYSICAL_ZOOM: f32 = 32.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct View {
    /// Fit mode follows the window size; any zoom or pan leaves it.
    pub fit: bool,
    scale: f32,
    offset: Vec2,
}

impl Default for View {
    fn default() -> Self {
        Self {
            fit: true,
            scale: 1.0,
            offset: Vec2::ZERO,
        }
    }
}

/// What the view needs to know about the image and the screen.
#[derive(Debug, Clone, Copy)]
pub struct Frame {
    pub area: Rect,
    /// Upright image size in pixels (original resolution).
    pub image: Vec2,
    pub pixels_per_point: f32,
    /// Fitting may enlarge (videos fill the window, small images stay 1:1).
    pub enlarge: bool,
    /// Without `enlarge`, the largest fitted zoom in physical pixels per image pixel:
    /// 1.0, or more for the smaller of two compared pictures (see `linked::matched`).
    pub fit_limit: f32,
}

impl Frame {
    /// Large images shrink to the area, small ones stop at `fit_limit` (unless `enlarge`).
    pub fn fit_scale(&self) -> f32 {
        let fit = (self.area.width() / self.image.x).min(self.area.height() / self.image.y);
        if self.enlarge {
            fit
        } else {
            fit.min(self.fit_limit / self.pixels_per_point)
        }
    }

    pub fn min_scale(&self) -> f32 {
        (64.0 / self.image.x.max(self.image.y)).min(self.fit_scale())
    }

    pub fn max_scale(&self) -> f32 {
        MAX_PHYSICAL_ZOOM / self.pixels_per_point
    }
}

impl View {
    pub fn scale(&self, f: &Frame) -> f32 {
        if self.fit { f.fit_scale() } else { self.scale }
    }

    /// A zoomed view with the image point `centre` (0..1 on both axes) in the middle of the
    /// area, as far as the image edges allow. `scale` is kept within the zoom limits.
    pub fn at(centre: Vec2, scale: f32, f: &Frame) -> Self {
        let scale = scale.clamp(f.min_scale(), f.max_scale());
        let mut view = Self {
            fit: false,
            scale,
            offset: (Vec2::splat(0.5) - centre) * f.image * scale,
        };
        view.clamp(f);
        view
    }

    /// The image point in the middle of the area, 0..1 on both axes.
    pub fn centre(&self, f: &Frame) -> Vec2 {
        if self.fit {
            return Vec2::splat(0.5);
        }
        Vec2::splat(0.5) - self.offset / (f.image * self.scale)
    }

    /// Zoom in percent of physical pixels (100 = 1:1).
    pub fn percent(&self, f: &Frame) -> f32 {
        self.scale(f) * f.pixels_per_point * 100.0
    }

    /// Where the image is drawn, in screen points.
    pub fn image_rect(&self, f: &Frame) -> Rect {
        let offset = if self.fit { Vec2::ZERO } else { self.offset };
        Rect::from_center_size(f.area.center() + offset, f.image * self.scale(f))
    }

    /// True if the image is larger than the area in some direction (panning is possible).
    pub fn can_pan(&self, f: &Frame) -> bool {
        let size = f.image * self.scale(f);
        size.x > f.area.width() + 0.5 || size.y > f.area.height() + 0.5
    }

    /// Multiplies the zoom by `factor`, keeping the image point under `anchor` in place.
    pub fn zoom_at(&mut self, factor: f32, anchor: Pos2, f: &Frame) {
        let old = self.scale(f);
        let new = (old * factor).clamp(f.min_scale(), f.max_scale());
        let offset = if self.fit { Vec2::ZERO } else { self.offset };
        let from_center = anchor - f.area.center();
        self.offset = from_center - (from_center - offset) * (new / old);
        self.scale = new;
        self.fit = false;
        self.clamp(f);
    }

    /// Sets an absolute zoom (in points per image pixel), anchored at `anchor`.
    pub fn zoom_to(&mut self, scale: f32, anchor: Pos2, f: &Frame) {
        let factor = scale / self.scale(f);
        self.zoom_at(factor, anchor, f);
    }

    /// Back to fit-to-window.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Toggles between fit and 1:1 (one image pixel = one physical pixel).
    pub fn toggle_fit_one_to_one(&mut self, anchor: Pos2, f: &Frame) {
        let one = 1.0 / f.pixels_per_point;
        if self.fit && (f.fit_scale() - one).abs() > f32::EPSILON {
            self.zoom_to(one, anchor, f);
        } else {
            self.reset();
        }
    }

    /// Moves the image by `delta` points.
    pub fn pan(&mut self, delta: Vec2, f: &Frame) {
        if self.fit {
            // Panning a fitted image that is larger than the area (cannot happen) or not: stay.
            if !self.can_pan(f) {
                return;
            }
            self.scale = f.fit_scale();
            self.fit = false;
        }
        self.offset += delta;
        self.clamp(f);
    }

    /// After the area changed (the tool panel moved): a zoomed image gives up no more of
    /// the area than panning would allow.
    pub fn keep_inside(&mut self, f: &Frame) {
        if !self.fit {
            self.clamp(f);
        }
    }

    /// Keeps the image edges from moving inside the area; centers sides that fit.
    fn clamp(&mut self, f: &Frame) {
        let size = f.image * self.scale;
        let limit = |img: f32, area: f32| ((img - area) / 2.0).max(0.0);
        let (lx, ly) = (
            limit(size.x, f.area.width()),
            limit(size.y, f.area.height()),
        );
        self.offset.x = self.offset.x.clamp(-lx, lx);
        self.offset.y = self.offset.y.clamp(-ly, ly);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame() -> Frame {
        Frame {
            area: Rect::from_min_size(Pos2::ZERO, Vec2::new(1000.0, 500.0)),
            image: Vec2::new(4000.0, 2000.0),
            pixels_per_point: 2.0,
            enlarge: false,
            fit_limit: 1.0,
        }
    }

    #[test]
    fn fit_shrinks_large_and_keeps_small_at_one_to_one() {
        assert_eq!(frame().fit_scale(), 0.25);
        let small = Frame {
            image: Vec2::new(100.0, 50.0),
            ..frame()
        };
        assert_eq!(small.fit_scale(), 0.5); // 1 image px = 1 physical px on a 2x screen
        let video = Frame {
            enlarge: true,
            ..small
        };
        assert_eq!(video.fit_scale(), 10.0); // fills the area
    }

    #[test]
    fn zoom_keeps_point_under_cursor() {
        let f = frame();
        let mut v = View::default();
        let anchor = Pos2::new(800.0, 100.0);
        let rect = v.image_rect(&f);
        let image_point = (anchor - rect.min) / v.scale(&f);
        v.zoom_at(2.0, anchor, &f);
        let rect = v.image_rect(&f);
        let after = rect.min + image_point * v.scale(&f);
        assert!((after - anchor).length() < 0.01, "{after:?}");
    }

    #[test]
    fn pan_is_clamped_to_image_edges() {
        let f = frame();
        let mut v = View::default();
        v.zoom_at(4.0, f.area.center(), &f); // image is now 4000x2000 points
        v.pan(Vec2::new(1e6, 1e6), &f);
        let rect = v.image_rect(&f);
        assert_eq!(rect.left(), f.area.left());
        assert_eq!(rect.top(), f.area.top());
    }

    #[test]
    fn toggle_goes_to_one_to_one_and_back() {
        let f = frame();
        let mut v = View::default();
        v.toggle_fit_one_to_one(f.area.center(), &f);
        assert_eq!(v.percent(&f), 100.0);
        v.toggle_fit_one_to_one(f.area.center(), &f);
        assert!(v.fit);
    }
}
