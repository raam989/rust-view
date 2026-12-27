//! Favourite / rejected marks while the app runs: what is known about each file, and the
//! background threads that read and write them. No interface code here.

pub mod reader;
#[cfg(test)]
mod tests;
pub mod writer;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering::SeqCst};
use std::time::{Duration, Instant, SystemTime};

pub use crate::meta::xmp::Mark;

/// Modification time and size: tells whether a file was changed.
pub type Stamp = (Option<SystemTime>, u64);

pub fn stamp(path: &Path) -> Option<Stamp> {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.modified().ok(), meta.len()))
}

/// Program and icon files take no mark; pictures, video and audio do.
pub fn markable(path: &Path) -> bool {
    crate::media::kind(path).is_some() && !crate::decode::exe_icons::is_exe_path(path)
}

/// What pressing `pressed` does to files whose marks are `current`: it takes the mark off
/// if every one of them has it, else it puts it on all. A file whose mark is not read yet
/// counts as not having it.
pub fn toggled(pressed: Mark, current: impl IntoIterator<Item = Option<Mark>>) -> Option<Mark> {
    let mut current = current.into_iter().peekable();
    let all = current.peek().is_some() && current.all(|m| m == Some(pressed));
    (!all).then_some(pressed)
}

/// Whether the viewer steps to the next file after marking: only if asked for in the
/// settings, only outside the grid, and only when a mark was put on.
pub fn advances(setting: bool, in_grid: bool, set: Option<Mark>) -> bool {
    setting && !in_grid && set.is_some()
}

#[derive(Debug, Default)]
struct Entry {
    /// The mark on disk, once it was read or written.
    disk: Option<Option<Mark>>,
    /// To be read (again).
    stale: bool,
    /// The mark that is being written, with the number of that request.
    pending: Option<(u64, Option<Mark>)>,
    /// When the entry was last changed by anything but a read.
    changed_at: u64,
}

/// What is known about the marks, by path. A read carries the time it started at, so one
/// that is overtaken by a write or an outside change is dropped.
#[derive(Debug, Default)]
pub struct Store {
    entries: HashMap<PathBuf, Entry>,
    clock: Arc<AtomicU64>,
    /// Asked for and not answered yet.
    unread: HashSet<PathBuf>,
    /// Changed since the listing: its `.xmp` must be looked for on disk.
    lookup: HashSet<PathBuf>,
    /// Something is to be read again.
    dirty: bool,
}

impl Store {
    /// The clock the reader stamps its reads with.
    pub fn clock(&self) -> Arc<AtomicU64> {
        Arc::clone(&self.clock)
    }

    fn tick(&self) -> u64 {
        self.clock.fetch_add(1, SeqCst) + 1
    }

    /// The mark to show: the one being written, else the one on disk.
    pub fn mark(&self, path: &Path) -> Option<Mark> {
        let entry = self.entries.get(path)?;
        match entry.pending {
            Some((_, mark)) => mark,
            None => entry.disk.flatten(),
        }
    }

    /// The mark if it is known: being written, or read. `None`: not read yet.
    pub fn known(&self, path: &Path) -> Option<Option<Mark>> {
        let entry = self.entries.get(path)?;
        match entry.pending {
            Some((_, mark)) => Some(mark),
            None => entry.disk,
        }
    }

    /// Whether every file that was asked for has an answer.
    pub fn all_read(&self) -> bool {
        self.unread.is_empty()
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    pub fn clear_dirty(&mut self) {
        self.dirty = false;
    }

    /// The folder is listed again and every file of it is asked for anew: a file that is
    /// gone before it was read has no answer to wait for.
    pub fn relisted(&mut self) {
        self.unread.clear();
    }

    /// Asks for `path`: `Some(look)` if it has to be read, `look`: whether the listing
    /// cannot tell about its `.xmp` any more.
    pub fn want_read(&mut self, path: &Path) -> Option<bool> {
        let now = self.tick();
        let entry = self.entries.entry(path.to_path_buf()).or_insert(Entry {
            stale: true,
            changed_at: now,
            ..Entry::default()
        });
        if !entry.stale || entry.pending.is_some() {
            return None;
        }
        self.unread.insert(path.to_path_buf());
        Some(self.lookup.contains(path))
    }

    /// A finished read that began at `started`.
    pub fn read(&mut self, path: &Path, mark: Option<Mark>, started: u64) {
        if let Some(entry) = self.entries.get_mut(path)
            && entry.pending.is_none()
            && entry.changed_at <= started
        {
            entry.disk = Some(mark);
            entry.stale = false;
            self.unread.remove(path);
        }
    }

    /// The file or its `.xmp` may have changed: read it again (the old mark stays shown).
    pub fn changed(&mut self, path: &Path) {
        let now = self.tick();
        self.lookup.insert(path.to_path_buf());
        if let Some(entry) = self.entries.get_mut(path) {
            entry.stale = true;
            entry.changed_at = now;
        }
        self.dirty = true;
    }

    /// A mark to write, shown at once. Returns the number of the request.
    pub fn request(&mut self, path: &Path, mark: Option<Mark>) -> u64 {
        let now = self.tick();
        let entry = self.entries.entry(path.to_path_buf()).or_default();
        entry.pending = Some((now, mark));
        entry.changed_at = now;
        now
    }

    /// A write or an undo ended and `disk` is in the file now. A later request stays.
    pub fn written(&mut self, path: &Path, request: u64, disk: Option<Mark>) {
        let now = self.tick();
        let entry = self.entries.entry(path.to_path_buf()).or_default();
        entry.disk = Some(disk);
        entry.stale = false;
        entry.changed_at = now;
        if entry.pending.is_some_and(|(n, _)| n == request) {
            entry.pending = None;
        }
        self.unread.remove(path);
        self.lookup.insert(path.to_path_buf());
    }

    /// The file went away or was replaced: nothing known about the path stays.
    pub fn forget(&mut self, path: &Path) {
        if self.entries.get(path).is_some_and(|e| e.pending.is_none()) {
            self.entries.remove(path);
        }
        self.unread.remove(path);
        self.lookup.insert(path.to_path_buf());
        self.dirty = true;
    }

    /// Files got new names (names may swap): their marks go along and are read again.
    pub fn renamed(&mut self, pairs: &[(PathBuf, PathBuf)]) {
        let moved: Vec<_> = pairs
            .iter()
            .map(|(old, new)| (new.clone(), self.entries.remove(old)))
            .collect();
        for (old, new) in pairs {
            self.unread.remove(old);
            self.lookup.insert(old.clone());
            self.lookup.insert(new.clone());
        }
        let now = self.tick();
        for (new, entry) in moved {
            match entry {
                Some(mut entry) => {
                    entry.stale = true;
                    entry.changed_at = now;
                    self.entries.insert(new, entry);
                }
                None => {
                    self.entries.remove(&new);
                }
            }
        }
        self.dirty = true;
    }

    /// Another folder: only what is still being written is kept.
    pub fn clear(&mut self) {
        self.entries.retain(|_, e| e.pending.is_some());
        self.unread.clear();
        self.lookup.clear();
        self.dirty = true;
    }

    /// Favourites and rejected among `paths`.
    pub fn count<'a>(&self, paths: impl Iterator<Item = &'a PathBuf>) -> (usize, usize) {
        paths.fold((0, 0), |(f, r), p| match self.mark(p) {
            Some(Mark::Favourite) => (f + 1, r),
            Some(Mark::Rejected) => (f, r + 1),
            None => (f, r),
        })
    }
}

/// One operation that waits until the marks are written.
pub struct Held<T> {
    pub op: T,
    /// Quitting may drop it (a long job the user has not seen start).
    pub droppable: bool,
    since: Instant,
    told: bool,
}

/// Holds at most one operation back while marks are being written.
pub struct Gate<T>(Option<Held<T>>);

/// A wait longer than this gets a message.
pub const WAIT_MESSAGE_AFTER: Duration = Duration::from_millis(500);

impl<T> Default for Gate<T> {
    fn default() -> Self {
        Self(None)
    }
}

impl<T> Gate<T> {
    /// Gives `op` back to run at once if nothing is being written (`idle`) and nothing
    /// waits; else it is held. A second one is refused while one waits.
    pub fn submit(&mut self, idle: bool, droppable: bool, op: T) -> Option<T> {
        if self.0.is_some() {
            log::warn!("an operation is already waiting for the marks, this one is dropped");
            return None;
        }
        if idle {
            return Some(op);
        }
        self.0 = Some(Held {
            op,
            droppable,
            since: Instant::now(),
            told: false,
        });
        None
    }

    pub fn holding(&self) -> bool {
        self.0.is_some()
    }

    /// The held operation, once the writer is idle.
    pub fn release(&mut self, idle: bool) -> Option<T> {
        if !idle {
            return None;
        }
        self.0.take().map(|h| h.op)
    }

    /// Quitting: gives up a droppable operation.
    pub fn drop_droppable(&mut self) {
        if self.0.as_ref().is_some_and(|h| h.droppable) {
            self.0 = None;
        }
    }

    /// True once, when the wait has become long enough to say so.
    pub fn long_wait(&mut self, now: Instant) -> bool {
        let Some(held) = self.0.as_mut() else {
            return false;
        };
        if held.told || now.duration_since(held.since) < WAIT_MESSAGE_AFTER {
            return false;
        }
        held.told = true;
        true
    }
}
