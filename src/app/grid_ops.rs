//! File operations of the grid on the selection: trash, copy / move, turn (on a background
//! thread, with progress and Cancel), the summary toast and its Undo.

use crate::files::name_of;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, channel};

use eframe::egui;

use super::RustViewApp;
use crate::decode::Orientation;
use crate::files::batch::{self, DateJob, IptcJob, Progress, Summary};
use crate::grid::GridAction;
use crate::i18n::{t, t_args, t_count};
use crate::ui::toast::Toast;

/// The progress bar is shown only for batches longer than this.
const PROGRESS_FROM: usize = 10;

/// What a finished batch hands back.
pub(super) enum Done {
    Files(Summary),
    Convert(crate::batch::convert::ConvertSummary),
    Rename(crate::batch::pattern::RenameSummary),
    /// The batch could not start (a text key for the error).
    Failed(&'static str),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Kind {
    Trash,
    /// The pictures marked for the Trash.
    TrashRejected,
    Copy,
    Move,
    Turn,
    AutoRotate,
    ExifDate,
    Iptc,
    Convert,
    Rename,
}

impl Kind {
    fn busy_key(self) -> &'static str {
        match self {
            Kind::Trash | Kind::TrashRejected => "grid.busy_trash",
            Kind::Copy => "grid.busy_copy",
            Kind::Move => "grid.busy_move",
            Kind::Turn => "grid.busy_turn",
            Kind::AutoRotate => "grid.busy_auto_rotate",
            Kind::ExifDate => "exifdate.busy",
            Kind::Iptc => "iptc.busy",
            Kind::Convert => "batch.busy_convert",
            Kind::Rename => "batch.busy_rename",
        }
    }

    /// The batch changes metadata only: pixels, thumbnails and viewer caches stay valid.
    fn metadata_only(self) -> bool {
        matches!(self, Kind::ExifDate | Kind::Iptc)
    }
}

impl Running {
    /// Long batches (and conversions, which are slow per file) show a progress bar.
    fn shows_progress(&self) -> bool {
        self.total > PROGRESS_FROM || matches!(self.kind, Kind::Convert | Kind::Rename)
    }
}

/// A batch running on its own thread.
pub struct Running {
    kind: Kind,
    total: usize,
    done: Arc<AtomicUsize>,
    cancel: Arc<AtomicBool>,
    rx: Receiver<Done>,
    /// Target folder name (copy, move), for the summary.
    folder: String,
}

impl RustViewApp {
    /// Does `action` on the selected files (or the focused one). `dir`: the target folder of
    /// copy / move (None: ask with the system dialog).
    pub(super) fn grid_act(
        &mut self,
        action: GridAction,
        dir: Option<PathBuf>,
        ctx: &egui::Context,
    ) {
        if action == GridAction::AlwaysOnTop {
            self.toggle_always_on_top(ctx);
            return;
        }
        if action == GridAction::PasteClipboard {
            self.paste_clipboard(ctx);
            return;
        }
        if action == GridAction::Search {
            self.search_action();
            return;
        }
        if action == GridAction::Print {
            let path = self
                .grid
                .as_ref()
                .and_then(|g| g.focused_path(self.folder.as_ref()));
            self.print_action(path, ctx);
            return;
        }
        if action == GridAction::Screenshot {
            self.screenshot_action();
            return;
        }
        if action == GridAction::OpenFile {
            self.open_file_dialog();
            return;
        }
        if action == GridAction::OpenFolder {
            self.open_folder_dialog();
            return;
        }
        if matches!(action, GridAction::Slideshow | GridAction::SlideshowNow) {
            self.slideshow_from_grid(action == GridAction::SlideshowNow, ctx);
            return;
        }
        if let GridAction::Filter(filter) = action {
            self.set_filter(filter);
            return;
        }
        if action == GridAction::Compare {
            self.enter_compare_from_grid();
            ctx.request_repaint();
            return;
        }
        // Marking has its own rules for what else is running.
        if let GridAction::Mark(mark) = action {
            self.mark_action(mark, ctx);
            return;
        }
        if self.modal_busy() {
            return; // one job at a time
        }
        if action == GridAction::TrashRejected {
            self.trash_rejected_action(crate::files::purge::Bin::System);
            return;
        }
        if action == GridAction::Batch {
            self.batch_action();
            return;
        }
        let targets = self
            .grid
            .as_ref()
            .map(|g| g.targets(self.folder.as_ref()))
            .unwrap_or_default();
        let Some(first) = targets.first().cloned() else {
            return;
        };
        match action {
            GridAction::Reveal => crate::platform::reveal(&first),
            GridAction::CopyPaths => self.copy_paths(&targets, ctx),
            GridAction::Copy if targets.len() == 1 && !crate::media::is_playable(&first) => {
                self.copy_image(first, ctx)
            }
            GridAction::Copy => self.copy_paths(&targets, ctx),
            GridAction::Trash => self.start_batch(Kind::Trash, targets, None),
            GridAction::Turn(op) => self.start_batch_turn(targets, op),
            GridAction::ExifDate => self.open_exif_date_dialog(targets),
            GridAction::Iptc => self.open_iptc_dialog(targets),
            GridAction::AutoRotate => self.start_batch(Kind::AutoRotate, targets, None),
            GridAction::Batch
            | GridAction::OpenFile
            | GridAction::OpenFolder
            | GridAction::Screenshot
            | GridAction::Print
            | GridAction::Search
            | GridAction::Slideshow
            | GridAction::SlideshowNow
            | GridAction::AlwaysOnTop
            | GridAction::PasteClipboard
            | GridAction::Mark(_)
            | GridAction::Compare
            | GridAction::Filter(_)
            | GridAction::TrashRejected => {}
            GridAction::CopyTo | GridAction::MoveTo => {
                let moving = action == GridAction::MoveTo;
                let Some(dir) = dir.or_else(|| self.pick_folder(&first)) else {
                    return;
                };
                self.settings.last_target_dir = Some(dir.clone());
                self.settings.save();
                let same = targets.iter().all(|p| {
                    p.parent()
                        .is_some_and(|d| crate::platform::same_file(d, &dir))
                });
                if moving && same {
                    self.toast(Toast::info(t("files.same_folder")));
                    return;
                }
                let kind = if moving { Kind::Move } else { Kind::Copy };
                self.start_batch(kind, targets, Some(dir));
            }
        }
    }

    /// The menu item (viewer: the shown file; grid: the selection or the focused file).
    pub(super) fn auto_rotate_action(&mut self) {
        if self.grid_op.is_some() {
            return;
        }
        let targets = match &self.grid {
            Some(g) => g.targets(self.folder.as_ref()),
            None => self.wanted.iter().cloned().collect(),
        };
        if !targets.is_empty() {
            self.start_batch(Kind::AutoRotate, targets, None);
        }
    }

    fn copy_paths(&mut self, targets: &[PathBuf], ctx: &egui::Context) {
        let text: Vec<String> = targets
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        ctx.copy_text(text.join("\n"));
        self.toast(Toast::info(t("files.path_copied")));
    }

    fn start_batch_turn(&mut self, targets: Vec<PathBuf>, op: Orientation) {
        self.spawn_batch(Kind::Turn, targets, None, Some(op), None, None);
    }

    /// Changes the EXIF dates of `targets` (the dialog's answer) on a background thread.
    pub(super) fn start_exif_dates(&mut self, targets: Vec<PathBuf>, job: DateJob) {
        if self.grid_op.is_some() || targets.is_empty() {
            return;
        }
        self.spawn_batch(Kind::ExifDate, targets, None, None, Some(job), None);
    }

    /// Changes the IPTC fields of `targets` (the dialog's answer) on a background thread.
    pub(super) fn start_iptc(&mut self, targets: Vec<PathBuf>, job: IptcJob) {
        if self.grid_op.is_some() || targets.is_empty() {
            return;
        }
        if self.settings.iptc_keep_date != job.keep_date {
            self.settings.iptc_keep_date = job.keep_date;
            self.settings.save();
        }
        self.spawn_batch(Kind::Iptc, targets, None, None, None, Some(job));
    }

    fn start_batch(&mut self, kind: Kind, targets: Vec<PathBuf>, dir: Option<PathBuf>) {
        self.spawn_batch(kind, targets, dir, None, None, None);
    }

    fn spawn_batch(
        &mut self,
        kind: Kind,
        targets: Vec<PathBuf>,
        dir: Option<PathBuf>,
        op: Option<Orientation>,
        dates: Option<DateJob>,
        iptc: Option<IptcJob>,
    ) {
        self.after_marks(true, move |app| {
            app.run_batch_thread(kind, targets, dir, op, dates, iptc);
        });
    }

    fn run_batch_thread(
        &mut self,
        kind: Kind,
        targets: Vec<PathBuf>,
        dir: Option<PathBuf>,
        op: Option<Orientation>,
        dates: Option<DateJob>,
        iptc: Option<IptcJob>,
    ) {
        if self.drawn_is_media() {
            self.video.stop();
        }
        let done = Arc::new(AtomicUsize::new(0));
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = channel();
        let keep_date = self.settings.keep_date_on_rotate;
        let folder = dir.as_deref().map(name_of).unwrap_or_default();
        self.grid_op = Some(Running {
            kind,
            total: targets.len(),
            done: Arc::clone(&done),
            cancel: Arc::clone(&cancel),
            rx,
            folder,
        });
        std::thread::spawn(move || {
            let p = Progress {
                done: &done,
                cancel: &cancel,
            };
            let summary = match (kind, dir.as_deref(), op) {
                (Kind::ExifDate, _, _) => match &dates {
                    Some(job) => batch::change_dates_all(&targets, job, &p),
                    None => Summary::default(),
                },
                (Kind::Iptc, _, _) => match &iptc {
                    Some(job) => batch::change_iptc_all(&targets, job, &p),
                    None => Summary::default(),
                },
                (Kind::Trash, _, _) => batch::trash_all(&targets, crate::platform::trash, &p),
                (Kind::Copy, Some(d), _) => batch::copy_all(&targets, d, &p),
                (Kind::Move, Some(d), _) => batch::move_all(&targets, d, &p),
                (Kind::Turn, _, Some(op)) => batch::turn_all(&targets, op, keep_date, &p),
                (Kind::AutoRotate, _, _) => batch::auto_rotate_all(&targets, keep_date, &p),
                _ => Summary::default(),
            };
            let _ = tx.send(Done::Files(summary));
            crate::wake::wake();
        });
    }

    /// Runs `work` on its own thread as the current batch (progress, Cancel, result).
    pub(super) fn spawn_work(
        &mut self,
        kind: Kind,
        total: usize,
        work: impl FnOnce(&Progress) -> Done + Send + 'static,
    ) {
        self.after_marks(true, move |app| app.run_work_thread(kind, total, work));
    }

    fn run_work_thread(
        &mut self,
        kind: Kind,
        total: usize,
        work: impl FnOnce(&Progress) -> Done + Send + 'static,
    ) {
        if self.drawn_is_media() {
            self.video.stop();
        }
        let done = Arc::new(AtomicUsize::new(0));
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = channel();
        self.grid_op = Some(Running {
            kind,
            total,
            done: Arc::clone(&done),
            cancel: Arc::clone(&cancel),
            rx,
            folder: String::new(),
        });
        std::thread::spawn(move || {
            let result = work(&Progress {
                done: &done,
                cancel: &cancel,
            });
            let _ = tx.send(result);
            crate::wake::wake();
        });
    }

    /// The progress card over the viewer (the grid has its own bar in the toolbar).
    fn viewer_progress(&mut self, ctx: &egui::Context) {
        let Some(op) = self.grid_op.as_ref().filter(|op| op.shows_progress()) else {
            return;
        };
        let palette = self.theme.palette;
        let (done, total) = (op.done.load(Ordering::Relaxed), op.total);
        let mut cancel = false;
        egui::Area::new(egui::Id::unique("batch_progress"))
            .anchor(egui::Align2::CENTER_TOP, [0.0, 14.0])
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(palette.panel)
                    .stroke(egui::Stroke::new(1.0, palette.border))
                    .corner_radius(ui.visuals().widgets.inactive.corner_radius)
                    .inner_margin(egui::Margin::symmetric(14, 8))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(format!("{}  {done} / {total}", t(op.kind.busy_key())));
                            ui.add(
                                egui::ProgressBar::new(done as f32 / total.max(1) as f32)
                                    .desired_width(140.0),
                            );
                            if ui.button(t("files.cancel")).clicked() {
                                cancel = true;
                            }
                        });
                    });
            });
        if cancel && let Some(op) = &self.grid_op {
            op.cancel.store(true, Ordering::Relaxed);
        }
    }

    /// Asks the running batch to stop (it ends after the file it is on). False if none runs.
    pub(super) fn cancel_grid_op(&mut self) -> bool {
        match &self.grid_op {
            Some(op) => {
                op.cancel.store(true, Ordering::Relaxed);
                true
            }
            None => false,
        }
    }

    /// A batch or a save is running (the app must not quit under it).
    pub(super) fn jobs_running(&self) -> bool {
        self.grid_op.is_some() || self.edit.save_running()
    }

    /// Per frame: shows the progress in the grid, handles Cancel, takes a finished batch.
    pub(super) fn poll_grid_op(&mut self, ctx: &egui::Context) {
        if let Some(grid) = self.grid.as_mut() {
            if std::mem::take(&mut grid.cancel_requested)
                && let Some(op) = &self.grid_op
            {
                op.cancel.store(true, Ordering::Relaxed);
            }
            grid.progress = self
                .grid_op
                .as_ref()
                .filter(|op| op.shows_progress())
                .map(|op| crate::grid::Progress {
                    label: t(op.kind.busy_key()),
                    done: op.done.load(Ordering::Relaxed),
                    total: op.total,
                })
                .or_else(|| self.dev_progress.then(demo_progress));
        }
        if self.grid.is_none() {
            self.viewer_progress(ctx);
        }
        let Some(op) = &self.grid_op else { return };
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
        let Ok(done) = op.rx.try_recv() else {
            return;
        };
        let (kind, folder) = (op.kind, op.folder.clone());
        self.grid_op = None;
        match done {
            Done::Files(mut summary) => self.finish_batch(kind, &folder, &mut summary),
            Done::Convert(summary) => self.finish_convert(summary),
            Done::Rename(summary) => self.finish_rename_batch(summary),
            Done::Failed(key) => self.toast(Toast::error(t(key))),
        }
    }

    fn finish_batch(&mut self, kind: Kind, folder_name: &str, s: &mut Summary) {
        if kind.metadata_only() {
            self.meta_panel.recheck();
            self.rescan();
        }
        // Files that left the folder: out of the list, caches, selection.
        if !s.removed.is_empty() {
            let gone: HashSet<PathBuf> = s.removed.iter().cloned().collect();
            // Moved files take their recent entry along, the trashed ones lose it.
            let moves = s.moves();
            self.recent.renamed(&moves);
            let trashed: Vec<PathBuf> = s
                .removed
                .iter()
                .filter(|p| !moves.iter().any(|(from, _)| from == *p))
                .cloned()
                .collect();
            self.recent.removed(&trashed);
            self.files_removed(&gone);
        }
        let touched: &[PathBuf] = if kind.metadata_only() {
            &[]
        } else {
            &s.changed
        };
        for path in touched {
            crate::grid::store::forget(path);
        }
        self.marks.forget(&s.changed);
        for path in s.removed.iter().chain(touched) {
            self.cache.remove(path);
            self.files.forget_turn(path);
            if let Some(g) = self.grid.as_mut() {
                g.invalidate(path);
            }
        }
        if let Some(g) = self.grid.as_mut() {
            g.sel
                .retain_listed(self.folder.as_ref().map_or(&[], |f| f.paths()));
        }
        if kind == Kind::AutoRotate
            && self.grid.is_none()
            && let Some(path) = self.wanted.clone()
            && s.changed.contains(&path)
        {
            self.files.remember(&path);
            self.loader.request(path);
        }
        let group = s.undo();
        let can_undo = group.is_some();
        if let Some(undo) = group {
            self.push_undo(undo);
        }
        let nothing_done = s.done == 0 && s.failed > 0;
        let toast = if nothing_done && kind == Kind::TrashRejected {
            Toast::error(summary_text(kind, folder_name, s))
        } else if nothing_done {
            Toast::error(t_args(
                "files.failed",
                &[("error", s.first_error.as_deref().unwrap_or("?"))],
            ))
        } else {
            Toast::info(summary_text(kind, folder_name, s)).with_undo(can_undo)
        };
        self.toast(toast);
    }

    /// Undo while the grid is open: stay in the grid, refresh what changed.
    pub(super) fn refresh_after_undo(&mut self, paths: &[PathBuf]) {
        for path in paths {
            self.cache.remove(path);
            self.files.forget_turn(path);
            if let Some(g) = self.grid.as_mut() {
                g.invalidate(path);
            }
        }
        self.rescan();
    }

    /// Developer actions of the grid operations. Returns false for an unknown name.
    #[cfg(feature = "dev-tools")]
    pub(super) fn dev_grid_op(&mut self, name: &str, ctx: &egui::Context) -> bool {
        let turn = |o| GridAction::Turn(o);
        let (action, dir) = match name {
            "grid-compare" => (GridAction::Compare, None),
            "grid-trash" => (GridAction::Trash, None),
            "grid-rotate-r" => (turn(Orientation::Rotate90), None),
            "grid-rotate-l" => (turn(Orientation::Rotate270), None),
            "grid-rotate-h" => (turn(Orientation::FlipH), None),
            "grid-rotate-v" => (turn(Orientation::FlipV), None),
            "auto-rotate" => {
                self.auto_rotate_action();
                return true;
            }
            "grid-progress-demo" => {
                self.dev_progress = true;
                return true;
            }
            _ => {
                if let Some(d) = name.strip_prefix("grid-copy:") {
                    (GridAction::CopyTo, Some(PathBuf::from(d)))
                } else if let Some(d) = name.strip_prefix("grid-move:") {
                    (GridAction::MoveTo, Some(PathBuf::from(d)))
                } else {
                    return false;
                }
            }
        };
        self.grid_act(action, dir, ctx);
        true
    }
}

fn demo_progress() -> crate::grid::Progress {
    crate::grid::Progress {
        label: t("grid.busy_turn"),
        done: 17,
        total: 40,
    }
}

/// The summary line: what was done, then the exceptions, separated by " · ".
fn summary_text(kind: Kind, folder: &str, s: &Summary) -> String {
    let key = match kind {
        Kind::Trash | Kind::TrashRejected => "grid.trashed",
        Kind::Copy => "grid.copied",
        Kind::Move => "grid.moved",
        Kind::Turn => "grid.turned",
        Kind::AutoRotate => "grid.auto_rotated",
        Kind::ExifDate => "exifdate.done",
        Kind::Iptc => "iptc.done",
        Kind::Convert | Kind::Rename => "batch.converted",
    };
    let mut parts = vec![t_count(key, s.done, &[("folder", folder)])];
    if s.trimmed > 0 {
        parts.push(t_count("grid.part_trimmed", s.trimmed, &[]));
    }
    if s.skipped > 0 {
        let key = match kind {
            Kind::AutoRotate => "grid.part_skipped_auto",
            Kind::ExifDate => "exifdate.part_skipped",
            Kind::Iptc => "iptc.part_skipped",
            Kind::TrashRejected => "marks.part_skipped",
            _ => "grid.part_skipped",
        };
        parts.push(t_count(key, s.skipped, &[]));
    }
    if s.too_long > 0 {
        parts.push(t_count("iptc.part_too_long", s.too_long, &[]));
    }
    if s.failed > 0 {
        let error = s.first_error.as_deref().unwrap_or("?");
        // Here the reason matters: these files were meant to be gone.
        let key = match kind {
            Kind::TrashRejected => "marks.part_failed",
            _ => "grid.part_failed",
        };
        parts.push(t_count(key, s.failed, &[("error", error)]));
    }
    if s.cancelled {
        parts.push(t("grid.cancelled"));
    }
    parts.join(" · ")
}
