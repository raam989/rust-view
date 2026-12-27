//! Two pictures side by side (D).
//!
//! The active side is the app's `wanted` / `drawn` / `view` / `index`, so every existing
//! operation acts on the right file; `Compare` holds the other one. The leader is the side
//! that last got zoom or pan input: while the sides are linked, the other one is derived
//! from it in every frame.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, Stroke, Vec2};

use super::{MB, RustViewApp};
use crate::cache::Entry;
use crate::editor::icons::{self, Icon};
use crate::folder::Folder;
use crate::grid::Selection;
use crate::i18n::{self, t};
use crate::marks::{Mark, Stamp, stamp};
use crate::ui::toast::Toast;
use crate::viewer::info_bar::{self, elide_middle};
use crate::viewer::input::{self, Action};
use crate::viewer::linked::{self, Link};
use crate::viewer::view::{Frame, View};

mod ops;

/// The gap between the two sides, in points.
const GAP: f32 = 4.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Side {
    Left,
    Right,
}

impl Side {
    fn other(self) -> Self {
        match self {
            Side::Left => Side::Right,
            Side::Right => Side::Left,
        }
    }

    fn index(self) -> usize {
        self as usize
    }
}

/// Where the comparison was entered from, and where leaving goes back to.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Origin {
    Viewer,
    /// Entered from the grid, with what was selected there.
    Grid(Selection),
}

/// Which side leads and whether the sides are linked.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Lead {
    side: Side,
    /// None: the sides move separately.
    link: Option<Link>,
}

impl Lead {
    /// `side` got zoom or pan input (or is to stand still while the other one is paged).
    fn hand_to(&mut self, side: Side) {
        if self.side != side {
            self.side = side;
            self.link = self.link.map(Link::swapped);
        }
    }
}

pub(super) struct Compare {
    /// The picture that is not active.
    other: PathBuf,
    other_view: View,
    active: Side,
    lead: Lead,
    origin: Origin,
    /// The other picture's file as it was last decoded, to notice edits by other programs
    /// (`files.stamp` is the active one's).
    other_stamp: Option<Stamp>,
    /// The active picture may stay although the filter does not show it: it was the
    /// standing one and got switched to.
    outside: Option<PathBuf>,
    /// The frames of the last pass, left and right; None while a picture is loading.
    frames: [Option<Frame>; 2],
    /// The active picture the loader was told about.
    paired: PathBuf,
    /// Tab or a click came while the active picture was still loading.
    switch_pending: bool,
    /// The side a mouse drag started on.
    drag: Option<Side>,
    /// Unlinked paging: the view the next active picture takes over.
    carry: Option<(View, Frame)>,
    /// The direction of the last paging: a failed file is stepped over that way.
    direction: isize,
    /// Files that turned out not to decode.
    failed: HashSet<PathBuf>,
    /// The last active picture that was on screen.
    last_good: PathBuf,
    /// Failed files stepped over in a row.
    tries: usize,
    /// Asked to be decoded again since the last paging: once each, so nothing loops.
    asked: HashSet<PathBuf>,
}

/// What an action does while two pictures are compared.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum InCompare {
    /// It works on the active side or on the window.
    Stay,
    /// The comparison closes first, then the action runs as usual.
    Leave,
    Ignore,
}

/// There is no `_` arm on purpose: a new action has to be decided here.
pub(super) fn in_compare(action: Action) -> InCompare {
    use InCompare::{Ignore, Leave, Stay};
    match action {
        Action::Next
        | Action::Trash
        | Action::Rename
        | Action::CopyToFolder
        | Action::MoveToFolder
        | Action::Undo
        | Action::Filter(_)
        | Action::Prev
        | Action::First
        | Action::Last
        | Action::Escape
        | Action::ToggleFullscreen
        | Action::ToggleCompare
        | Action::CompareSwitch
        | Action::CompareLink
        | Action::Mark(_)
        | Action::Turn(_)
        | Action::Reveal
        | Action::CopyImage
        | Action::CopyPath
        | Action::SaveFrame
        | Action::ToggleInfo
        | Action::ToggleAlwaysOnTop
        | Action::SortBy(_)
        | Action::ToggleDescending
        | Action::Show(_) => Stay,
        Action::ToggleEdit
        | Action::ToggleGrid
        | Action::Slideshow
        | Action::SlideshowNow
        | Action::Batch
        | Action::Screenshot
        | Action::Search
        | Action::OpenFile
        | Action::OpenFolder
        | Action::PasteClipboard
        | Action::Print
        | Action::ExtractIcons
        | Action::Save
        | Action::SaveAs
        // These rewrite files (or many of them) and have their own dialogs and progress:
        // they run in the single viewer, on the picture that was active.
        | Action::AutoRotate
        | Action::ExifDate
        | Action::Iptc
        | Action::TrashRejected => Leave,
        Action::ToggleKeepZoom
        | Action::TogglePause
        | Action::StepFrame(_)
        | Action::Speed(_)
        | Action::Seek(_)
        | Action::Volume(_)
        | Action::ToggleMute
        | Action::SlideshowPause
        | Action::Redo
        | Action::Confirm
        | Action::Instant(_)
        | Action::EffectTool(_)
        | Action::ToggleGuideGrid => Ignore,
    }
}

/// Videos, audio files and programs are not compared.
fn comparable(path: &Path) -> bool {
    !crate::media::is_playable(path) && !crate::decode::exe_icons::is_exe_path(path)
}

/// The nearest usable position from `from` towards `direction` (+1 / -1), going around
/// the ends if `wrap`.
fn step_to(
    len: usize,
    from: usize,
    direction: isize,
    wrap: bool,
    usable: impl Fn(usize) -> bool,
) -> Option<usize> {
    let mut at = from as isize;
    for _ in 1..len {
        at += direction;
        if !(0..len as isize).contains(&at) {
            if !wrap {
                return None;
            }
            at = at.rem_euclid(len as isize);
        }
        if usable(at as usize) {
            return Some(at as usize);
        }
    }
    None
}

/// How many pictures of the view come before `path`, which need not be in the view.
fn view_position(folder: &Folder, path: &Path) -> usize {
    if let Some(index) = folder.index_of(path) {
        return index;
    }
    let before: HashSet<&PathBuf> = folder.all().iter().take_while(|p| *p != path).collect();
    folder.paths().iter().filter(|p| before.contains(p)).count()
}

/// The nearest usable position from the gap before position `gap`: onwards (`forward`) or
/// backwards, going around the ends if `wrap`.
fn step_from_gap(
    len: usize,
    gap: usize,
    forward: bool,
    wrap: bool,
    usable: impl Fn(usize) -> bool,
) -> Option<usize> {
    let gap = gap.min(len);
    let around = if wrap { len } else { 0 };
    if forward {
        (gap..len).chain(0..gap.min(around)).find(|&i| usable(i))
    } else {
        (0..gap)
            .rev()
            .chain((gap..len.min(around)).rev())
            .find(|&i| usable(i))
    }
}

/// The first usable position from the start (`forward`) or from the end.
fn first_from_end(len: usize, forward: bool, usable: impl Fn(usize) -> bool) -> Option<usize> {
    if forward {
        (0..len).find(|&i| usable(i))
    } else {
        (0..len).rev().find(|&i| usable(i))
    }
}

/// The left and the right half of `area`.
fn split(area: Rect) -> [Rect; 2] {
    let middle = area.center().x;
    [
        Rect::from_min_max(area.min, Pos2::new(middle - GAP / 2.0, area.bottom())),
        Rect::from_min_max(Pos2::new(middle + GAP / 2.0, area.top()), area.max),
    ]
}

fn side_at(area: Rect, at: Pos2) -> Side {
    if at.x < area.center().x {
        Side::Left
    } else {
        Side::Right
    }
}

/// What the bar under one side shows.
struct SideBar {
    name: String,
    mark: Option<Mark>,
    size: Option<[usize; 2]>,
    file_size: Option<u64>,
    zoom: Option<f32>,
    reduced: bool,
}

impl SideBar {
    fn paint(&self, painter: &egui::Painter, side: Rect, alpha: f32) {
        if alpha <= 0.0 {
            return;
        }
        let bar = Rect::from_min_max(
            Pos2::new(side.left(), side.bottom() - info_bar::HEIGHT),
            side.max,
        );
        let painter = painter.with_clip_rect(bar);
        let fade = |c: Color32| c.gamma_multiply(alpha);
        painter.rect_filled(bar, 0.0, fade(Color32::from_black_alpha(150)));
        let font = FontId::proportional(13.0);
        let color = fade(Color32::from_gray(0xe8));
        let width = |s: &str| {
            painter
                .layout_no_wrap(s.to_owned(), font.clone(), Color32::PLACEHOLDER)
                .size()
                .x
        };

        let dims = self.size.map(|[w, h]| format!("{w} × {h}"));
        let bytes = self.file_size.map(i18n::file_size);
        let zoom = self
            .zoom
            .map(|p| i18n::t_args("viewer.zoom", &[("percent", &format!("{p:.0}"))]));
        let reduced = self.reduced.then(|| t("compare.reduced"));
        let icon = if self.mark.is_some() { 21.0 } else { 0.0 };
        let room = bar.width() - 20.0 - icon;
        let wanted_name = width(&self.name).min(90.0);
        let mut details = String::new();
        for drop in 0..3 {
            let parts = [
                (drop < 2).then_some(dims.as_ref()).flatten(),
                (drop < 1).then_some(bytes.as_ref()).flatten(),
                zoom.as_ref(),
                reduced.as_ref(),
            ];
            details = parts
                .into_iter()
                .flatten()
                .cloned()
                .collect::<Vec<_>>()
                .join("  ·  ");
            if width(&details) + wanted_name + 12.0 <= room {
                break;
            }
        }
        let name = elide_middle(&self.name, (room - width(&details) - 12.0).max(0.0), width);

        let mut x = bar.left() + 10.0;
        if let Some(mark) = self.mark {
            let icon = match mark {
                Mark::Favourite => Icon::Star,
                Mark::Rejected => Icon::Trash,
            };
            let place =
                Rect::from_center_size(Pos2::new(x + 7.0, bar.center().y), Vec2::splat(15.0));
            icons::paint(&painter, place, icon, color);
            x += 21.0;
        }
        painter.text(
            Pos2::new(x, bar.center().y),
            Align2::LEFT_CENTER,
            name,
            font.clone(),
            color,
        );
        painter.text(
            Pos2::new(bar.right() - 10.0, bar.center().y),
            Align2::RIGHT_CENTER,
            details,
            font.clone(),
            fade(Color32::from_gray(0xc0)),
        );
    }
}

impl RustViewApp {
    /// The other picture while two are compared.
    pub(super) fn companion(&self) -> Option<&PathBuf> {
        self.compare.as_ref().map(|c| &c.other)
    }

    /// The only place that tells the loader about the pair: `active` beside the other
    /// picture of the comparison, or nothing without one.
    fn pair_loader(&mut self, active: Option<PathBuf>) {
        let max_bytes = self.settings.cache_mb as usize * MB / 2;
        match (self.compare.as_mut(), active) {
            (Some(compare), Some(active)) => {
                compare.paired.clone_from(&active);
                self.loader
                    .set_pair(Some(([compare.other.clone(), active], max_bytes)));
            }
            _ => self.loader.set_pair(None),
        }
    }

    /// The cache budget changed: the limit of each side with it.
    pub(super) fn compare_budget_changed(&mut self) {
        if let Some(compare) = self.compare.as_mut() {
            compare.asked.clear();
            self.pair_loader(self.wanted.clone());
        }
    }

    /// Whether `path` can be one of the two pictures, as far as is known.
    fn can_compare(&self, path: &Path) -> bool {
        comparable(path) && !matches!(self.cache.peek(path), Some(Entry::Failed(_)))
    }

    /// Nothing else is going on that a comparison would get in the way of.
    fn may_compare(&self) -> bool {
        !(self.compare.is_some()
            || self.editing()
            || self.slideshow.is_some()
            || self.modal_busy()
            || self.settings_open
            || self.help_open
            || self.about_open)
    }

    /// The picture to put beside `current` (at `index` of the view): the next one, or the
    /// previous one at the end.
    fn partner(&self, current: &Path, index: usize) -> Option<usize> {
        let folder = self.folder.as_ref()?;
        let usable = |i: usize| {
            folder
                .get(i)
                .is_some_and(|p| p != current && self.can_compare(p))
        };
        step_to(folder.len(), index, 1, false, usable)
            .or_else(|| step_to(folder.len(), index, -1, false, usable))
    }

    /// D and the menu item: the shown picture on the left, the next one (or the previous
    /// one at the end) on the right.
    pub(super) fn enter_compare(&mut self) {
        if !self.may_compare() || self.grid.is_some() {
            return;
        }
        let found = self.wanted.clone().and_then(|current| {
            if !self.can_compare(&current) {
                return None;
            }
            let target = self.partner(&current, self.index?)?;
            Some((current, target))
        });
        let Some((current, target)) = found else {
            self.toast(Toast::info(t("compare.nothing")));
            return;
        };
        let marks = &self.marks;
        let Some((_, next)) = self
            .folder
            .as_mut()
            .and_then(|f| f.page_to(target, &|p| marks.known(p)))
        else {
            return;
        };
        let view = if self.drawn.as_ref() == Some(&current) {
            self.view
        } else {
            View::default()
        };
        self.start_compare(current, next, view, Origin::Viewer);
    }

    /// D in the grid: the two selected pictures, or the focused one and its neighbour.
    pub(super) fn enter_compare_from_grid(&mut self) {
        if !self.may_compare() {
            return;
        }
        let (Some(grid), Some(folder)) = (self.grid.as_ref(), self.folder.as_ref()) else {
            return;
        };
        let selected = grid.selection(Some(folder));
        if selected.len() > 2 {
            self.toast(Toast::info(t("compare.select_two")));
            return;
        }
        let pair = if !selected.iter().all(|p| self.can_compare(p)) {
            None
        } else if let [left, right] = selected.as_slice() {
            Some((left.clone(), right.clone()))
        } else {
            grid.focused_path(Some(folder))
                .filter(|p| self.can_compare(p))
                .and_then(|focused| {
                    let other = self.partner(&focused, folder.index_of(&focused)?)?;
                    Some((focused, folder.get(other)?.clone()))
                })
        };
        let selection = grid.sel.clone();
        let Some((left, right)) = pair else {
            self.toast(Toast::info(t("compare.nothing")));
            return;
        };
        if let Some(pool) = &self.thumbs {
            pool.set_wanted(Vec::new());
        }
        self.grid = None;
        self.grid_seek = None;
        self.grid_came_from = None;
        self.release_kept(Some(right.clone()));
        self.start_compare(left, right, View::default(), Origin::Grid(selection));
    }

    /// `left` stands, `right` is the active one.
    fn start_compare(&mut self, left: PathBuf, right: PathBuf, left_view: View, origin: Origin) {
        // The state it was decoded in, if known: a change since then is still to be noticed.
        let other_stamp = match &self.files.stamp {
            Some((path, stamp)) if *path == left => Some(*stamp),
            _ => stamp(&left),
        };
        self.compare = Some(Box::new(Compare {
            other: left.clone(),
            other_view: left_view,
            active: Side::Right,
            lead: Lead {
                side: Side::Left,
                link: Some(Link::default()),
            },
            origin,
            other_stamp,
            outside: None,
            frames: [None; 2],
            paired: right.clone(),
            switch_pending: false,
            drag: None,
            carry: None,
            direction: 1,
            failed: HashSet::new(),
            last_good: left.clone(),
            tries: 0,
            asked: HashSet::new(),
        }));
        self.pair_loader(Some(right.clone()));
        self.keep_zoom.cancel_pending();
        if !self.cache.contains(&left) {
            self.loader.request(left);
        }
        self.view.reset();
        self.direction = 1;
        self.index = self.folder.as_ref().and_then(|f| f.index_of(&right));
        self.hidden = None;
        self.show(right.clone());
        self.drawn = self.cache.contains(&right).then_some(right);
    }

    /// Closes the comparison where it is: the active picture stays in the single viewer,
    /// with its view. For the actions that open something else and for when it cannot go
    /// on.
    pub(super) fn leave_compare(&mut self) {
        if self.compare.take().is_none() {
            return;
        }
        self.pair_loader(None);
        // The kept zoom (Z) has nothing to place here.
        self.keep_zoom.cancel_pending();
        // The area grows: handled with the first frame of the single viewer.
        self.left_compare = true;
        self.prefetch_neighbours();
    }

    /// D and Esc: back to where the comparison was entered from, with the active picture.
    pub(super) fn compare_back(&mut self) {
        let Some(origin) = self.compare.as_ref().map(|c| c.origin.clone()) else {
            return;
        };
        self.leave_compare();
        if let Origin::Grid(selection) = origin {
            // The viewer is not shown: nothing to settle there.
            self.left_compare = false;
            self.view.reset();
            self.toggle_grid();
            if let (Some(grid), Some(folder)) = (self.grid.as_mut(), self.folder.as_ref()) {
                grid.sel = selection;
                grid.sel.retain_listed(folder.paths());
            }
        }
    }

    /// The comparison was entered from the grid.
    pub(super) fn compare_from_grid(&self) -> bool {
        self.compare
            .as_ref()
            .is_some_and(|c| matches!(c.origin, Origin::Grid(_)))
    }

    /// A switch was asked for and waits for the active picture: what the user means by
    /// "this picture" is not clear until then.
    pub(super) fn switch_waits(&self) -> bool {
        self.compare.as_ref().is_some_and(|c| c.switch_pending)
    }

    /// Tab or a click on the other side: it becomes the active one, nothing moves.
    pub(super) fn switch_side(&mut self) {
        // A dialog is about the active picture: it stays that one.
        if self.files.dialog_open() || self.edit.dialog_open() {
            return;
        }
        let loading = self.wanted != self.drawn;
        let Some(compare) = self.compare.as_mut() else {
            return;
        };
        if loading {
            compare.switch_pending = !compare.switch_pending;
            return;
        }
        self.swap_sides();
    }

    fn swap_sides(&mut self) {
        let (Some(compare), Some(wanted)) = (self.compare.as_mut(), self.wanted.as_mut()) else {
            return;
        };
        let active_stamp = match self.files.stamp.take() {
            Some((path, stamp)) if path == *wanted => Some(stamp),
            _ => stamp(wanted),
        };
        let other_stamp = std::mem::replace(&mut compare.other_stamp, active_stamp);
        std::mem::swap(wanted, &mut compare.other);
        std::mem::swap(&mut self.view, &mut compare.other_view);
        compare.active = compare.active.other();
        compare.switch_pending = false;
        compare.carry = None;
        compare.tries = 0;
        let wanted = wanted.clone();
        self.drawn = self.cache.contains(&wanted).then(|| wanted.clone());
        self.index = self.folder.as_ref().and_then(|f| f.index_of(&wanted));
        self.hidden = None;
        compare.outside = self.index.is_none().then(|| wanted.clone());
        self.files.stamp = other_stamp.map(|s| (wanted.clone(), s));
        self.pair_loader(Some(wanted));
    }

    /// The chain button: links or unlinks the two sides.
    pub(super) fn toggle_link(&mut self) {
        let Some(compare) = self.compare.as_mut() else {
            return;
        };
        if compare.lead.link.take().is_some() {
            return;
        }
        let side = compare.lead.side;
        let (lead, follower) = if side == compare.active {
            (self.view, compare.other_view)
        } else {
            (compare.other_view, self.view)
        };
        let frames = (
            compare.frames[side.index()],
            compare.frames[side.other().index()],
        );
        compare.lead.link = Some(match frames {
            (Some(lf), Some(ff)) => Link::capture(&lead, &lf, &follower, &ff),
            _ => Link::default(),
        });
    }

    /// Pages the active side by `delta`, or to the first / last picture with `absolute`.
    pub(super) fn compare_go(&mut self, delta: isize, absolute: Option<usize>) {
        let target = {
            let (Some(compare), Some(folder)) = (self.compare.as_ref(), self.folder.as_ref())
            else {
                return;
            };
            let usable = |i: usize| {
                folder.get(i).is_some_and(|p| {
                    *p != compare.other && !compare.failed.contains(p) && self.can_compare(p)
                })
            };
            let len = folder.len();
            match (absolute, self.index) {
                (Some(end), _) => first_from_end(len, end == 0, usable),
                (None, Some(index)) => {
                    step_to(len, index, delta.signum(), self.settings.wrap, usable)
                }
                // The filter does not show the active picture: on from its place.
                (None, None) => self.wanted.as_deref().and_then(|w| {
                    let gap = view_position(folder, w);
                    step_from_gap(len, gap, delta > 0, self.settings.wrap, usable)
                }),
            }
        };
        let Some(target) = target.filter(|&t| Some(t) != self.index) else {
            return;
        };
        let marks = &self.marks;
        let Some((index, path)) = self
            .folder
            .as_mut()
            .and_then(|f| f.page_to(target, &|p| marks.known(p)))
        else {
            return;
        };
        let back = absolute.map_or(delta < 0, |end| end != 0);
        self.compare_show(Some(index), path, if back { -1 } else { 1 });
    }

    /// The active side gets another picture. The standing side leads from now on, so it
    /// does not move and the new picture takes the kept place.
    fn compare_show(&mut self, index: Option<usize>, path: PathBuf, direction: isize) {
        let Some(compare) = self.compare.as_mut() else {
            return;
        };
        compare.lead.hand_to(compare.active.other());
        if compare.lead.link.is_none() && compare.carry.is_none() && self.drawn == self.wanted {
            compare.carry = compare.frames[compare.active.index()].map(|f| (self.view, f));
        }
        compare.direction = direction;
        compare.switch_pending = false;
        compare.outside = None;
        compare.asked.clear();
        self.direction = direction;
        self.index = index;
        self.hidden = None;
        // Before the request, so that it does not drop the other side's.
        self.pair_loader(Some(path.clone()));
        self.show(path);
    }

    /// Once per pass, before the drawn picture is chosen: leaves if the two pictures are
    /// not there any more, steps over failed files, and asks for what is missing.
    pub(super) fn check_compare(&mut self, ctx: &egui::Context) {
        let Some(compare) = self.compare.as_ref() else {
            return;
        };
        if self.keyboard_free(ctx) && ctx.input(|i| i.key_pressed(egui::Key::Tab)) {
            ctx.memory_mut(|m| m.move_focus(egui::FocusDirection::None));
        }
        let other = compare.other.clone();
        let Some(wanted) = self.wanted.clone() else {
            self.leave_compare();
            return;
        };
        if wanted == other || !comparable(&wanted) {
            self.leave_compare();
            return;
        }
        if matches!(self.cache.peek(&other), Some(Entry::Failed(_))) {
            self.leave_compare();
            self.toast(Toast::error(t("compare.failed")));
            return;
        }
        // The folder can change the active picture by itself (a file deleted outside).
        if compare.paired != wanted {
            self.pair_loader(Some(wanted.clone()));
        }
        match self.cache.peek(&wanted) {
            Some(Entry::Failed(_)) => {
                self.step_over_failed(wanted);
                return;
            }
            Some(Entry::Image(_)) => {
                if let Some(compare) = self.compare.as_mut() {
                    compare.tries = 0;
                    compare.last_good.clone_from(&wanted);
                }
            }
            None => {}
        }
        let Some(compare) = self.compare.as_mut() else {
            return;
        };
        if !self.cache.contains(&other) && compare.asked.insert(other.clone()) {
            self.loader.request(other.clone());
        }
        let max_bytes = self.settings.cache_mb as usize * MB / 2;
        for path in [wanted, other] {
            if let Some(Entry::Image(image)) = self.cache.peek(&path)
                && !image.may_animate
                && image.memory_bytes() > max_bytes
                && compare.asked.insert(path.clone())
            {
                self.loader.request(path);
            }
        }
    }

    /// The active file does not decode: the next one the same way, or back to the last
    /// good one. Right after entering there is none to go back to: then the other way, and
    /// without any the comparison ends. At most as many tries as there are files.
    fn step_over_failed(&mut self, failed: PathBuf) {
        let Some(compare) = self.compare.as_mut() else {
            return;
        };
        compare.failed.insert(failed.clone());
        compare.tries += 1;
        let direction = compare.direction;
        let back_to = compare.last_good.clone();
        let tries = compare.tries;
        let len = self.folder.as_ref().map_or(0, |f| f.len());
        let before = self.wanted.clone();
        if tries <= len {
            self.compare_go(direction, None);
        }
        if self.wanted != before {
            return;
        }
        let listed = self
            .folder
            .as_ref()
            .is_some_and(|f| f.all().contains(&back_to));
        if back_to != failed && self.companion() != Some(&back_to) && listed {
            let index = self.folder.as_ref().and_then(|f| f.index_of(&back_to));
            self.compare_show(index, back_to, direction);
            return;
        }
        if tries <= len {
            self.compare_go(-direction, None);
        }
        if self.wanted == before {
            self.leave_compare();
            self.toast(Toast::info(t("compare.nothing")));
        }
    }

    /// The frames of the two sides for `area`, matched to each other.
    fn side_frames(&self, sides: [Rect; 2], ppp: f32) -> [Option<Frame>; 2] {
        let Some(compare) = self.compare.as_ref() else {
            return [None; 2];
        };
        let frame = |side: Side| {
            let path = if side == compare.active {
                self.drawn.as_ref().filter(|d| **d != compare.other)
            } else {
                Some(&compare.other)
            };
            match self.cache.peek(path?)? {
                Entry::Image(image) => Some(Frame {
                    area: sides[side.index()],
                    image: image.display_size_vec(),
                    pixels_per_point: ppp,
                    enlarge: false,
                    fit_limit: 1.0,
                }),
                Entry::Failed(_) => None,
            }
        };
        let (left, right) = (frame(Side::Left), frame(Side::Right));
        match (left, right) {
            (Some(l), Some(r)) => [Some(linked::matched(l, &r)), Some(linked::matched(r, &l))],
            _ => [left, right],
        }
    }

    /// Brings the views up to date with the frames: a paged picture takes the carried
    /// view, and while linked the follower is derived from the leader.
    fn sync_views(&mut self) {
        let arrived = self.drawn == self.wanted;
        let Some(compare) = self.compare.as_mut() else {
            return;
        };
        let frames = compare.frames;
        if arrived
            && let Some(frame) = frames[compare.active.index()]
            && let Some((view, old)) = compare.carry.take()
        {
            self.view = linked::carry(&view, &old, &frame);
        }
        let side = compare.lead.side;
        let lead_is_active = side == compare.active;
        let (lead, follower) = if lead_is_active {
            (&mut self.view, &mut compare.other_view)
        } else {
            (&mut compare.other_view, &mut self.view)
        };
        if let Some(frame) = frames[side.index()] {
            lead.keep_inside(&frame);
        }
        match (
            compare.lead.link.as_mut(),
            frames[side.index()],
            frames[side.other().index()],
        ) {
            (Some(link), Some(lf), Some(ff)) => *follower = link.follow(lead, &lf, &ff),
            (None, _, Some(ff)) => follower.keep_inside(&ff),
            _ => {}
        }
    }

    /// One pass of the comparison in `area`: input, then drawing. Returns the active
    /// picture once both are on screen.
    pub(super) fn compare_frame(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        area: Rect,
    ) -> Option<PathBuf> {
        let sides = split(area);
        self.lay_out(sides, ctx);
        // A dialog opened meanwhile is about the active picture: the wish is dropped.
        if (self.files.dialog_open() || self.edit.dialog_open())
            && let Some(compare) = self.compare.as_mut()
        {
            compare.switch_pending = false;
        }
        // After the views are placed: a picture that just arrived keeps its place.
        if self.wanted == self.drawn && self.compare.as_ref().is_some_and(|c| c.switch_pending) {
            self.swap_sides();
            self.lay_out(sides, ctx);
        }
        let response = ui.interact(
            area,
            ui.scope_id().with("viewer"),
            egui::Sense::click_and_drag(),
        );
        self.compare_input(ctx, &response, area);
        // The comparison may have been left meanwhile.
        self.compare.as_ref()?;
        let menu = self.menu_state(false, false);
        // No menu while a switch waits: it would be about the side not clicked.
        if !self.switch_waits() {
            self.context_menu(ctx, &response, &menu);
        }
        #[cfg(feature = "dev-tools")]
        self.dev_pump(ctx);
        // The comparison may have been left meanwhile.
        self.compare.as_ref()?;
        // An action may have changed a side.
        self.lay_out(sides, ctx);
        self.request_full_for_sides();
        self.paint_compare(ui, ctx, area)
    }

    /// New frames for the two sides, and the views that follow from them.
    fn lay_out(&mut self, sides: [Rect; 2], ctx: &egui::Context) {
        let frames = self.side_frames(sides, ctx.pixels_per_point());
        if let Some(compare) = self.compare.as_mut() {
            compare.frames = frames;
        }
        self.sync_views();
    }

    fn compare_input(&mut self, ctx: &egui::Context, response: &egui::Response, area: Rect) {
        let keyboard = self.keyboard_free(ctx);
        let Some(compare) = self.compare.as_mut() else {
            return;
        };
        let (hover, origin) = ctx.input(|i| (i.pointer.hover_pos(), i.pointer.press_origin()));
        if response.drag_started() {
            compare.drag = origin.map(|at| side_at(area, at));
        } else if !response.dragged() && !response.drag_stopped() {
            compare.drag = None;
        }
        let pointed = compare
            .drag
            .or_else(|| {
                hover
                    .filter(|p| area.contains(*p))
                    .map(|p| side_at(area, p))
            })
            .unwrap_or(compare.active);
        let active = compare.active;
        let frame = compare.frames[active.index()];
        let other_frame = compare.frames[pointed.index()];
        let before = (self.view, compare.other_view);
        let actions = input::handle_sides(
            ctx,
            response,
            &mut self.view,
            frame,
            (pointed != active).then_some((&mut compare.other_view, other_frame)),
            &mut self.input,
            self.settings.wheel_pages,
            keyboard,
            false,
            false,
        );
        if compare.other_view != before.1 {
            compare.lead.hand_to(active.other());
        } else if self.view != before.0 {
            compare.lead.hand_to(active);
        }
        let primary = response.clicked() && !self.input.space_held();
        let clicked = (primary || response.secondary_clicked())
            && response
                .interact_pointer_pos()
                .is_some_and(|at| side_at(area, at) != active);
        if clicked {
            // A second click while waiting keeps the wish.
            compare.switch_pending = false;
            self.switch_side();
        }
        self.sync_views();
        for action in actions {
            self.run(action, ctx);
        }
    }

    fn request_full_for_sides(&mut self) {
        let Some(compare) = self.compare.as_ref() else {
            return;
        };
        let active = compare.active.index();
        let other = compare.active.other().index();
        let sides = [
            (self.drawn.clone(), self.view, compare.frames[active]),
            (
                Some(compare.other.clone()),
                compare.other_view,
                compare.frames[other],
            ),
        ];
        for (path, view, frame) in sides {
            if let (Some(path), Some(frame)) = (path, frame) {
                self.request_full_for(path, view, frame, true);
            }
        }
    }

    fn paint_compare(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        area: Rect,
    ) -> Option<PathBuf> {
        let compare = self.compare.as_ref()?;
        let sides = split(area);
        let frames = compare.frames;
        let active = compare.active;
        let linked = compare.lead.link.is_some();
        let alpha = self.info_bar.visibility(ctx, self.dev.screenshot.is_some());
        let max_bytes = self.side_limit();
        for side in [Side::Left, Side::Right] {
            let rect = sides[side.index()];
            let painter = ui.painter().with_clip_rect(rect);
            let (path, view) = if side == active {
                (self.wanted.as_ref(), &self.view)
            } else {
                (Some(&compare.other), &compare.other_view)
            };
            let Some(path) = path else {
                continue;
            };
            // The active side keeps the picture before while the next one loads.
            let shown = if side == active {
                self.drawn.as_ref().filter(|d| **d != compare.other)
            } else {
                Some(path)
            };
            let image = shown.and_then(|p| match self.cache.peek(p)? {
                Entry::Image(image) => Some(image),
                Entry::Failed(_) => None,
            });
            let mut bar = SideBar {
                name: path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                mark: self.marks.mark_of(path),
                size: None,
                file_size: None,
                zoom: None,
                reduced: false,
            };
            if let (Some(image), Some(frame)) = (image, frames[side.index()]) {
                let place = view.image_rect(&frame);
                if image.has_alpha {
                    self.checkerboard.paint(&painter, place.intersect(rect));
                }
                image.paint(&painter, place);
                if shown == Some(path) {
                    bar.size = Some(image.display_size);
                    bar.file_size = Some(image.file_size);
                    bar.zoom = Some(view.percent(&frame));
                    bar.reduced = max_bytes.is_some_and(|max| image.reduced_by(max));
                }
            }
            bar.paint(&painter, rect, alpha);
            if side == active {
                painter.rect_stroke(
                    rect,
                    0.0,
                    Stroke::new(2.0, self.theme.palette.accent),
                    egui::StrokeKind::Inside,
                );
            }
        }
        self.link_button(ui, area, linked, alpha);
        let compare = self.compare.as_ref()?;
        let both = frames.iter().all(Option::is_some) && self.cache.contains(&compare.other);
        self.drawn.clone().filter(|_| both)
    }

    /// The chain button, just above the bars in the middle.
    fn link_button(&mut self, ui: &mut egui::Ui, area: Rect, linked: bool, alpha: f32) {
        if alpha <= 0.0 {
            return;
        }
        let centre = Pos2::new(area.center().x, area.bottom() - info_bar::HEIGHT - 22.0);
        let rect = Rect::from_center_size(centre, Vec2::splat(30.0));
        let (tip, icon) = if linked {
            ("compare.linked_tip", Icon::Link)
        } else {
            ("compare.unlinked_tip", Icon::Unlink)
        };
        let response = ui
            .interact(rect, egui::Id::unique("compare_link"), egui::Sense::click())
            .on_hover_text(t(tip))
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let fade = |c: Color32| c.gamma_multiply(alpha);
        ui.painter()
            .circle_filled(centre, 15.0, fade(Color32::from_black_alpha(170)));
        let color = if response.hovered() {
            self.theme.palette.accent
        } else {
            Color32::from_gray(0xe8)
        };
        icons::paint(
            ui.painter(),
            Rect::from_center_size(centre, Vec2::splat(18.0)),
            icon,
            fade(color),
        );
        if response.clicked() {
            self.run(Action::CompareLink, &ui.ctx().clone());
        }
    }
}

#[cfg(test)]
mod tests;
