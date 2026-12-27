//! The maths of linked views: two pictures side by side showing the same part, and the zoom
//! kept while paging. Pure functions of `View` and `Frame`.
//!
//! Shared between pictures: the image point (0..1 on both axes) in the middle of the area,
//! and the zoom relative to the picture's size.

use eframe::egui::Vec2;

use super::view::{Frame, View};

/// The linear size of `a` relative to `b`, by pixel count.
fn size_ratio(a: &Frame, b: &Frame) -> f32 {
    ((a.image.x * a.image.y) / (b.image.x * b.image.y)).sqrt()
}

/// `frame` as one side of a comparison with the picture of `other`: fitted, the smaller
/// picture may be enlarged as far as the larger one can be drawn (its 1:1).
pub fn matched(frame: Frame, other: &Frame) -> Frame {
    Frame {
        fit_limit: size_ratio(other, &frame).max(1.0),
        ..frame
    }
}

/// The view of `to` that shows what `view` shows of `from`, its centre moved by `shift`.
/// A fitted view stays fitted.
fn transfer(view: &View, from: &Frame, to: &Frame, shift: Vec2) -> View {
    if view.fit {
        return View::default();
    }
    View::at(
        view.centre(from) + shift,
        view.scale(from) * size_ratio(from, to),
        to,
    )
}

/// The view of the next picture when the zoom is kept while paging.
pub fn carry(old: &View, old_frame: &Frame, new_frame: &Frame) -> View {
    transfer(old, old_frame, new_frame, Vec2::ZERO)
}

/// Ties the other side of a comparison to the active one.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Link {
    /// The other side's centre minus the active side's, in normalized image units.
    offset: Vec2,
}

impl Link {
    /// Links two views that were moved independently, keeping how their positions differ.
    /// Only the position is kept: a difference in zoom is not, the other side takes the
    /// active side's zoom again.
    pub fn capture(active: &View, active_frame: &Frame, other: &View, other_frame: &Frame) -> Self {
        Self {
            offset: other.centre(other_frame) - active.centre(active_frame),
        }
    }

    /// The other side's view, derived anew from the active one every frame: clamping on
    /// the other side changes neither the active view nor the offset. A fitted active
    /// view clears the offset.
    pub fn follow(&mut self, active: &View, active_frame: &Frame, other_frame: &Frame) -> View {
        if active.fit {
            self.offset = Vec2::ZERO;
        }
        transfer(active, active_frame, other_frame, self.offset)
    }

    /// The same link seen from the other side, for when the active side changes.
    pub fn swapped(self) -> Self {
        Self {
            offset: -self.offset,
        }
    }
}

#[cfg(test)]
mod tests {
    use eframe::egui::{Pos2, Rect};

    use super::*;

    fn frame(w: f32, h: f32) -> Frame {
        Frame {
            area: Rect::from_min_size(Pos2::ZERO, Vec2::new(600.0, 700.0)),
            image: Vec2::new(w, h),
            pixels_per_point: 2.0,
            enlarge: false,
            fit_limit: 1.0,
        }
    }

    /// A large picture and its half size version, matched.
    fn pair() -> (Frame, Frame) {
        let (large, small) = (frame(4000.0, 3000.0), frame(2000.0, 1500.0));
        (matched(large, &small), matched(small, &large))
    }

    fn near(a: Vec2, b: Vec2) {
        assert!((a - b).length() < 1e-3, "{a:?} != {b:?}");
    }

    /// The image point of `view` at the screen position `at`, 0..1.
    fn point(view: &View, f: &Frame, at: Pos2) -> Vec2 {
        let rect = view.image_rect(f);
        (at - rect.min) / rect.size()
    }

    fn same_rect(a: &View, af: &Frame, b: &View, bf: &Frame) {
        let (a, b) = (a.image_rect(af), b.image_rect(bf));
        near(a.min.to_vec2(), b.min.to_vec2());
        near(a.size(), b.size());
    }

    #[test]
    fn small_version_is_drawn_like_the_large_one() {
        let (large, small) = pair();
        let mut link = Link::default();
        let mut v = View::default();
        // Fitted.
        let other = link.follow(&v, &large, &small);
        assert!(other.fit);
        same_rect(&v, &large, &other, &small);
        // Zoomed and moved, from either side.
        v.zoom_at(5.0, Pos2::new(200.0, 300.0), &large);
        let other = link.follow(&v, &large, &small);
        same_rect(&v, &large, &other, &small);
        let back = link.follow(&other, &small, &large);
        same_rect(&v, &large, &back, &large);
    }

    #[test]
    fn matching_only_enlarges_the_smaller_one() {
        let (large, small) = pair();
        assert_eq!((large.fit_limit, small.fit_limit), (1.0, 2.0));
        // Small enough for both to stay below the area: the larger one is at 1:1.
        let (a, b) = (frame(400.0, 300.0), frame(200.0, 150.0));
        let (a, b) = (matched(a, &b), matched(b, &a));
        assert_eq!(a.fit_scale(), 0.5);
        assert_eq!(b.fit_scale(), 1.0);
    }

    #[test]
    fn equal_pixel_counts_have_equal_percentages() {
        let (wide, tall) = (frame(4000.0, 3000.0), frame(3000.0, 4000.0));
        let (wide, tall) = (matched(wide, &tall), matched(tall, &wide));
        assert_eq!((wide.fit_limit, tall.fit_limit), (1.0, 1.0));
        let mut v = View::default();
        v.zoom_to(0.5, wide.area.center(), &wide);
        let other = Link::default().follow(&v, &wide, &tall);
        assert_eq!(v.percent(&wide), 100.0);
        assert_eq!(other.percent(&tall), 100.0);
    }

    #[test]
    fn cursor_zoom_keeps_the_point_on_both_sides() {
        let (large, small) = pair();
        let mut link = Link::default();
        let mut v = View::default();
        v.zoom_at(6.0, large.area.center(), &large);
        let anchor = Pos2::new(400.0, 250.0);
        let other = link.follow(&v, &large, &small);
        let (a, b) = (point(&v, &large, anchor), point(&other, &small, anchor));
        v.zoom_at(1.5, anchor, &large);
        let other = link.follow(&v, &large, &small);
        near(point(&v, &large, anchor), a);
        near(point(&other, &small, anchor), b);
    }

    #[test]
    fn relinking_keeps_the_offset_and_fit_clears_it() {
        let (large, small) = pair();
        let mut v = View::default();
        v.zoom_at(6.0, large.area.center(), &large);
        // Unlinked, the other side was moved and zoomed on its own.
        let mut other = View::default();
        other.zoom_at(2.0, Pos2::new(100.0, 100.0), &small);
        let shift = other.centre(&small) - v.centre(&large);
        assert!(shift.length() > 0.05);
        let mut link = Link::capture(&v, &large, &other, &small);
        let followed = link.follow(&v, &large, &small);
        near(followed.centre(&small), other.centre(&small));
        assert_eq!(followed.percent(&small), v.percent(&large) * 2.0);
        v.pan(Vec2::new(40.0, -30.0), &large);
        let followed = link.follow(&v, &large, &small);
        near(followed.centre(&small) - v.centre(&large), shift);
        // Changing sides moves neither.
        let back = link.swapped().follow(&followed, &small, &large);
        near(back.centre(&large), v.centre(&large));

        v.reset();
        assert!(link.follow(&v, &large, &small).fit);
        assert_eq!(link, Link::default());
    }

    #[test]
    fn clamping_the_other_side_does_not_feed_back() {
        let (large, small) = pair();
        let mut v = View::default();
        v.zoom_at(6.0, large.area.center(), &large);
        let mut other = v;
        other = Link::default().follow(&other, &large, &small);
        other.pan(Vec2::new(-200.0, 0.0), &small);
        let mut link = Link::capture(&v, &large, &other, &small);
        let start = link;
        let middle = link.follow(&v, &large, &small);

        // The active side goes to its right edge: the other one would be past its own.
        v.pan(Vec2::new(-1e6, 0.0), &large);
        let before = v.image_rect(&large);
        let followed = link.follow(&v, &large, &small);
        assert!((followed.image_rect(&small).right() - small.area.right()).abs() < 1e-3);
        assert_eq!(v.image_rect(&large), before);
        assert_eq!(link, start);

        v.zoom_to(v.scale(&large), large.area.center(), &large);
        v.pan(
            (v.centre(&large) - Vec2::splat(0.5)) * before.size(),
            &large,
        );
        same_rect(&middle, &small, &link.follow(&v, &large, &small), &small);
    }

    #[test]
    fn areas_of_different_size_share_the_centre() {
        let (large, mut small) = pair();
        small.area = Rect::from_min_size(Pos2::new(600.0, 0.0), Vec2::new(500.0, 400.0));
        let mut v = View::default();
        v.zoom_at(6.0, Pos2::new(250.0, 300.0), &large);
        let other = Link::default().follow(&v, &large, &small);
        near(other.centre(&small), v.centre(&large));
        assert_eq!(other.percent(&small), v.percent(&large) * 2.0);
    }

    #[test]
    fn paging_keeps_place_and_size() {
        let (old, new) = (frame(4000.0, 3000.0), frame(2000.0, 1500.0));
        assert!(carry(&View::default(), &old, &new).fit);
        let mut v = View::default();
        v.zoom_at(6.0, Pos2::new(200.0, 300.0), &old);
        let next = carry(&v, &old, &new);
        assert!(!next.fit);
        same_rect(&v, &old, &next, &new);
        // A side narrower than the area is centred.
        let narrow = frame(300.0, 4000.0);
        let mut v = View::default();
        v.zoom_to(0.5, Pos2::new(100.0, 100.0), &old);
        let next = carry(&v, &old, &narrow);
        assert_eq!(next.centre(&narrow).x, 0.5);
        assert!(next.centre(&narrow).y < 0.5);
    }

    #[test]
    fn zoom_stays_within_the_limits() {
        let (old, new) = (frame(4000.0, 3000.0), frame(400.0, 300.0));
        let mut v = View::default();
        v.zoom_to(old.max_scale(), old.area.center(), &old);
        assert_eq!(carry(&v, &old, &new).scale(&new), new.max_scale());
        v.zoom_to(old.min_scale(), old.area.center(), &old);
        assert!((carry(&v, &old, &new).scale(&new) - new.min_scale()).abs() < 1e-6);
    }
}
