//! The thumbnail generator threads. Separate from the viewer's loader, so paging in the
//! viewer never waits for thumbnails.

use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Instant;

use super::generate::{self, Source, Thumb};
use super::queue::{Job, JobQueue};
use super::store::{self, DiskCache};

/// A finished job.
pub struct Done {
    pub job: Job,
    /// None: the file could not be decoded (an error tile is shown).
    pub thumb: Option<Thumb>,
    pub source: Source,
}

struct Shared {
    queue: Mutex<JobQueue>,
    wake: Condvar,
}

pub struct Pool {
    shared: Arc<Shared>,
    disk: Arc<DiskCache>,
    rx: Mutex<Receiver<Done>>,
}

/// Half the cores, at least two.
fn thread_count() -> usize {
    let cores = std::thread::available_parallelism().map_or(2, |n| n.get());
    (cores / 2).max(2)
}

impl Pool {
    /// Starts the threads. Called when the grid is first opened, never at app start.
    pub fn new(budget_mb: u32) -> Option<Self> {
        Self::in_dir(store::default_root()?, budget_mb)
    }

    /// `new` with the disk cache in `root` (tests keep away from the user's).
    pub fn in_dir(root: std::path::PathBuf, budget_mb: u32) -> Option<Self> {
        let disk = DiskCache::new(root, u64::from(budget_mb) * 1024 * 1024);
        let shared = Arc::new(Shared {
            queue: Mutex::new(JobQueue::default()),
            wake: Condvar::new(),
        });
        let (tx, rx) = channel();
        let n = thread_count();
        for i in 0..n {
            let shared = Arc::clone(&shared);
            let disk = Arc::clone(&disk);
            let tx = tx.clone();
            std::thread::Builder::new()
                .name(format!("thumb-{i}"))
                .spawn(move || worker(&shared, &disk, &tx))
                .ok()?;
        }
        log::info!("thumbnail pool: {n} threads");
        Some(Self {
            shared,
            disk,
            rx: Mutex::new(rx),
        })
    }

    pub fn set_budget_mb(&self, mb: u32) {
        self.disk.set_budget(u64::from(mb) * 1024 * 1024);
    }

    /// The wish list, most important first: it replaces what was waiting.
    pub fn set_wanted(&self, jobs: Vec<Job>) {
        let mut q = self.shared.queue.lock().unwrap_or_else(|e| e.into_inner());
        q.replace(jobs);
        self.shared.wake.notify_all();
    }

    /// Finished results since the last call.
    pub fn poll(&self) -> Vec<Done> {
        let rx = self.rx.lock().unwrap_or_else(|e| e.into_inner());
        // The queue lock is held while draining: a worker finishing right now is either
        // fully visible (result + "uncollected" mark) or not at all.
        let mut q = self.shared.queue.lock().unwrap_or_else(|e| e.into_inner());
        let done: Vec<Done> = rx.try_iter().collect();
        for d in &done {
            q.collected(&d.job);
        }
        done
    }
}

fn worker(shared: &Shared, disk: &Arc<DiskCache>, tx: &Sender<Done>) {
    loop {
        let job = {
            let mut q = shared.queue.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if let Some(job) = q.next() {
                    break job;
                }
                q = shared.wake.wait(q).unwrap_or_else(|e| e.into_inner());
            }
        };
        let start = Instant::now();
        let result = generate::make(disk, &job.path, job.tier);
        let (thumb, source) = match result {
            Ok((t, s)) => (Some(t), s),
            Err(e) => {
                log::warn!("thumbnail failed {}: {e}", job.path.display());
                (None, Source::Generated)
            }
        };
        log::debug!(
            "thumb {} {:?} {:.1} ms",
            job.path.display(),
            source,
            start.elapsed().as_secs_f64() * 1000.0
        );
        // The send happens under the queue lock (see `Pool::poll`).
        let mut q = shared.queue.lock().unwrap_or_else(|e| e.into_inner());
        let _ = tx.send(Done {
            job: job.clone(),
            thumb,
            source,
        });
        q.finished(&job);
        drop(q);
        crate::wake::wake();
    }
}
