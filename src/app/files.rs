//! File operations in the viewer: trash, rename, copy / move, clipboard, rotation, order
//! and folder watching. The work itself is in `crate::files`; here it meets the app state.

use crate::files::name_of;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant, SystemTime};

use eframe::egui;

use super::RustViewApp;
use crate::cache::Entry;
use crate::decode::Orientation;
use crate::files::watch::FolderWatch;
use crate::files::{self, RenameError, Undo};
use crate::folder::{Folder, Order};
use crate::i18n::{t, t_args, t_count};
use crate::ui::dialogs::{Answer, RenameDialog};
use crate::ui::toast::{Clicked, Toast};
use crate::viewer::input::Action;

/// Wait this long after the last change in the folder before listing it again
/// (a copy of many files sends many events).
const RESCAN_DELAY: Duration = Duration::from_millis(300);
const UNDO_LIMIT: usize = 50;

/// A background job finished.
enum JobDone {
    Copied,
    CopyFailed,
}

/// Modification time and size: if either changes, the file was edited elsewhere.
type Stamp = (Option<SystemTime>, u64);

fn stamp(path: &Path) -> Option<Stamp> {
    std::fs::metadata(path)
        .ok()
        .map(|m| (m.modified().ok(), m.len()))
}

pub struct FileState {
    toast: Option<Toast>,
    /// The undo stack, each entry with an id that never repeats.
    undo: Vec<(u64, Undo)>,
    next_undo_id: u64,
    rename: Option<RenameDialog>,
    pub(super) exif_date: Option<crate::ui::exif_date_dialog::ExifDateDialog>,
    pub(super) iptc: Option<crate::ui::iptc_dialog::IptcDialog>,
    pub(super) batch: Option<crate::ui::batch_dialog::BatchDialog>,
    pub(super) search: Option<crate::ui::search_dialog::SearchDialog>,
    pub(super) slideshow: Option<super::slideshow::Setup>,
    pub(super) screenshot: Option<crate::ui::screenshot_dialog::ScreenshotDialog>,
    pub(super) print: Option<crate::ui::print_dialog::PrintDialog>,
    /// R / L / H / V turns, per file, on screen only (never written to the file), with
    /// the file's state when turned: if another program changes the file, the turn goes.
    view_turns: HashMap<PathBuf, (Orientation, Option<Stamp>)>,
    pub(super) watch: Option<FolderWatch>,
    rescan_at: Option<Instant>,
    /// The wanted file as it was when shown.
    stamp: Option<(PathBuf, Stamp)>,
    jobs_tx: Sender<JobDone>,
    jobs_rx: Receiver<JobDone>,
}

impl Default for FileState {
    fn default() -> Self {
        let (jobs_tx, jobs_rx) = channel();
        Self {
            toast: None,
            undo: Vec::new(),
            next_undo_id: 1,
            rename: None,
            exif_date: None,
            iptc: None,
            batch: None,
            search: None,
            slideshow: None,
            screenshot: None,
            print: None,
            view_turns: HashMap::new(),
            watch: None,
            rescan_at: None,
            stamp: None,
            jobs_tx,
            jobs_rx,
        }
    }
}

impl FileState {
    /// A dialog has the keyboard.
    pub fn dialog_open(&self) -> bool {
        self.rename.is_some()
            || self.exif_date.is_some()
            || self.iptc.is_some()
            || self.batch.is_some()
            || self.search.is_some()
            || self.slideshow.is_some()
            || self.screenshot.is_some()
            || self.print.is_some()
    }

    /// Esc: closes an open dialog. Returns true if there was one.
    pub fn close_dialog(&mut self) -> bool {
        let open = self.dialog_open();
        self.rename = None;
        self.exif_date = None;
        self.iptc = None;
        self.batch = None;
        self.search = None;
        self.slideshow = None;
        self.screenshot = None;
        self.print = None;
        open
    }

    /// The on-screen turn of `path` (R / L / H / V pressed earlier), if any.
    pub fn view_turn(&self, path: &Path) -> Option<Orientation> {
        self.view_turns.get(path).map(|(turn, _)| *turn)
    }

    /// Drops the turn of `path` if the file content changed since it was turned.
    fn forget_turn_if_changed(&mut self, path: &Path) {
        if let Some((_, old)) = self.view_turns.get(path)
            && *old != stamp(path)
        {
            log::info!("changed on disk, view turn dropped: {}", path.display());
            self.view_turns.remove(path);
        }
    }

    /// The turn was saved into the file.
    pub fn forget_turn(&mut self, path: &Path) {
        self.view_turns.remove(path);
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    /// The id of the entry the next undo takes back.
    pub fn top_undo_id(&self) -> Option<u64> {
        self.undo.last().map(|(id, _)| *id)
    }

    /// Remembers the shown file's state, to notice edits made by other programs.
    pub fn remember(&mut self, path: &Path) {
        self.stamp = stamp(path).map(|s| (path.to_path_buf(), s));
    }
}

impl RustViewApp {
    /// The order and filter of the folder list, from the settings.
    pub(super) fn order(&self) -> Order {
        Order {
            by: self.settings.sort_by,
            descending: self.settings.sort_descending,
            show: self.settings.show,
        }
    }

    pub(super) fn toast(&mut self, mut toast: Toast) {
        if toast.has_undo()
            && let Some(id) = self.files.top_undo_id()
        {
            toast.set_undo_id(id);
        }
        self.files.toast = Some(toast);
    }

    pub(super) fn push_undo(&mut self, undo: Undo) {
        let id = self.files.next_undo_id;
        self.files.next_undo_id += 1;
        self.files.undo.push((id, undo));
        if self.files.undo.len() > UNDO_LIMIT {
            self.files.undo.remove(0);
        }
    }

    /// Runs a file action (from a key or the menu).
    pub(super) fn run_file_action(&mut self, action: Action, ctx: &egui::Context) {
        match action {
            Action::Undo => self.undo(),
            Action::SortBy(by) => {
                self.settings.sort_by = by;
                self.order_changed(ctx);
            }
            Action::ToggleDescending => {
                self.settings.sort_descending = !self.settings.sort_descending;
                self.order_changed(ctx);
            }
            Action::Show(show) => {
                self.settings.show = show;
                self.order_changed(ctx);
            }
            _ => {
                let Some(path) = self.wanted.clone() else {
                    return;
                };
                match action {
                    Action::Trash => self.trash(path),
                    Action::Rename => self.files.rename = Some(RenameDialog::new(path)),
                    Action::CopyToFolder => self.copy_or_move(path, false),
                    Action::MoveToFolder => self.copy_or_move(path, true),
                    Action::Reveal => crate::platform::reveal(&path),
                    Action::CopyPath => {
                        ctx.copy_text(path.to_string_lossy().into_owned());
                        self.toast(Toast::info(t("files.path_copied")));
                    }
                    Action::CopyImage if crate::media::is_playable(&path) => {
                        self.run_file_action(Action::CopyPath, ctx);
                    }
                    Action::CopyImage => self.copy_image(path, ctx),
                    Action::Turn(op) => self.turn(path, op),
                    _ => {}
                }
            }
        }
    }

    fn order_changed(&mut self, ctx: &egui::Context) {
        self.settings_changed(ctx);
        self.rescan();
    }

    /// Lists the folder again in the background (the current file stays on screen).
    pub(super) fn rescan(&mut self) {
        self.meta_panel.recheck();
        if self.search.is_some() {
            let order = self.order();
            if let Some(f) = self.folder.as_mut() {
                f.resort(order);
            }
            self.index = self
                .wanted
                .as_deref()
                .and_then(|w| self.folder.as_ref()?.index_of(w));
            return;
        }
        if let Some(wanted) = &self.wanted {
            self.folder_rx = Some(Folder::scan_in_background(wanted, self.order()));
        }
    }

    /// Many files left the folder at once (a batch trash or move): the list shrinks, the
    /// index follows the shown file, and if that one is gone the neighbour is shown (as in
    /// `file_left`).
    pub(super) fn files_removed(&mut self, gone: &HashSet<PathBuf>) {
        let old_index = self.index;
        let Some(folder) = self.folder.as_mut() else {
            return;
        };
        folder.remove_many(gone);
        let len = folder.len();
        let wanted_gone = self.wanted.as_ref().is_some_and(|w| gone.contains(w));
        if !wanted_gone {
            self.index = self
                .wanted
                .as_deref()
                .and_then(|w| self.folder.as_ref()?.index_of(w));
            return;
        }
        if let Some(w) = self.wanted.clone() {
            self.cache.remove(&w);
        }
        let next = (len > 0)
            .then(|| old_index.unwrap_or(0).min(len - 1))
            .and_then(|i| Some((i, self.folder.as_ref()?.get(i)?.clone())));
        match next {
            Some((i, path)) => {
                self.index = Some(i);
                self.show(path);
            }
            None => {
                self.video.stop();
                self.index = None;
                self.wanted = None;
                self.drawn = None;
            }
        }
    }

    /// The file `path` left the folder (trash, move): show the next one.
    fn file_left(&mut self, path: &Path) {
        self.cache.remove(path);
        let next = self.folder.as_mut().and_then(|f| {
            let i = f.remove(path)?;
            let len = f.len();
            (len > 0).then(|| i.min(len - 1))
        });
        match next.and_then(|i| Some((i, self.folder.as_ref()?.get(i)?.clone()))) {
            Some((i, next)) => {
                self.index = Some(i);
                self.show(next);
            }
            None => {
                self.video.stop();
                self.index = None;
                self.wanted = None;
                self.drawn = None;
            }
        }
    }

    fn trash(&mut self, path: PathBuf) {
        if self.modal_busy() {
            return;
        }
        if self.drawn_is_media() {
            self.video.stop();
        }
        match files::trash(&path, crate::platform::trash) {
            Ok(undo) => {
                let can_undo = undo.is_some();
                if let Some(undo) = undo {
                    self.push_undo(undo);
                }
                let text = t_args("files.trashed", &[("name", &name_of(&path))]);
                self.toast(Toast::info(text).with_undo(can_undo));
                self.file_left(&path);
            }
            Err(e) => {
                log::warn!("trash failed {}: {e}", path.display());
                self.toast(Toast::error(t_args(
                    "files.failed",
                    &[("error", &e.to_string())],
                )));
            }
        }
    }

    fn undo(&mut self) {
        if self.modal_busy() {
            return;
        }
        self.meta_panel.recheck();
        let Some(undo) = self.files.undo.last().map(|(_, u)| u.clone()) else {
            self.toast(Toast::info(t("files.nothing_to_undo")));
            return;
        };
        match undo.undo_counted() {
            Ok(reverted) => {
                self.files.undo.pop();
                let (path, failed) = (reverted.path, reverted.failed);
                log::info!("undo: {} ({failed} failed)", path.display());
                for p in undo.paths() {
                    crate::grid::store::forget(&p);
                }
                if failed > 0 {
                    self.toast(Toast::error(t_count("files.undo_partial", failed, &[])));
                } else {
                    self.toast(Toast::info(t("files.undone")));
                }
                if let Undo::RenamedSet(pairs) = &undo {
                    let back: Vec<_> = pairs.iter().map(|(f, t)| (t.clone(), f.clone())).collect();
                    self.renamed_many(&back);
                } else if let (Some(_), Undo::Moved { from, to }) = (&self.search, &undo) {
                    let map = [(to.clone(), from.clone())];
                    self.renamed_many(&map);
                } else if self.grid.is_some() || self.search.is_some() {
                    self.refresh_after_undo(&undo.paths());
                } else {
                    self.open(path);
                }
            }
            Err(e) => {
                log::warn!("undo failed: {e}");
                let text = if e.kind() == std::io::ErrorKind::AlreadyExists {
                    t("files.undo_exists")
                } else {
                    t_args("files.failed", &[("error", &e.to_string())])
                };
                self.toast(Toast::error(text));
            }
        }
    }

    fn finish_rename(&mut self, name: String) {
        if self.grid_op.is_some() || self.edit.save_running() {
            return;
        }
        let Some(dialog) = self.files.rename.as_mut() else {
            return;
        };
        let path = dialog.path.clone();
        match files::rename(&path, &name) {
            Ok(undo) => {
                self.files.rename = None;
                if let Undo::Moved { to, .. } = &undo {
                    self.renamed(&path, to.clone());
                }
                self.push_undo(undo);
            }
            Err(RenameError::Name(e)) => dialog.error = Some(t(e.key())),
            Err(RenameError::Io(e)) => {
                dialog.error = Some(t_args("files.failed", &[("error", &e.to_string())]));
            }
        }
    }

    /// Many files got new names at once (`(old, new)` pairs, names may swap): the image on
    /// screen, the cache, the view turns, the folder list and the grid selection go along.
    pub(super) fn renamed_many(&mut self, pairs: &[(PathBuf, PathBuf)]) {
        let map: HashMap<PathBuf, PathBuf> = pairs.iter().cloned().collect();
        let keep = self.keep_list();
        let entries: Vec<_> = pairs
            .iter()
            .filter_map(|(old, new)| Some((new.clone(), self.cache.remove(old)?)))
            .collect();
        for (new, entry) in entries {
            self.cache.insert(new, entry, &keep);
        }
        let turns: Vec<_> = pairs
            .iter()
            .filter_map(|(old, new)| Some((new.clone(), self.files.view_turns.remove(old)?)))
            .collect();
        self.files.view_turns.extend(turns);
        let follow = |p: &mut Option<PathBuf>| {
            if let Some(new) = p.as_ref().and_then(|p| map.get(p)) {
                *p = Some(new.clone());
            }
        };
        follow(&mut self.wanted);
        follow(&mut self.drawn);
        if let Some(wanted) = self.wanted.clone() {
            self.files.remember(&wanted);
        }
        if let Some(folder) = self.folder.as_mut() {
            folder.rename_many(&map);
        }
        if let Some(g) = self.grid.as_mut() {
            g.renamed(&map);
        }
        for (old, new) in pairs {
            crate::grid::store::forget(old);
            crate::grid::store::forget(new);
            if let Some(g) = self.grid.as_mut() {
                g.invalidate(old);
                g.invalidate(new);
            }
        }
        self.rescan();
    }

    /// `old` is now called `new`: the image on screen and its cache entry go along.
    fn renamed(&mut self, old: &Path, new: PathBuf) {
        let keep = self.keep_list();
        if let Some(entry) = self.cache.remove(old) {
            self.cache.insert(new.clone(), entry, &keep);
        }
        if let Some(folder) = self.folder.as_mut() {
            folder.rename_entry(old, new.clone());
        }
        if let Some(turn) = self.files.view_turns.remove(old) {
            self.files.view_turns.insert(new.clone(), turn);
        }
        if self.wanted.as_deref() == Some(old) {
            self.wanted = Some(new.clone());
            self.files.remember(&new);
        }
        if self.drawn.as_deref() == Some(old) {
            self.drawn = Some(new);
        }
    }

    /// Asks for a folder with the system dialog (blocks until closed).
    pub(super) fn pick_folder(&self, path: &Path) -> Option<PathBuf> {
        let start = self
            .settings
            .last_target_dir
            .clone()
            .filter(|d| d.is_dir())
            .or_else(|| path.parent().map(Path::to_path_buf));
        let mut dialog = rfd::FileDialog::new().set_title(t("files.pick_folder"));
        if let Some(dir) = start {
            dialog = dialog.set_directory(dir);
        }
        dialog.pick_folder()
    }

    fn copy_or_move(&mut self, path: PathBuf, moving: bool) {
        if self.modal_busy() {
            return;
        }
        let Some(dir) = self.pick_folder(&path) else {
            return;
        };
        self.settings.last_target_dir = Some(dir.clone());
        self.settings.save();
        let here = path
            .parent()
            .is_some_and(|p| crate::platform::same_file(p, &dir));
        if moving && here {
            self.toast(Toast::info(t("files.same_folder")));
            return;
        }
        let folder_name = name_of(&dir);
        if moving {
            if self.drawn_is_media() {
                self.video.stop();
            }
            match files::move_to(&path, &dir) {
                Ok(undo) => {
                    self.push_undo(undo);
                    let text = t_args("files.moved", &[("folder", &folder_name)]);
                    self.toast(Toast::info(text).with_undo(true));
                    self.file_left(&path);
                }
                Err(e) => self.toast(Toast::error(t_args(
                    "files.failed",
                    &[("error", &e.to_string())],
                ))),
            }
        } else {
            match files::copy_to(&path, &dir) {
                Ok(_) => self.toast(Toast::info(t_args(
                    "files.copied",
                    &[("folder", &folder_name)],
                ))),
                Err(e) => self.toast(Toast::error(t_args(
                    "files.failed",
                    &[("error", &e.to_string())],
                ))),
            }
        }
    }

    /// Puts the full image (upright, full resolution) on the clipboard, decoded in the
    /// background.
    pub(super) fn copy_image(&mut self, path: PathBuf, ctx: &egui::Context) {
        let turn = self.files.view_turn(&path).unwrap_or_default();
        let tx = self.files.jobs_tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let done = match crate::decode::decode(&path, None) {
                Ok(decoded) => {
                    let image = decoded.image;
                    let (pixels, size) = decoded
                        .orientation
                        .then(turn)
                        .apply(image.pixels(), image.resolution());
                    ctx.copy_image(egui::ColorImage::new(size, pixels));
                    JobDone::Copied
                }
                Err(e) => {
                    log::warn!("copy image failed {}: {e:?}", path.display());
                    JobDone::CopyFailed
                }
            };
            let _ = tx.send(done);
            crate::wake::wake();
        });
    }

    /// R / L / H / V: turns the image on screen only, instantly. The file is not changed;
    /// the turn is remembered for this file while the app runs.
    fn turn(&mut self, path: PathBuf, op: Orientation) {
        if crate::media::is_playable(&path) {
            return;
        }
        let Some(Entry::Image(img)) = self.cache.get_mut(&path) else {
            return; // still loading or broken
        };
        img.reorient(op);
        let total = self.files.view_turn(&path).unwrap_or_default().then(op);
        if total == Orientation::Normal {
            self.files.view_turns.remove(&path);
        } else {
            let old = self.files.view_turns.get(&path).map(|(_, s)| *s);
            let state = old.unwrap_or_else(|| stamp(&path));
            self.files.view_turns.insert(path.clone(), (total, state));
        }
        if self.drawn.as_deref() == Some(path.as_path()) {
            self.view.reset();
        }
    }

    fn poll_jobs(&mut self) {
        while let Ok(done) = self.files.jobs_rx.try_recv() {
            match done {
                JobDone::Copied => self.toast(Toast::info(t("files.image_copied"))),
                JobDone::CopyFailed => self.toast(Toast::error(t("files.copy_failed"))),
            }
        }
    }

    /// A folder list arrived: watch that folder.
    pub(super) fn ensure_watch(&mut self) {
        if self.search.is_some() {
            return;
        }
        let Some(dir) = self.wanted.as_deref().and_then(Path::parent) else {
            return;
        };
        if self.files.watch.as_ref().is_some_and(|w| w.dir() == dir) {
            return;
        }
        self.files.watch = FolderWatch::new(dir);
    }

    /// Changes in the folder: list it again shortly; reload the shown file if it changed.
    fn poll_watch(&mut self, ctx: &egui::Context) {
        if let Some(watch) = &self.files.watch {
            let changed = watch.changes();
            if !changed.is_empty() {
                // Cached neighbours that changed are decoded again when needed.
                for path in &changed {
                    if let Some(grid) = self.grid.as_mut() {
                        grid.invalidate(path);
                    }
                    if Some(path) != self.wanted.as_ref() && Some(path) != self.drawn.as_ref() {
                        self.cache.remove(path);
                        self.files.forget_turn_if_changed(path);
                    }
                }
                self.files.rescan_at = Some(Instant::now() + RESCAN_DELAY);
            }
        }
        let Some(at) = self.files.rescan_at else {
            return;
        };
        let now = Instant::now();
        if now < at {
            ctx.request_repaint_after(at - now);
            return;
        }
        self.files.rescan_at = None;
        self.rescan();
        if let Some((path, old)) = self.files.stamp.clone()
            && self.wanted.as_ref() == Some(&path)
            && !crate::media::is_playable(&path)
            && let Some(new) = stamp(&path)
            && new != old
        {
            log::info!("changed on disk, reloading: {}", path.display());
            self.files.forget_turn_if_changed(&path);
            self.files.remember(&path);
            self.loader.request(path);
        }
    }

    /// Toast, dialogs and background results; called once per frame.
    pub(super) fn files_ui(&mut self, ctx: &egui::Context) {
        self.poll_jobs();
        self.poll_grid_op(ctx);
        self.poll_watch(ctx);
        let palette = self.theme.palette;
        let top = self.files.top_undo_id();
        if let Some(toast) = self.files.toast.as_mut()
            && toast.has_undo()
            && toast.undo_id() != top
        {
            toast.drop_undo();
        }
        if let Some(toast) = &self.files.toast {
            if toast.expired() {
                self.files.toast = None;
            } else {
                match toast.show(ctx, &palette) {
                    Clicked::Nothing => {}
                    Clicked::Undo => {
                        self.files.toast = None;
                        self.undo();
                    }
                    Clicked::ScreenSettings => {
                        self.files.toast = None;
                        crate::platform::open_screen_access_settings();
                    }
                    Clicked::Reveal(path) => {
                        self.files.toast = None;
                        crate::platform::reveal(&path);
                    }
                }
            }
        }
        if let Some(dialog) = self.files.rename.as_mut() {
            match dialog.show(ctx, &palette) {
                Answer::Open => {}
                Answer::Cancel => self.files.rename = None,
                Answer::Done(name) => self.finish_rename(name),
            }
        }
        if let Some(dialog) = self.files.exif_date.as_mut() {
            match dialog.show(ctx, &palette) {
                Answer::Open => {}
                Answer::Cancel => self.files.exif_date = None,
                Answer::Done(job) => {
                    if let Some(d) = self.files.exif_date.take() {
                        self.start_exif_dates(d.targets, job);
                    }
                }
            }
        }
        self.search_dialog_ui(ctx);
        self.slideshow_dialog_ui(ctx);
        self.screenshot_dialog_ui(ctx);
        self.poll_capture(ctx);
        self.print_ui(ctx);
        self.poll_icons_job();
        if let Some(dialog) = self.files.batch.as_mut() {
            match dialog.show(ctx, &palette) {
                Answer::Open => {}
                Answer::Cancel => self.files.batch = None,
                Answer::Done(()) => self.start_batch_window(),
            }
        }
        if let Some(dialog) = self.files.iptc.as_mut() {
            match dialog.show(ctx, &palette) {
                Answer::Open => {}
                Answer::Cancel => self.files.iptc = None,
                Answer::Done(job) => {
                    if let Some(d) = self.files.iptc.take() {
                        self.start_iptc(d.targets, job);
                    }
                }
            }
        }
    }
}
