//! The marks in the app: when they are read and written, what follows a write, and the
//! gate every file operation goes through so that it never runs before a mark is written.

use std::collections::HashSet;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use eframe::egui;

use super::RustViewApp;
use crate::files::Undo;
use crate::i18n::{t, t_args, t_count};
use crate::marks::reader::Reader;
use crate::marks::writer::{RealDisk, Report, Summary, Writer};
use crate::marks::{Gate, Mark, Store, advances, markable, stamp, toggled};
use crate::ui::toast::Toast;

type Op = Box<dyn FnOnce(&mut RustViewApp)>;

pub(super) struct Marks {
    store: Store,
    reader: Reader,
    writer: Writer,
    gate: Gate<Op>,
    /// Requests given to the writer and not reported done.
    writing: usize,
    /// Marks are being taken back.
    undoing: bool,
    /// The folder list the reader's queue was made from, and whose folder it is.
    listed: Option<u64>,
    scope: Option<Option<PathBuf>>,
    /// The shown file and the grid's tiles the queue was last reordered for.
    focus: (Option<PathBuf>, Range<usize>),
    /// For the log: when the reading of this folder began.
    reading: Option<Instant>,
}

impl Default for Marks {
    fn default() -> Self {
        let store = Store::default();
        let reader = Reader::new(
            Box::new(|path, hint| match hint {
                Some(sidecar) => crate::files::marks::read_mark_with(path, sidecar),
                None => crate::files::marks::read_mark(path),
            }),
            store.clock(),
        );
        Self {
            store,
            reader,
            writer: Writer::new(Box::new(RealDisk {
                thumbs: crate::grid::store::default_root(),
            })),
            gate: Gate::default(),
            writing: 0,
            undoing: false,
            listed: None,
            scope: None,
            focus: (None, 0..0),
            reading: None,
        }
    }
}

impl Marks {
    /// A file that was asked for and is not answered.
    #[cfg(test)]
    pub fn ask_for_test(&mut self, path: &Path) {
        let _ = self.store.want_read(path);
    }

    /// An operation waits for the marks: nothing else may start.
    pub fn holding(&self) -> bool {
        self.gate.holding()
    }

    /// Something is still to be written, or waits for that.
    pub fn busy(&self) -> bool {
        self.writing > 0 || self.gate.holding()
    }

    /// Whether the mark of every file of `folder` is known.
    pub fn all_known(&self, folder: &crate::folder::Folder) -> bool {
        self.listed == Some(folder.revision()) && !self.store.is_dirty() && self.store.all_read()
    }

    /// The mark to show for `path`.
    pub fn mark_of(&self, path: &Path) -> Option<Mark> {
        self.store.mark(path)
    }

    /// The mark of `path` as the filter sees it; `None`: not read yet.
    pub fn known(&self, path: &Path) -> Option<Option<Mark>> {
        if markable(path) {
            self.store.known(path)
        } else {
            Some(None)
        }
    }

    /// Quitting: a long job that has not started is given up, the marks are written.
    pub fn quitting(&mut self) {
        self.gate.drop_droppable();
    }

    /// The app ends: writes what waits (also when the window was closed without asking).
    pub fn finish(&mut self) {
        if self.writing > 0 {
            log::info!("marks: writing what waits before quitting");
        }
        self.writer.finish();
    }

    /// Files went away or were written by something else than the mark writer.
    pub fn forget<'a>(&mut self, paths: impl IntoIterator<Item = &'a PathBuf>) {
        for path in paths {
            self.store.forget(path);
            self.writer.forget(path);
        }
    }

    /// A write of `path` is queued or running.
    pub fn writing(&self, path: &Path) -> bool {
        self.writer.writing(path)
    }

    pub fn renamed(&mut self, pairs: &[(PathBuf, PathBuf)]) {
        self.store.renamed(pairs);
        for (old, new) in pairs {
            self.writer.forget(old);
            self.writer.forget(new);
        }
    }

    /// The watcher saw the `.xmp` of `picture` change.
    pub fn sidecar_changed(&mut self, picture: &Path) {
        self.store.changed(picture);
    }

    /// The watcher saw `path` change. True if it was our own write.
    pub fn file_changed(&mut self, path: &Path) -> bool {
        let own = self.writer.is_own(path, stamp(path));
        if !own {
            self.store.changed(path);
        }
        own
    }
}

impl RustViewApp {
    /// Runs `op` now, or, while marks are being written, as soon as they are. Every
    /// operation that changes files starts through here, with the paths it was asked for.
    /// `droppable`: quitting may give it up.
    pub(super) fn after_marks(&mut self, droppable: bool, op: impl FnOnce(&mut Self) + 'static) {
        let idle = self.marks.writing == 0;
        if let Some(op) = self.marks.gate.submit(idle, droppable, Box::new(op) as Op) {
            op(self);
        }
    }

    /// The files a mark key or menu item acts on: the grid's selection (or focused tile),
    /// else the shown file.
    fn mark_targets(&self) -> Vec<PathBuf> {
        let mut targets = match &self.grid {
            Some(g) => g.targets(self.folder.as_ref()),
            None => self.wanted.iter().cloned().collect(),
        };
        targets.retain(|p| markable(p));
        targets
    }

    /// K / X and their menu items: the mark goes on, or off if all of them have it.
    pub(super) fn mark_action(&mut self, pressed: Mark, ctx: &egui::Context) {
        if self.slideshow.is_some() {
            return;
        }
        let targets = self.mark_targets();
        if targets.is_empty() {
            return;
        }
        let mark = toggled(pressed, targets.iter().map(|p| self.marks.mark_of(p)));
        if !self.set_marks(targets, mark) {
            return;
        }
        self.info_bar.mark_activity(ctx.input(|i| i.time));
        ctx.request_repaint();
        if advances(self.settings.mark_advance, self.grid.is_some(), mark) {
            self.go(1, None);
        }
    }

    /// Marks or unmarks files: shown at once, written afterwards. False if refused.
    pub(super) fn set_marks(&mut self, paths: Vec<PathBuf>, mark: Option<Mark>) -> bool {
        if self.editing() || self.files.dialog_open() || self.edit.dialog_open() {
            return false;
        }
        if self.grid_op.is_some()
            || self.edit.save_running()
            || self.marks.holding()
            || self.marks.undoing
        {
            self.toast(Toast::info(t("marks.busy")));
            return false;
        }
        let files: Vec<_> = paths
            .into_iter()
            .filter(|p| markable(p))
            .map(|p| {
                let request = self.marks.store.request(&p, mark);
                (p, request)
            })
            .collect();
        if files.is_empty() {
            return false;
        }
        log::info!("marks: {} file(s) to {mark:?}", files.len());
        self.marks.writing += 1;
        let marked: Vec<PathBuf> = files.iter().map(|(p, _)| p.clone()).collect();
        self.marks
            .writer
            .set(files, mark, self.settings.mark_in_jpeg);
        self.refilter(&marked);
        true
    }

    /// Takes a set of marks back on the writer thread.
    pub(super) fn undo_marks(&mut self, restores: Vec<crate::files::marks::MarkRestore>) {
        self.marks.writing += 1;
        self.marks.undoing = true;
        self.marks.writer.undo(restores);
    }

    /// Once per frame: takes what the threads finished, runs the operation that waited,
    /// and keeps the reader's queue up to date.
    pub(super) fn poll_marks(&mut self, ctx: &egui::Context) {
        let mut changed = false;
        let mut written = Vec::new();
        for answer in self.marks.reader.poll() {
            changed = true;
            ctx.request_repaint();
            self.marks
                .store
                .read(&answer.path, answer.mark, answer.started);
        }
        for report in self.marks.writer.poll() {
            ctx.request_repaint();
            match report {
                Report::File {
                    path,
                    request,
                    disk,
                } => {
                    self.marks.store.written(&path, request, disk);
                    self.after_own_write(&path);
                    changed = true;
                    written.push(path);
                }
                Report::Unit(summary) => self.marks_written(summary),
            }
        }
        if changed {
            self.refilter(&written);
        }
        if let Some(op) = self.marks.gate.release(self.marks.writing == 0) {
            op(self);
        }
        if self.marks.gate.long_wait(Instant::now()) {
            self.toast(Toast::info(t("marks.wait")));
        }
        if self.marks.holding() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        if self.close_after_jobs && !self.marks.busy() {
            ctx.request_repaint();
        }
        self.read_marks();
    }

    fn marks_written(&mut self, sum: Summary) {
        self.marks.writing = self.marks.writing.saturating_sub(1);
        let error = sum.first_error.clone().unwrap_or_default();
        if sum.undo {
            self.marks.undoing = false;
            log::info!(
                "marks: undo, {} restored, {} failed",
                sum.changed,
                sum.failed
            );
            let toast = if sum.failed == 0 {
                Toast::info(t("files.undone"))
            } else if sum.changed > 0 {
                Toast::error(t_count("files.undo_partial", sum.failed, &[]))
            } else {
                // Nothing was taken back: it can be tried again.
                self.push_undo(Undo::Marks(sum.not_restored));
                Toast::error(t_args("files.failed", &[("error", &error)]))
            };
            self.toast(toast);
            return;
        }
        log::info!(
            "marks: written, {} changed, {} failed",
            sum.changed,
            sum.failed
        );
        if !sum.restores.is_empty() {
            self.push_undo(Undo::Marks(sum.restores));
        }
        if sum.failed > 0 {
            self.toast(Toast::error(t_count(
                "marks.failed",
                sum.failed,
                &[("error", &error)],
            )));
        } else if sum.requested > 1 && sum.changed > 0 {
            let key = match sum.mark {
                Some(Mark::Favourite) => "marks.set_favourite",
                Some(Mark::Rejected) => "marks.set_rejected",
                None => "marks.cleared",
            };
            self.toast(Toast::info(t_count(key, sum.changed, &[])).with_undo(true));
        }
    }

    /// Our write changed the stamp of `path`: what remembers the old one takes the new one.
    pub(super) fn adopt_own_write(&mut self, path: &Path) {
        if let Some((shown, old)) = &mut self.files.stamp
            && shown == path
            && let Some(new) = self.marks.writer.carried(path, *old)
        {
            *old = new;
        }
        if let Some(compare) = self.compare.as_mut() {
            compare.adopt_stamp(path, |old| self.marks.writer.carried(path, old));
        }
        if let Some((_, old)) = self.files.view_turns.get_mut(path)
            && let Some(before) = *old
            && let Some(new) = self.marks.writer.carried(path, before)
        {
            *old = Some(new);
        }
    }

    /// A write was reported. If something else changed the file before it, what the app
    /// holds of the old content goes, as for any outside change.
    fn after_own_write(&mut self, path: &Path) {
        self.adopt_own_write(path);
        self.meta_panel.forget(path);
        // A later write of the same file is still running: its report decides.
        if self.marks.writer.writing(path) {
            return;
        }
        let Some(now) = stamp(path) else {
            return;
        };
        if self
            .files
            .stamp
            .as_ref()
            .is_some_and(|(p, old)| p == path && *old != now)
        {
            self.files.rescan_at = Some(Instant::now());
        }
        if self
            .compare
            .as_ref()
            .is_some_and(|c| c.changed_under_us(path, now))
        {
            self.files.rescan_at = Some(Instant::now());
        }
        if self
            .files
            .view_turns
            .get(path)
            .is_some_and(|(_, old)| *old != Some(now))
        {
            self.files.forget_turn(path);
            self.cache.remove(path);
            if let Some(compare) = self.compare.as_mut() {
                compare.ask_again(path);
            }
        }
    }

    /// Whether the shown file's new stamp is (or may still turn out to be) from our write.
    pub(super) fn is_own_stamp(&mut self, path: &Path) -> bool {
        self.adopt_own_write(path);
        self.marks.writer.writing(path)
            || self
                .files
                .stamp
                .as_ref()
                .is_some_and(|(p, s)| p == path && stamp(path) == Some(*s))
    }

    /// Gives the reader what is not known yet: the shown file and its neighbours first,
    /// then the tiles on screen, then the rest.
    fn read_marks(&mut self) {
        let started = self.marks.listed.is_some();
        if !started && self.drawn.is_none() && self.grid.is_none() && self.frames < 60 {
            return;
        }
        let Some(folder) = &self.folder else {
            return;
        };
        let scope = (!folder.is_mixed())
            .then(|| folder.all().first().and_then(|p| p.parent()))
            .flatten()
            .map(Path::to_path_buf);
        if self.marks.scope.as_ref() != Some(&scope) {
            self.marks.scope = Some(scope);
            self.marks.store.clear();
            self.marks.reader.new_folder();
        }
        if self.marks.listed != Some(folder.revision()) || self.marks.store.is_dirty() {
            self.marks.listed = Some(folder.revision());
            self.marks.store.clear_dirty();
            self.marks.store.relisted();
            let files: Vec<_> = folder
                .all()
                .iter()
                .filter(|p| markable(p))
                .filter_map(|p| {
                    let look = self.marks.store.want_read(p)?;
                    let hint = (!look).then(|| folder.sidecar_hint(p)).flatten();
                    Some((p.clone(), hint))
                })
                .collect();
            if !files.is_empty() {
                self.marks.reading.get_or_insert_with(Instant::now);
                self.marks.reader.set_queue(files);
                self.marks.focus = (None, 0..0);
            }
        }
        let Some(since) = self.marks.reading else {
            return;
        };
        if self.marks.store.all_read() {
            self.marks.reading = None;
            let (favourites, rejected) = self.marks.store.count(folder.all().iter());
            log::info!(
                "marks: all read in {:.1} ms ({} files, {favourites} favourite, {rejected} rejected)",
                since.elapsed().as_secs_f64() * 1000.0,
                folder.all().len(),
            );
            // The "reading" message of an empty filtered view turns into its result.
            self.refilter(&[]);
            return;
        }
        let shown = match &self.grid {
            Some(g) => g.focused_path(self.folder.as_ref()),
            None => self.wanted.clone(),
        };
        let tiles = self.grid.as_ref().map_or(0..0, |g| g.shown());
        if self.marks.focus != (shown.clone(), tiles.clone()) {
            self.marks.focus = (shown.clone(), tiles.clone());
            let mut first: Vec<PathBuf> = shown.into_iter().collect();
            first.extend(self.neighbours());
            if let Some(folder) = &self.folder {
                first.extend(tiles.filter_map(|i| folder.get(i).cloned()));
            }
            let mut seen = HashSet::new();
            first.retain(|p| seen.insert(p.clone()));
            self.marks.reader.first(&first);
        }
    }

    /// `mark-favourite`, `mark-rejected`, `mark-clear`: the grid's selection or the shown
    /// file. `marks-log`: what is known about the folder's marks.
    #[cfg(feature = "dev-tools")]
    pub(super) fn dev_marks(&mut self, name: &str) -> bool {
        let mark = match name {
            "mark-favourite" => Some(Mark::Favourite),
            "mark-rejected" => Some(Mark::Rejected),
            "mark-clear" => None,
            "marks-log" => {
                if let Some(folder) = &self.folder {
                    let (f, r) = self.marks.store.count(folder.all().iter());
                    log::info!(
                        "marks-log: {} files, {f} favourite, {r} rejected, all read: {}",
                        folder.all().len(),
                        self.marks.all_known(folder)
                    );
                }
                return true;
            }
            _ => return false,
        };
        self.set_marks(self.mark_targets(), mark);
        true
    }
}
