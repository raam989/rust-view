//! Multi-step undo: the list of operations and some stored in-between images.
//!
//! Every state can be recomputed from the original by replaying the operations. Some
//! results are kept ("snapshots") so that undo / redo is instant; when they use more
//! memory than the budget, the ones farthest from the current step are dropped first.

use std::sync::{Arc, Mutex};

use super::ops::Op;
use super::pixels::Pixels;

/// The last image "before painting" (for the eraser), with the steps it was made from.
type BaseCache = Arc<Mutex<Option<(Vec<Op>, Arc<Pixels>)>>>;

pub struct History {
    original: Arc<Pixels>,
    ops: Vec<Op>,
    /// Number of operations applied now (0 = original).
    pos: usize,
    /// Stored results: (step, image). Step 0 is `original`, never here.
    snapshots: Vec<(usize, Arc<Pixels>)>,
    budget: usize,
    /// The step that was last saved (0 = the file as opened). None: no longer reachable.
    saved: Option<usize>,
    base_cache: BaseCache,
}

/// What must be computed to get a step: start from `base` and apply `ops`.
pub struct Replay {
    pub base: Arc<Pixels>,
    pub ops: Vec<Op>,
    /// The steps before `ops` (the eraser needs every earlier step).
    prior: Vec<Op>,
    original: Arc<Pixels>,
    base_cache: BaseCache,
}

impl Replay {
    pub fn run(&self) -> Arc<Pixels> {
        let mut image = Arc::clone(&self.base);
        for i in 0..self.ops.len() {
            image = Arc::new(self.apply_at(&image, &self.ops[i], i));
        }
        image
    }

    /// Applies one more step after the replayed ones (a new operation).
    pub fn then(&self, image: &Pixels, op: &Op) -> Pixels {
        self.apply_at(image, op, self.ops.len())
    }

    /// Applies `op`, which comes after `prior` and the first `i` of `ops`.
    fn apply_at(&self, image: &Pixels, op: &Op, i: usize) -> Pixels {
        let before = || {
            let steps: Vec<Op> = self
                .prior
                .iter()
                .chain(&self.ops[..i])
                .filter(|o| !o.is_paint())
                .cloned()
                .collect();
            Some(before_painting(&self.original, steps, &self.base_cache))
        };
        op.apply_with(image, &before)
    }
}

/// The original with only the non-painting `steps`: what the eraser brings back. The last
/// result is kept, so a series of eraser strokes computes it once.
fn before_painting(original: &Arc<Pixels>, steps: Vec<Op>, cache: &BaseCache) -> Arc<Pixels> {
    let mut cached = cache.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((key, image)) = cached.as_ref()
        && *key == steps
    {
        return Arc::clone(image);
    }
    let mut image = Arc::clone(original);
    for op in &steps {
        image = Arc::new(op.apply(&image));
    }
    *cached = Some((steps, Arc::clone(&image)));
    image
}

impl History {
    pub fn new(original: Pixels, budget: usize) -> Self {
        Self {
            original: Arc::new(original),
            ops: Vec::new(),
            pos: 0,
            snapshots: Vec::new(),
            budget,
            saved: Some(0),
            base_cache: BaseCache::default(),
        }
    }

    /// No step of this image is in any file yet (a pasted picture): it counts as changed,
    /// also after undoing everything, until a save.
    pub fn mark_never_saved(&mut self) {
        self.saved = None;
    }

    pub fn pos(&self) -> usize {
        self.pos
    }

    /// The operations up to the current step.
    pub fn applied(&self) -> &[Op] {
        &self.ops[..self.pos]
    }

    pub fn can_undo(&self) -> bool {
        self.pos > 0
    }

    pub fn can_redo(&self) -> bool {
        self.pos < self.ops.len()
    }

    /// The operation the next undo takes back / the next redo does again.
    pub fn undo_op(&self) -> Option<&Op> {
        self.pos.checked_sub(1).map(|i| &self.ops[i])
    }
    pub fn redo_op(&self) -> Option<&Op> {
        self.ops.get(self.pos)
    }

    /// Changed since the last save (or since opening).
    pub fn dirty(&self) -> bool {
        self.saved != Some(self.pos)
    }

    /// Would the state at `step` count as changed (for a step still being computed)?
    pub fn dirty_at(&self, step: usize) -> bool {
        self.saved != Some(step)
    }

    /// `step` is what the file holds now. Not the current position: the image may have
    /// moved on while the save ran.
    pub fn mark_saved_at(&mut self, step: usize) {
        debug_assert!(step <= self.ops.len());
        self.saved = Some(step);
    }

    pub fn set_budget(&mut self, bytes: usize) {
        self.budget = bytes;
        self.evict();
    }

    /// The image at step `step`, if stored.
    fn stored(&self, step: usize) -> Option<Arc<Pixels>> {
        if step == 0 {
            return Some(Arc::clone(&self.original));
        }
        self.snapshots
            .iter()
            .find(|(s, _)| *s == step)
            .map(|(_, p)| Arc::clone(p))
    }

    /// The image now, if stored (it normally is).
    pub fn current(&self) -> Option<Arc<Pixels>> {
        self.stored(self.pos)
    }

    /// How to compute step `step` from the nearest stored image before it.
    pub fn replay_to(&self, step: usize) -> Replay {
        let base_step = (0..=step)
            .rev()
            .find(|&s| s == 0 || self.snapshots.iter().any(|(t, _)| *t == s))
            .unwrap_or(0);
        Replay {
            base: self
                .stored(base_step)
                .unwrap_or_else(|| Arc::clone(&self.original)),
            ops: self.ops[base_step..step].to_vec(),
            prior: self.ops[..base_step].to_vec(),
            original: Arc::clone(&self.original),
            base_cache: Arc::clone(&self.base_cache),
        }
    }

    /// A new operation after the current step (`result` is its image). Steps that could
    /// be redone are dropped.
    pub fn push(&mut self, op: Op, result: Arc<Pixels>) {
        self.ops.truncate(self.pos);
        self.snapshots.retain(|(s, _)| *s <= self.pos);
        if self.saved.is_some_and(|s| s > self.pos) {
            self.saved = None;
        }
        self.ops.push(op);
        self.pos += 1;
        self.snapshots.push((self.pos, result));
        self.evict();
    }

    /// Moves to `step` (undo / redo), with its computed image.
    pub fn go_to(&mut self, step: usize, image: Arc<Pixels>) {
        debug_assert!(step <= self.ops.len());
        self.pos = step;
        if step > 0 && self.stored(step).is_none() {
            self.snapshots.push((step, image));
        }
        self.evict();
    }

    /// Bytes used by the stored images (the original included; the eraser's base not).
    pub fn memory(&self) -> usize {
        self.original.bytes() + self.snapshots.iter().map(|(_, p)| p.bytes()).sum::<usize>()
    }

    /// Drops snapshots, farthest from the current step first, until within the budget.
    /// The current step is always kept.
    fn evict(&mut self) {
        while self.memory() > self.budget {
            let pos = self.pos;
            let farthest = self
                .snapshots
                .iter()
                .enumerate()
                .filter(|(_, (s, _))| *s != pos)
                .max_by_key(|(_, (s, _))| s.abs_diff(pos))
                .map(|(i, _)| i);
            match farthest {
                Some(i) => {
                    self.snapshots.remove(i);
                }
                None => break,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decode::Orientation;
    use crate::editor::pixels::tests::numbered;

    fn step(h: &mut History, op: Op) {
        let next = op.apply(&h.current().unwrap());
        h.push(op, Arc::new(next));
    }

    #[test]
    fn undo_redo_and_dirty() {
        let mut h = History::new(numbered(4, 3), usize::MAX);
        assert!(!h.dirty() && !h.can_undo());
        step(&mut h, Op::Turn(Orientation::Rotate90));
        step(&mut h, Op::Turn(Orientation::FlipH));
        assert!(h.dirty());
        let img = h.replay_to(1).run();
        h.go_to(1, img);
        assert_eq!(h.current().unwrap().size(), [3, 4]);
        assert!(h.can_redo());
        h.mark_saved_at(h.pos());
        assert!(!h.dirty());
        // A new step after an undo drops the redo branch.
        step(&mut h, Op::Turn(Orientation::Rotate90));
        assert!(!h.can_redo());
        assert!(h.dirty());
        let img = h.replay_to(0).run();
        h.go_to(0, img);
        assert_eq!(*h.current().unwrap(), numbered(4, 3));
    }

    #[test]
    fn budget_drops_far_snapshots_but_replay_still_works() {
        let original = numbered(10, 10); // 400 bytes
        let mut h = History::new(original.clone(), 1000); // original + 1 snapshot
        for _ in 0..4 {
            step(&mut h, Op::Turn(Orientation::Rotate90));
        }
        assert!(h.memory() <= 1000);
        assert!(h.current().is_some());
        // Step 2 is no longer stored: it is computed from the original.
        let replay = h.replay_to(2);
        assert_eq!(replay.ops.len(), 2);
        let two = replay.run();
        assert_eq!(*two, original.turn(Orientation::Rotate180));
    }

    #[test]
    fn saving_then_undoing_past_it_and_branching_loses_the_saved_state() {
        let mut h = History::new(numbered(2, 2), usize::MAX);
        step(&mut h, Op::Turn(Orientation::FlipH));
        h.mark_saved_at(h.pos());
        let img = h.replay_to(0).run();
        h.go_to(0, img);
        assert!(h.dirty());
        step(&mut h, Op::Turn(Orientation::FlipV));
        assert!(h.dirty());
        let img = h.replay_to(0).run();
        h.go_to(0, img);
        assert!(h.dirty(), "the saved step was replaced");
    }

    #[test]
    fn eraser_brings_back_the_cropped_image_without_painting() {
        use crate::editor::paint::{PaintOp, Style};
        use crate::editor::pixels::PxRect;
        let original = numbered(40, 20);
        let mut h = History::new(original.clone(), usize::MAX);
        let paint = |op| Op::Paint(Arc::new(op));
        let style = Style {
            color: [255, 0, 0],
            opacity: 1.0,
            width: 30.0,
            fill: false,
        };
        let crop = PxRect {
            x: 5,
            y: 2,
            w: 30,
            h: 16,
        };
        let ops = [
            paint(PaintOp::Brush {
                points: vec![[0.0, 10.0], [40.0, 10.0]],
                style,
            }),
            Op::Crop(crop),
            paint(PaintOp::Erase {
                points: vec![[0.0, 8.0], [30.0, 8.0]],
                width: 40.0,
            }),
        ];
        for op in ops {
            let replay = h.replay_to(h.pos());
            let base = replay.run();
            let next = replay.then(&base, &op);
            h.push(op, Arc::new(next));
        }
        assert_eq!(*h.current().unwrap(), original.crop(crop));
        // Replaying from the original (no snapshots) gives the same.
        let again = h.replay_to(0);
        assert!(again.ops.is_empty());
        let mut h2 = History::new(original.clone(), 0);
        for op in h.applied().to_vec() {
            let replay = h2.replay_to(h2.pos());
            let base = replay.run();
            let next = replay.then(&base, &op);
            h2.push(op, Arc::new(next));
        }
        let full = h2.replay_to(3).run();
        assert_eq!(*full, original.crop(crop));
    }
}
