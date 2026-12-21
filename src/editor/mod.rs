//! Edit mode: the image at full resolution, operations with multi-step undo, saving.
//!
//! The heavy work (decoding, operations, preparing textures) runs on a background thread;
//! meanwhile the editor is `busy`: toolbar commands wait, drawing steps are queued.

pub mod crop;
pub mod draw_tool;
pub mod effect_panel;
pub mod effect_tool;
pub mod effects;
pub mod eyedropper;
pub mod history;
pub mod ops;
pub mod overlay;
pub mod paint;
pub mod pixels;
mod resample;
pub mod retouch;
pub mod save;
pub mod text;
pub mod toolbar;

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use eframe::egui;

use crate::decode::Orientation;
use crate::files::lossless;
use crate::loader::Prepared;
use crate::viewer::ShownImage;
use crate::viewer::tiles::{self, MAX_TILE_SIDE};
use crate::viewer::view::View;
use crop::{CropTool, Grid};
use history::History;
use ops::Op;
use pixels::Pixels;

/// The active tool. Cropping is the default (left drag); straightening shows its own
/// controls and a preview; the drawing tools paint with the left button.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Tool {
    Crop,
    Straighten {
        degrees: f32,
        auto_crop: bool,
    },
    Paint(draw_tool::PaintTool),
    /// An effect with a settings row and a live preview.
    Effect(effects::EffectKind),
}

impl Tool {
    /// Uses the rectangle selection (crop, pixelate, blur).
    pub fn selects(self) -> bool {
        use draw_tool::PaintTool;
        matches!(
            self,
            Tool::Crop | Tool::Paint(PaintTool::Pixelate | PaintTool::Blur)
        )
    }
}

/// What a finished background job brings.
enum JobDone {
    Opened(Result<Opened, String>),
    /// The image at `step`; `op` is set for a new operation (else undo / redo).
    Step {
        op: Option<Op>,
        step: usize,
        pixels: Arc<Pixels>,
        prepared: Prepared,
    },
}

struct Opened {
    pixels: Pixels,
    prepared: Prepared,
    original: Option<Vec<u8>>,
    format: &'static str,
    /// Several frames or pages: only the first is edited.
    multi_frame: bool,
    high_depth: bool,
}

/// What the editor is busy with. One value owns the receiver of the background work, so
/// `busy`, `dirty` and "may a drawing step wait" all come from the same place.
enum Job {
    Idle,
    /// Decoding the file.
    Opening(Receiver<JobDone>),
    /// A new operation is computed (its preview stays on screen until it is done).
    Step {
        op: Op,
        rx: Receiver<JobDone>,
    },
    /// Undo / redo to step `to`.
    Jump {
        to: usize,
        rx: Receiver<JobDone>,
    },
    /// The app saves the image of step `step` (the history is frozen meanwhile).
    Saving {
        step: usize,
    },
}

/// Something the app should know about (shown as a message).
pub enum Event {
    OpenFailed(String),
    /// A background step (or undo / redo) died without a result; the image is as before.
    StepFailed,
    /// Only the first frame of an animation is edited.
    FirstFrameOnly,
}

pub struct Editor {
    pub path: PathBuf,
    /// Format name of the opened file.
    pub format: &'static str,
    /// The original file content if it is a JPEG (lossless saving, EXIF).
    pub original: Option<Arc<Vec<u8>>>,
    /// The file has more than 8 bits per channel (edited and saved at 8).
    pub high_depth: bool,
    /// The file has several frames or pages; only the first is edited, so saving over the
    /// file would drop the rest.
    pub multi_frame: bool,
    history: Option<History>,
    shown: Option<ShownImage>,
    pub view: View,
    pub crop: CropTool,
    pub tool: Tool,
    job: Job,
    /// Drawing steps waiting for the running job or save (a quick second stroke is not
    /// lost). Only kept while the job leaves the image size alone.
    queued: VecDeque<Op>,
    /// Drawing in progress (stroke, shape, text, clone source).
    pub draw: draw_tool::DrawState,
    /// The preview of the active effect tool.
    pub effect: effect_tool::EffectState,
    /// Counts the image changes (a new step, undo, redo): a preview made from an older
    /// image is stale.
    revision: u64,
    /// Turn to apply right after opening (the viewer's R / L / H / V).
    pending_turn: Option<Orientation>,
    budget: usize,
    /// Lossless crop grid, cached per history step.
    grid_cache: Option<(usize, bool, Option<Grid>)>,
}

/// Pixels → textures (tiles), off the UI thread.
fn prepare(p: &Pixels, format: &'static str) -> Prepared {
    Prepared {
        tiles: tiles::split(p.to_color_image(), MAX_TILE_SIDE),
        texture_width: p.width,
        original_size: p.size(),
        orientation: Orientation::Normal,
        format,
        has_alpha: p.has_alpha(),
        file_size: 0,
        refinable: false,
        may_animate: false,
    }
}

impl Editor {
    /// Starts loading `path` at full resolution. `turn`: the on-screen turn of the viewer,
    /// applied as the first (undoable) step.
    pub fn open(path: PathBuf, turn: Option<Orientation>, budget: usize) -> Self {
        let (tx, rx) = channel();
        let p = path.clone();
        std::thread::spawn(move || {
            let result = (|| {
                let decoded = crate::decode::decode(&p, None).map_err(|e| e.code().to_owned())?;
                let pixels = Pixels::from_decoded(&decoded.image, decoded.orientation);
                let original = (decoded.format == "JPEG")
                    .then(|| std::fs::read(&p).ok())
                    .flatten();
                Ok(Opened {
                    prepared: prepare(&pixels, decoded.format),
                    pixels,
                    original,
                    format: decoded.format,
                    multi_frame: crate::decode::animation::is_multi_frame(&decoded, &p),
                    high_depth: decoded.high_depth,
                })
            })();
            let _ = tx.send(JobDone::Opened(result));
            crate::wake::wake();
        });
        Self {
            path,
            format: "",
            original: None,
            high_depth: false,
            multi_frame: false,
            history: None,
            shown: None,
            view: View::default(),
            crop: CropTool::default(),
            tool: Tool::Crop,
            job: Job::Opening(rx),
            queued: VecDeque::new(),
            draw: draw_tool::DrawState::default(),
            effect: effect_tool::EffectState::default(),
            revision: 0,
            pending_turn: turn.filter(|t| *t != Orientation::Normal),
            budget,
            grid_cache: None,
        }
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// A job or a save runs: toolbar commands wait.
    pub fn busy(&self) -> bool {
        !matches!(self.job, Job::Idle)
    }

    /// The running job leaves the image size and geometry as it is, so a drawing step made
    /// now still fits afterwards (drawing, effects, saving).
    fn keeps_size(&self) -> bool {
        match &self.job {
            Job::Idle | Job::Saving { .. } => true,
            Job::Step { op, .. } => matches!(op, Op::Paint(_) | Op::Effect(_)),
            Job::Opening(_) | Job::Jump { .. } => false,
        }
    }

    /// Drawing input makes sense now (a size-changing job would make it land wrong).
    pub fn accepts_drawing(&self) -> bool {
        self.ready() && self.keeps_size()
    }

    pub fn ready(&self) -> bool {
        self.history.is_some()
    }

    pub fn shown(&self) -> Option<&ShownImage> {
        self.shown.as_ref()
    }

    pub fn history(&self) -> Option<&History> {
        self.history.as_ref()
    }

    /// Unsaved work: a step that is not saved, or one still running or waiting.
    pub fn dirty(&self) -> bool {
        let Some(h) = &self.history else {
            return false;
        };
        let state = match &self.job {
            Job::Step { .. } => true,
            Job::Jump { to, .. } => h.dirty_at(*to),
            _ => h.dirty(),
        };
        state || !self.queued.is_empty()
    }

    /// Starts a save: the image and the step it is, or None while a job runs (nothing is
    /// saved then, so nothing can be marked saved by mistake). Editing waits until
    /// `finish_save`.
    pub fn begin_save(&mut self) -> Option<(Arc<Pixels>, usize)> {
        if self.busy() {
            return None;
        }
        let h = self.history.as_ref()?;
        let (pixels, step) = (h.current()?, h.pos());
        self.job = Job::Saving { step };
        Some((pixels, step))
    }

    /// The save ended. A good save marks exactly the step it wrote as saved; drawing steps
    /// that came in meanwhile start now.
    pub fn finish_save(&mut self, ok: bool) {
        let Job::Saving { step } = self.job else {
            return;
        };
        self.job = Job::Idle;
        if ok && let Some(h) = self.history.as_mut() {
            h.mark_saved_at(step);
        }
        if let Some(next) = self.queued.pop_front() {
            self.apply(next);
        }
    }

    pub fn set_budget(&mut self, bytes: usize) {
        self.budget = bytes;
        if let Some(h) = self.history.as_mut() {
            h.set_budget(bytes);
        }
    }

    /// The current image (for saving).
    pub fn current(&self) -> Option<Arc<Pixels>> {
        self.history.as_ref()?.current()
    }

    /// Size of the current image.
    pub fn size(&self) -> Option<[usize; 2]> {
        self.shown.as_ref().map(|s| s.display_size)
    }

    /// Receives background results. Call once per frame.
    pub fn poll(&mut self, ctx: &egui::Context) -> Vec<Event> {
        let mut events = Vec::new();
        let rx = match &self.job {
            Job::Opening(rx) | Job::Step { rx, .. } | Job::Jump { rx, .. } => rx,
            Job::Idle | Job::Saving { .. } => return events,
        };
        let done = match rx.try_recv() {
            Ok(done) => done,
            Err(TryRecvError::Empty) => return events,
            Err(TryRecvError::Disconnected) => {
                let was = std::mem::replace(&mut self.job, Job::Idle);
                self.queued.clear();
                log::error!("editor: the background job died without a result");
                events.push(if matches!(was, Job::Opening(_)) {
                    Event::OpenFailed("internal error".to_owned())
                } else {
                    Event::StepFailed
                });
                return events;
            }
        };
        self.job = Job::Idle;
        match done {
            JobDone::Opened(Err(code)) => events.push(Event::OpenFailed(code)),
            JobDone::Opened(Ok(o)) => {
                self.multi_frame = o.multi_frame;
                if o.multi_frame {
                    events.push(Event::FirstFrameOnly);
                }
                self.format = o.format;
                self.high_depth = o.high_depth;
                self.original = o.original.map(Arc::new);
                self.revision += 1;
                self.shown = Some(ShownImage::upload(ctx, &self.edit_name(), o.prepared));
                self.history = Some(History::new(o.pixels, self.budget));
                if let Some(turn) = self.pending_turn.take() {
                    self.apply(Op::Turn(turn));
                }
            }
            JobDone::Step {
                op,
                step,
                pixels,
                prepared,
            } => {
                let painted = op.as_ref().is_some_and(Op::is_paint);
                if let Some(h) = self.history.as_mut() {
                    match op {
                        Some(op) => h.push(op, pixels),
                        None => h.go_to(step, pixels),
                    }
                }
                self.revision += 1;
                let old_size = self.size();
                self.shown = Some(ShownImage::upload(ctx, &self.edit_name(), prepared));
                if old_size != self.size() {
                    self.view.reset();
                    self.draw.reset_geometry();
                }
                if !painted {
                    self.crop.sel = None;
                }
                if let Some(next) = self.queued.pop_front() {
                    self.apply(next);
                }
            }
        }
        events
    }

    fn edit_name(&self) -> PathBuf {
        let mut name = self.path.clone().into_os_string();
        name.push("#edit");
        name.into()
    }

    /// Runs `work` on a thread and prepares the textures of its result there too.
    fn spawn(
        &self,
        work: impl FnOnce() -> (Arc<Pixels>, Option<Op>, usize) + Send + 'static,
    ) -> Receiver<JobDone> {
        let (tx, rx) = channel();
        let format = self.format;
        std::thread::spawn(move || {
            let (pixels, op, step) = work();
            let start = std::time::Instant::now();
            let prepared = prepare(&pixels, format);
            log::info!(
                "edit textures prepared in {:.0} ms",
                start.elapsed().as_secs_f64() * 1000.0
            );
            let _ = tx.send(JobDone::Step {
                op,
                step,
                pixels,
                prepared,
            });
            crate::wake::wake();
        });
        rx
    }

    /// Applies a new operation (in the background). While a job runs or a save is on, a
    /// drawing step waits in a queue (if the job keeps the image size, else it would land
    /// on a different image); other commands are ignored (their buttons are disabled).
    pub fn try_apply(&mut self, op: Op) -> bool {
        if self.busy() {
            if op.is_paint() && self.keeps_size() {
                self.queued.push_back(op);
                return true;
            }
            return false;
        }
        let Some(h) = &self.history else {
            return false;
        };
        let step = h.pos() + 1;
        let replay = h.replay_to(h.pos());
        match &op {
            Op::Paint(p) => log::info!("edit: {}", p.name_key()),
            other => log::info!("edit: {other:?}"),
        }
        let job_op = op.clone();
        let rx = self.spawn(move || {
            let start = std::time::Instant::now();
            let base = replay.run();
            let next = replay.then(&base, &op);
            log::info!(
                "edit step in {:.0} ms",
                start.elapsed().as_secs_f64() * 1000.0
            );
            (Arc::new(next), Some(op), step)
        });
        self.job = Job::Step { op: job_op, rx };
        true
    }

    /// `try_apply` when the caller does not care whether the step was taken (buttons are
    /// disabled while busy anyway).
    pub fn apply(&mut self, op: Op) {
        self.try_apply(op);
    }

    /// Drawing steps not yet in the image (running or queued), for the preview.
    pub fn pending(&self) -> impl Iterator<Item = &Op> {
        let running = match &self.job {
            Job::Step { op, .. } => Some(op),
            _ => None,
        };
        running.into_iter().chain(&self.queued)
    }

    pub fn undo(&mut self) {
        if let Some(step) = self.history.as_ref().and_then(|h| h.pos().checked_sub(1)) {
            self.go_to(step);
        }
    }

    pub fn redo(&mut self) {
        if let Some(h) = &self.history
            && h.can_redo()
        {
            self.go_to(h.pos() + 1);
        }
    }

    fn go_to(&mut self, step: usize) {
        if self.busy() {
            return;
        }
        let Some(h) = &self.history else { return };
        let replay = h.replay_to(step);
        let rx = self.spawn(move || (replay.run(), None, step));
        self.job = Job::Jump { to: step, rx };
    }

    /// The edit steps as one lossless JPEG turn and crop, if possible.
    pub fn plan(&self) -> Option<save::Plan> {
        self.original.as_ref()?;
        let h = self.history.as_ref()?;
        save::fold(h.applied(), h.original_size())
    }

    /// The grid the crop snaps to for a lossless JPEG crop (None: free cropping).
    pub fn crop_grid(&mut self, wanted: bool) -> Option<Grid> {
        let pos = self.history.as_ref()?.pos();
        if let Some((p, w, g)) = self.grid_cache
            && p == pos
            && w == wanted
        {
            return g;
        }
        let g = wanted.then(|| self.compute_grid()).flatten();
        self.grid_cache = Some((pos, wanted, g));
        g
    }

    fn compute_grid(&self) -> Option<Grid> {
        let plan = self.plan()?;
        let g = lossless::grid(self.original.as_ref()?, plan.turn)?;
        match plan.crop {
            None => Some(Grid {
                origin: g.origin,
                step: g.step,
            }),
            // Earlier crops were on the grid: it continues from the current corner.
            Some(c) if g.aligned(&c) => Some(Grid {
                origin: [0, 0],
                step: g.step,
            }),
            Some(_) => None,
        }
    }
}

impl History {
    /// Size of the image as opened.
    pub fn original_size(&self) -> [usize; 2] {
        self.replay_to(0).base.size()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::paint::{PaintOp, Style};
    use std::sync::mpsc::Sender;
    use std::time::{Duration, Instant};

    fn paint() -> Op {
        Op::Paint(Arc::new(PaintOp::Brush {
            points: vec![[1.0, 1.0], [8.0, 8.0]],
            style: Style {
                color: [255, 0, 0],
                opacity: 1.0,
                width: 3.0,
                fill: false,
            },
        }))
    }

    /// Polls until the editor is idle again (the real background threads).
    fn settle(ed: &mut Editor, ctx: &egui::Context) -> Vec<Event> {
        let mut events = Vec::new();
        let start = Instant::now();
        while ed.busy() {
            events.extend(ed.poll(ctx));
            assert!(start.elapsed() < Duration::from_secs(20), "editor stuck");
            std::thread::sleep(Duration::from_millis(2));
        }
        events
    }

    /// An opened editor on a small non-square PNG (20 x 10).
    fn opened(name: &str) -> (Editor, egui::Context) {
        let dir = crate::files::tests::test_dir(name);
        let file = dir.join("a.png");
        image::RgbaImage::from_fn(20, 10, |x, y| {
            image::Rgba([x as u8 * 9, y as u8 * 20, 5, 255])
        })
        .save(&file)
        .unwrap();
        let ctx = egui::Context::default();
        let mut ed = Editor::open(file, None, 64 << 20);
        settle(&mut ed, &ctx);
        assert!(ed.ready() && !ed.dirty());
        (ed, ctx)
    }

    /// A job whose result the test controls (the sender stays with the test).
    fn fake_step(ed: &mut Editor, op: Op) -> Sender<JobDone> {
        let (tx, rx) = channel();
        ed.job = Job::Step { op, rx };
        tx
    }

    #[test]
    fn running_and_queued_steps_count_as_unsaved() {
        let (mut ed, _ctx) = opened("editor-dirty");
        let _tx = fake_step(&mut ed, paint());
        assert!(ed.dirty(), "a running step is unsaved work");
        ed.job = Job::Idle;
        assert!(!ed.dirty());
        ed.queued.push_back(paint());
        assert!(ed.dirty(), "a waiting step is unsaved work");
    }

    #[test]
    fn a_save_marks_the_saved_step_not_the_current_one() {
        let (mut ed, ctx) = opened("editor-save-step");
        ed.apply(Op::Effect(Arc::new(effects::Effect::Negative)));
        settle(&mut ed, &ctx);
        let (pixels, step) = ed.begin_save().unwrap();
        assert_eq!((step, pixels.width), (1, 20));
        assert!(ed.busy() && ed.begin_save().is_none(), "one save at a time");
        // Drawing while the save runs waits; the other steps are ignored.
        ed.apply(paint());
        ed.apply(Op::Turn(Orientation::Rotate90));
        assert_eq!(ed.pending().count(), 1);
        ed.finish_save(true);
        settle(&mut ed, &ctx);
        let h = ed.history().unwrap();
        assert_eq!(h.pos(), 2, "the queued stroke was applied after the save");
        assert!(ed.dirty(), "the stroke is not in the saved file");
        assert!(!h.dirty_at(1), "step 1 is what was saved");
    }

    #[test]
    fn a_failed_save_leaves_the_changes_unsaved_and_the_queue_runs() {
        let (mut ed, ctx) = opened("editor-save-fail");
        ed.apply(Op::Effect(Arc::new(effects::Effect::Negative)));
        settle(&mut ed, &ctx);
        ed.begin_save().unwrap();
        ed.apply(paint());
        ed.finish_save(false);
        settle(&mut ed, &ctx);
        assert!(ed.dirty());
        assert_eq!(ed.history().unwrap().pos(), 2);
    }

    #[test]
    fn nothing_is_saved_while_a_step_runs() {
        let (mut ed, _ctx) = opened("editor-save-busy");
        let _tx = fake_step(&mut ed, Op::Turn(Orientation::Rotate90));
        assert!(ed.begin_save().is_none());
    }

    #[test]
    fn drawing_waits_only_for_jobs_that_keep_the_size() {
        let (mut ed, _ctx) = opened("editor-keep-size");
        // A paint job: the next stroke waits, drawing input stays on.
        let _a = fake_step(&mut ed, paint());
        assert!(ed.accepts_drawing());
        ed.apply(paint());
        assert_eq!(ed.queued.len(), 1);
        ed.queued.clear();
        // A turn changes the size: strokes are refused, drawing input is off.
        let _b = fake_step(&mut ed, Op::Turn(Orientation::Rotate90));
        assert!(!ed.accepts_drawing());
        ed.apply(paint());
        assert!(
            ed.queued.is_empty(),
            "a stroke for the old geometry is dropped"
        );
        // Undo / redo may change the size too.
        let (tx, rx) = channel::<JobDone>();
        ed.job = Job::Jump { to: 0, rx };
        assert!(!ed.accepts_drawing());
        ed.apply(paint());
        assert!(ed.queued.is_empty());
        drop(tx);
    }

    #[test]
    fn a_dead_worker_frees_the_editor() {
        let (mut ed, ctx) = opened("editor-dead");
        let tx = fake_step(&mut ed, paint());
        ed.queued.push_back(paint());
        drop(tx);
        let events = ed.poll(&ctx);
        assert!(matches!(events.as_slice(), [Event::StepFailed]));
        assert!(!ed.busy() && ed.queued.is_empty());
        // The editor works again.
        ed.apply(paint());
        settle(&mut ed, &ctx);
        assert_eq!(ed.history().unwrap().pos(), 1);
        // A worker that dies while opening reports the open failure.
        let (tx, rx) = channel::<JobDone>();
        ed.job = Job::Opening(rx);
        drop(tx);
        assert!(matches!(ed.poll(&ctx).as_slice(), [Event::OpenFailed(_)]));
        assert!(!ed.busy());
    }

    #[test]
    fn a_new_geometry_resets_the_clone_source_and_the_text_draft() {
        let (mut ed, ctx) = opened("editor-geometry");
        ed.draw.text = Some(draw_tool::TextDraft::new([3.0, 4.0], "hi"));
        ed.draw.set_clone_source([2.0, 2.0]);
        assert!(ed.draw.has_clone_source());
        ed.apply(Op::Turn(Orientation::Rotate90));
        settle(&mut ed, &ctx);
        assert_eq!(ed.size(), Some([10, 20]));
        assert!(!ed.draw.has_clone_source());
        assert!(ed.draw.text.is_none());
    }
}
