//! Reads the marks of a folder on one background thread.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering::SeqCst};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use super::Mark;

/// Results are sent together: at most this many, or this often.
const BATCH: usize = 200;
const BATCH_AFTER: Duration = Duration::from_millis(100);

/// Reads the mark of a file; the flag: whether the listing saw a `.xmp` (`None`: unknown).
pub type Read = Box<dyn Fn(&Path, Option<bool>) -> Option<Mark> + Send>;

/// The answer for one file.
#[derive(Debug)]
pub struct Answer {
    pub path: PathBuf,
    pub mark: Option<Mark>,
    /// The store's clock when the reading began.
    pub started: u64,
    generation: u64,
}

#[derive(Default)]
struct Queue {
    order: VecDeque<PathBuf>,
    /// The files still to read; `order` may name one twice (moved to the front).
    wanted: HashMap<PathBuf, Option<bool>>,
    generation: u64,
    closed: bool,
}

type Shared = Arc<(Mutex<Queue>, Condvar)>;

fn lock(shared: &Shared) -> MutexGuard<'_, Queue> {
    shared.0.lock().unwrap_or_else(PoisonError::into_inner)
}

pub struct Reader {
    shared: Shared,
    rx: Receiver<Vec<Answer>>,
    /// Taken when the thread is started, with the first file to read.
    start: Option<(Read, Arc<AtomicU64>, Sender<Vec<Answer>>)>,
    thread: Option<JoinHandle<()>>,
}

impl Reader {
    pub fn new(read: Read, clock: Arc<AtomicU64>) -> Self {
        let (tx, rx) = channel();
        Self {
            shared: Arc::default(),
            rx,
            start: Some((read, clock, tx)),
            thread: None,
        }
    }

    /// Another folder: the old files are not read any more, their answers are dropped.
    pub fn new_folder(&mut self) {
        let mut q = lock(&self.shared);
        q.generation += 1;
        q.order.clear();
        q.wanted.clear();
    }

    /// The files to read, in order (replaces what was still waiting).
    pub fn set_queue(&mut self, files: Vec<(PathBuf, Option<bool>)>) {
        {
            let mut q = lock(&self.shared);
            q.order = files.iter().map(|(p, _)| p.clone()).collect();
            q.wanted = files.into_iter().collect();
        }
        self.wake();
    }

    /// Moves these waiting files to the front, keeping their order.
    pub fn first(&mut self, files: &[PathBuf]) {
        let mut q = lock(&self.shared);
        for path in files.iter().rev() {
            if q.wanted.contains_key(path) {
                q.order.push_front(path.clone());
            }
        }
    }

    fn wake(&mut self) {
        if let Some((read, clock, tx)) = self.start.take() {
            let shared = Arc::clone(&self.shared);
            self.thread = Some(std::thread::spawn(move || run(&shared, &read, &clock, &tx)));
        }
        self.shared.1.notify_all();
    }

    /// The answers that arrived, for the current folder only.
    pub fn poll(&mut self) -> Vec<Answer> {
        let generation = lock(&self.shared).generation;
        self.rx
            .try_iter()
            .flatten()
            .filter(|a| a.generation == generation)
            .collect()
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        lock(&self.shared).closed = true;
        self.shared.1.notify_all();
    }
}

fn run(shared: &Shared, read: &Read, clock: &AtomicU64, tx: &Sender<Vec<Answer>>) {
    let mut batch = Vec::new();
    let mut sent = Instant::now();
    loop {
        let next = {
            let mut q = lock(shared);
            loop {
                if q.closed {
                    return;
                }
                if let Some(path) = q.order.pop_front() {
                    if let Some(hint) = q.wanted.remove(&path) {
                        break Some((path, hint, q.generation));
                    }
                } else if batch.is_empty() {
                    q = shared.1.wait(q).unwrap_or_else(PoisonError::into_inner);
                    sent = Instant::now();
                } else {
                    break None;
                }
            }
        };
        let done = next.is_none();
        if let Some((path, hint, generation)) = next {
            let started = clock.load(SeqCst);
            let mark = read(&path, hint);
            batch.push(Answer {
                path,
                mark,
                started,
                generation,
            });
        }
        if done || batch.len() >= BATCH || sent.elapsed() >= BATCH_AFTER {
            if tx.send(std::mem::take(&mut batch)).is_err() {
                return;
            }
            crate::wake::wake();
            sent = Instant::now();
        }
    }
}
