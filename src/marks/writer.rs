//! Writes marks, and takes them back, on one background thread.

use std::collections::{HashMap, HashSet, VecDeque};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, UNIX_EPOCH};

use super::{Mark, Stamp, stamp};
use crate::files::marks::{self, MarkChange, MarkRestore};

/// The window is woken at most this often while a long request is written.
const WAKE_EVERY: Duration = Duration::from_millis(100);
/// Stamps kept per file, see `Writer::carried`.
const CHAIN: usize = 8;

/// What the writer does to the disk (tests put a slow or failing one here).
pub trait Disk: Send {
    fn set(&self, path: &Path, mark: Option<Mark>, in_file: bool) -> Result<MarkChange, String>;
    fn read(&self, path: &Path) -> Option<Mark>;
    fn undo(&self, restore: &MarkRestore) -> Result<(), String>;
    /// `path` was written: its stamp went from `before` to `after`.
    fn written(&self, _path: &Path, _before: Stamp, _after: Stamp) {}
}

/// The real files, and the thumbnail cache that follows them.
pub struct RealDisk {
    pub thumbs: Option<PathBuf>,
}

fn size_and_time(stamp: Stamp) -> (u64, u128) {
    let nanos = stamp
        .0
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());
    (stamp.1, nanos)
}

impl Disk for RealDisk {
    fn set(&self, path: &Path, mark: Option<Mark>, in_file: bool) -> Result<MarkChange, String> {
        marks::set_mark(path, mark, in_file)
    }

    fn read(&self, path: &Path) -> Option<Mark> {
        marks::read_mark(path)
    }

    fn undo(&self, restore: &MarkRestore) -> Result<(), String> {
        restore.undo()
    }

    fn written(&self, path: &Path, before: Stamp, after: Stamp) {
        if let Some(root) = &self.thumbs {
            crate::grid::store::rekey_in(root, path, size_and_time(before), size_and_time(after));
        }
    }
}

enum Job {
    Set {
        path: PathBuf,
        request: u64,
        mark: Option<Mark>,
    },
    Undo(MarkRestore),
}

/// One request of the user: marking one or many files, or taking that back.
struct Unit {
    jobs: VecDeque<Job>,
    in_file: bool,
    result: Summary,
}

/// How a unit ended.
#[derive(Debug, Default)]
pub struct Summary {
    pub undo: bool,
    /// Marking: the mark asked for, and for how many files.
    pub mark: Option<Mark>,
    pub requested: usize,
    /// Marking: what takes the changed files back.
    pub restores: Vec<MarkRestore>,
    /// Undo: what could not be taken back.
    pub not_restored: Vec<MarkRestore>,
    /// Files changed on disk.
    pub changed: usize,
    pub failed: usize,
    pub first_error: Option<String>,
}

#[derive(Debug)]
pub enum Report {
    /// One file is done (written, unchanged or failed); `disk` is its mark now.
    File {
        path: PathBuf,
        request: u64,
        disk: Option<Mark>,
    },
    Unit(Summary),
}

#[derive(Default)]
struct Queue {
    units: VecDeque<Unit>,
    closed: bool,
}

/// The stamps our own writes left on a file, oldest first.
#[derive(Default)]
struct Chain {
    stamps: Vec<Stamp>,
    writing: bool,
}

#[derive(Default)]
struct Shared {
    queue: Mutex<Queue>,
    more: Condvar,
    own: Mutex<HashMap<PathBuf, Chain>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub struct Writer {
    shared: Arc<Shared>,
    rx: Receiver<Report>,
    start: Option<(Box<dyn Disk>, Sender<Report>)>,
    thread: Option<JoinHandle<()>>,
}

impl Writer {
    pub fn new(disk: Box<dyn Disk>) -> Self {
        let (tx, rx) = channel();
        Self {
            shared: Arc::default(),
            rx,
            start: Some((disk, tx)),
            thread: None,
        }
    }

    /// Marks files as one request. A file that waits from an earlier request and was not
    /// started yet is written only once, with the newer mark.
    pub fn set(&mut self, files: Vec<(PathBuf, u64)>, mark: Option<Mark>, in_file: bool) {
        let new: HashSet<&Path> = files.iter().map(|(p, _)| p.as_path()).collect();
        {
            let mut q = lock(&self.shared.queue);
            for unit in &mut q.units {
                unit.jobs.retain(|job| match job {
                    Job::Set { path, .. } => !new.contains(path.as_path()),
                    Job::Undo(_) => true,
                });
            }
        }
        let jobs = files
            .into_iter()
            .map(|(path, request)| Job::Set {
                path,
                request,
                mark,
            })
            .collect::<VecDeque<_>>();
        let result = Summary {
            mark,
            requested: jobs.len(),
            ..Summary::default()
        };
        self.push(jobs, in_file, result);
    }

    /// Takes marks back.
    pub fn undo(&mut self, restores: Vec<MarkRestore>) {
        let result = Summary {
            undo: true,
            ..Summary::default()
        };
        self.push(restores.into_iter().map(Job::Undo).collect(), false, result);
    }

    fn push(&mut self, jobs: VecDeque<Job>, in_file: bool, result: Summary) {
        lock(&self.shared.queue).units.push_back(Unit {
            jobs,
            in_file,
            result,
        });
        if let Some((disk, tx)) = self.start.take() {
            let shared = Arc::clone(&self.shared);
            self.thread = Some(std::thread::spawn(move || run(&shared, disk.as_ref(), &tx)));
        }
        self.shared.more.notify_all();
    }

    pub fn poll(&mut self) -> Vec<Report> {
        self.rx.try_iter().collect()
    }

    /// Whether a change of `path`, which now has the stamp `current`, is our own write.
    pub fn is_own(&self, path: &Path, current: Option<Stamp>) -> bool {
        lock(&self.shared.own)
            .get(path)
            .is_some_and(|c| c.writing || current.is_some() && c.stamps.last() == current.as_ref())
    }

    /// Whether `path` is being written right now.
    pub fn writing(&self, path: &Path) -> bool {
        lock(&self.shared.own).get(path).is_some_and(|c| c.writing)
    }

    /// If only our writes happened to `path` since it had the stamp `from`: the stamp it
    /// has now. `None`: something else changed it (or nothing is known).
    pub fn carried(&self, path: &Path, from: Stamp) -> Option<Stamp> {
        let own = lock(&self.shared.own);
        let chain = own.get(path)?;
        let last = *chain.stamps.last()?;
        (!chain.writing && chain.stamps.contains(&from) && stamp(path) == Some(last))
            .then_some(last)
    }

    /// The app changed the file in another way: forget what our writes left.
    pub fn forget(&self, path: &Path) {
        lock(&self.shared.own).remove(path);
    }

    /// Writes everything that waits and ends the thread (the app is quitting).
    pub fn finish(&mut self) {
        lock(&self.shared.queue).closed = true;
        self.shared.more.notify_all();
        if let Some(thread) = self.thread.take()
            && thread.join().is_err()
        {
            log::error!("the mark writer thread died");
        }
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        self.finish();
    }
}

fn run(shared: &Shared, disk: &dyn Disk, tx: &Sender<Report>) {
    let mut woken = Instant::now();
    loop {
        let (job, in_file) = {
            let mut q = lock(&shared.queue);
            loop {
                if let Some(unit) = q.units.front_mut() {
                    if let Some(job) = unit.jobs.pop_front() {
                        break (job, unit.in_file);
                    }
                    if let Some(unit) = q.units.pop_front() {
                        let _ = tx.send(Report::Unit(unit.result));
                        crate::wake::wake();
                    }
                } else if q.closed {
                    return;
                } else {
                    q = shared.more.wait(q).unwrap_or_else(PoisonError::into_inner);
                }
            }
        };
        do_job(shared, disk, tx, job, in_file);
        if woken.elapsed() >= WAKE_EVERY {
            woken = Instant::now();
            crate::wake::wake();
        }
    }
}

/// Runs one write and records the stamps around it.
fn tracked<T>(shared: &Shared, disk: &dyn Disk, path: &Path, write: impl FnOnce() -> T) -> T {
    let before = stamp(path);
    lock(&shared.own)
        .entry(path.to_path_buf())
        .or_default()
        .writing = true;
    let result = write();
    let after = stamp(path);
    if let (Some(before), Some(after)) = (before, after) {
        disk.written(path, before, after);
    }
    let mut own = lock(&shared.own);
    let chain = own.entry(path.to_path_buf()).or_default();
    chain.writing = false;
    if chain.stamps.last() != before.as_ref() {
        chain.stamps.clear();
        chain.stamps.extend(before);
    }
    chain.stamps.extend(after);
    let extra = chain.stamps.len().saturating_sub(CHAIN);
    chain.stamps.drain(..extra);
    result
}

fn do_job(shared: &Shared, disk: &dyn Disk, tx: &Sender<Report>, job: Job, in_file: bool) {
    let (path, request) = match &job {
        Job::Set { path, request, .. } => (path.clone(), *request),
        Job::Undo(restore) => (restore.path.clone(), 0),
    };
    let result = catch_unwind(AssertUnwindSafe(|| {
        tracked(shared, disk, &path, || match &job {
            Job::Set { mark, .. } => disk.set(&path, *mark, in_file).map(|c| (c, *mark)),
            Job::Undo(restore) => disk
                .undo(restore)
                .map(|()| (MarkChange::Unchanged, disk.read(&path))),
        })
    }))
    .unwrap_or_else(|_| Err("internal error".into()));
    let failed = result.is_err();
    let on_disk = match &result {
        Ok((_, mark)) => *mark,
        Err(e) => {
            log::warn!("mark of {} not written: {e}", path.display());
            disk.read(&path)
        }
    };
    {
        let mut q = lock(&shared.queue);
        // The unit of the job in hand stays at the front until its jobs run out.
        if let Some(unit) = q.units.front_mut() {
            let sum = &mut unit.result;
            match (result, job) {
                (Ok((change, _)), Job::Set { .. }) => {
                    if let MarkChange::Changed(restore) = change {
                        sum.changed += 1;
                        sum.restores.push(restore);
                    }
                }
                (Ok(_), Job::Undo(_)) => sum.changed += 1,
                (Err(e), job) => {
                    sum.failed += 1;
                    sum.first_error.get_or_insert(e);
                    if let Job::Undo(restore) = job {
                        sum.not_restored.push(restore);
                    }
                }
            }
        }
    }
    log::debug!("mark written: {} (failed: {failed})", path.display());
    let _ = tx.send(Report::File {
        path,
        request,
        disk: on_disk,
    });
}
