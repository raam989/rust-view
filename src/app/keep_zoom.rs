//! Keep zoom while paging (Z): every following picture gets the zoom and place of the last
//! view the user set by hand. Not saved; off at start.

use std::path::PathBuf;

use eframe::egui;

use super::RustViewApp;
use crate::viewer::linked;
use crate::viewer::view::{Frame, View};

/// How long a picture has to stay before its full resolution is loaded while the zoom is
/// kept: a held arrow key then starts no decode that nobody sees.
const FULL_DELAY: f64 = 0.15;

#[derive(Default)]
pub(super) struct KeepZoom {
    on: bool,
    /// The last zoomed view the user set, with its frame; None: fitted.
    anchor: Option<(View, Frame)>,
    /// The frame of the picture in the viewer in the current frame (not a video, not the
    /// editor, not a slideshow).
    frame: Option<Frame>,
    /// A newly drawn picture still waits for its view.
    pending: bool,
    /// The user zoomed or moved the picture drawn now.
    by_hand: bool,
    /// When the picture drawn now came on screen.
    since: f64,
}

impl KeepZoom {
    pub(super) fn is_on(&self) -> bool {
        self.on
    }

    fn toggle(&mut self, view: &View) {
        self.on = !self.on;
        self.pending = false;
        self.anchor = None;
        if let Some(frame) = self.frame {
            self.user_changed(view, frame);
        }
    }

    /// The newly drawn picture gets no kept view after all.
    pub(super) fn cancel_pending(&mut self) {
        self.pending = false;
    }

    /// Start over fitted (an unrelated picture); stays on or off.
    pub(super) fn restart(&mut self) {
        self.anchor = None;
    }

    /// Another picture was drawn, its view reset.
    pub(super) fn picture_drawn(&mut self, now: f64, slideshow: bool) {
        self.pending = self.on && !slideshow;
        self.by_hand = false;
        self.since = now;
    }

    /// The view of the picture drawn now was reset (it was turned): the kept one comes back.
    pub(super) fn view_was_reset(&mut self) {
        self.pending = self.on;
    }

    /// Once per frame, before the input: `frame` of the picture in the viewer, if there is
    /// one. A newly drawn picture gets the kept view.
    pub(super) fn place(&mut self, frame: Option<Frame>, view: &mut View) {
        self.frame = frame;
        let Some(frame) = frame else {
            return;
        };
        if std::mem::take(&mut self.pending)
            && let Some((anchor, anchor_frame)) = &self.anchor
        {
            *view = linked::carry(anchor, anchor_frame, &frame);
        }
    }

    /// The user's input changed the view of the picture in `frame`.
    pub(super) fn user_changed(&mut self, view: &View, frame: Frame) {
        self.by_hand = true;
        self.anchor = (!view.fit).then_some((*view, frame));
    }

    /// Whether the full resolution may be requested now: `Err` has the seconds still to
    /// wait. `paging_on`: another picture is wanted already.
    fn full_resolution_due(&self, now: f64, paging_on: bool) -> Result<bool, f64> {
        if !self.on || self.by_hand {
            return Ok(true);
        }
        if paging_on {
            // Its arrival draws a new frame.
            return Ok(false);
        }
        let left = FULL_DELAY - (now - self.since);
        if left > 0.0 { Err(left) } else { Ok(true) }
    }
}

impl RustViewApp {
    /// Z and the menu item.
    pub(super) fn toggle_keep_zoom(&mut self, now: f64) {
        if self.editing() || self.slideshow.is_some() {
            return;
        }
        self.keep_zoom.toggle(&self.view);
        log::info!("keep zoom: {}", self.keep_zoom.is_on());
        self.info_bar.mark_activity(now);
    }

    /// Opens a file the user picked from outside (Finder, a drop, the dialog): unless it
    /// is on screen already, the kept zoom starts over fitted.
    pub(super) fn open_new(&mut self, path: PathBuf) {
        if self.drawn.as_ref() != Some(&path) {
            self.keep_zoom.restart();
        }
        if crate::media::named_like_a_file(&path) {
            self.recent.opened_file(&path);
        }
        self.open(path);
    }

    /// The grid was left for `target`.
    pub(super) fn keep_zoom_after_grid(&mut self, came_from: Option<PathBuf>, target: &PathBuf) {
        if came_from.as_ref() != Some(target) {
            self.keep_zoom.restart();
            // The picture may be drawn already (a file operation in the grid).
            if self.drawn.as_ref() == Some(target) {
                self.view.reset();
            }
        }
    }

    /// True if the full resolution of the drawn picture may be requested in this frame;
    /// while it has to wait, the repaint for then is scheduled.
    pub(super) fn full_resolution_due(&self, ctx: &egui::Context) -> bool {
        let now = ctx.input(|i| i.time);
        match self
            .keep_zoom
            .full_resolution_due(now, self.wanted != self.drawn)
        {
            Ok(due) => due,
            Err(wait) => {
                ctx.request_repaint_after(std::time::Duration::from_secs_f64(wait));
                false
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use eframe::egui::{Pos2, Rect, Vec2};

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

    /// Pages to a picture: drawn with a reset view, then placed.
    fn page(keep: &mut KeepZoom, frame: Option<Frame>) -> View {
        let mut view = View::default();
        keep.picture_drawn(1.0, false);
        keep.place(frame, &mut view);
        view
    }

    fn zoomed(keep: &mut KeepZoom, f: Frame) -> View {
        let mut view = View::default();
        keep.place(Some(f), &mut view);
        view.zoom_at(6.0, Pos2::new(150.0, 200.0), &f);
        keep.user_changed(&view, f);
        view
    }

    fn same(a: &View, b: &View, f: &Frame) {
        let (a, b) = (a.image_rect(f), b.image_rect(f));
        assert!((a.min - b.min).length() < 0.01, "{a:?} {b:?}");
        assert!((a.max - b.max).length() < 0.01, "{a:?} {b:?}");
    }

    #[test]
    fn a_narrow_picture_and_a_video_do_not_lose_the_view() {
        let f = frame(4000.0, 3000.0);
        let mut keep = KeepZoom::default();
        keep.toggle(&View::default());
        let view = zoomed(&mut keep, f);
        let narrow = frame(100.0, 4000.0);
        let on_narrow = page(&mut keep, Some(narrow));
        assert_eq!(on_narrow.centre(&narrow).x, 0.5);
        // A video or a failed file has no frame here: stays reset.
        assert!(page(&mut keep, None).fit);
        same(&page(&mut keep, Some(f)), &view, &f);
    }

    #[test]
    fn going_back_to_fit_stays_fit() {
        let f = frame(4000.0, 3000.0);
        let mut keep = KeepZoom::default();
        keep.toggle(&View::default());
        let mut view = zoomed(&mut keep, f);
        view.reset();
        keep.user_changed(&view, f);
        assert!(page(&mut keep, Some(f)).fit);
    }

    #[test]
    fn switching_on_takes_the_view_on_screen() {
        let f = frame(4000.0, 3000.0);
        let mut keep = KeepZoom::default();
        let view = zoomed(&mut keep, f);
        keep.toggle(&view);
        same(&page(&mut keep, Some(f)), &view, &f);
        keep.restart();
        assert!(page(&mut keep, Some(f)).fit);
        assert!(keep.is_on());
    }

    #[test]
    fn off_and_slideshow_leave_the_view_reset() {
        let f = frame(4000.0, 3000.0);
        let mut keep = KeepZoom::default();
        zoomed(&mut keep, f);
        assert!(page(&mut keep, Some(f)).fit);
        keep.toggle(&View::default());
        zoomed(&mut keep, f);
        let mut view = View::default();
        keep.picture_drawn(1.0, true);
        keep.place(Some(f), &mut view);
        assert!(view.fit);
        // The anchor is still there afterwards.
        assert!(!page(&mut keep, Some(f)).fit);
    }

    #[test]
    fn full_resolution_waits_only_while_the_zoom_is_kept() {
        let mut keep = KeepZoom::default();
        keep.picture_drawn(10.0, false);
        assert_eq!(keep.full_resolution_due(10.0, false), Ok(true));
        assert_eq!(keep.full_resolution_due(10.0, true), Ok(true));
        keep.toggle(&View::default());
        keep.picture_drawn(10.0, false);
        let wait = keep.full_resolution_due(10.05, false).unwrap_err();
        assert!((wait - 0.1).abs() < 1e-9);
        assert_eq!(keep.full_resolution_due(10.05, true), Ok(false));
        assert_eq!(keep.full_resolution_due(10.2, false), Ok(true));
        keep.user_changed(&View::default(), frame(10.0, 10.0));
        assert_eq!(keep.full_resolution_due(10.0, false), Ok(true));
    }
}
