//! The recently opened files and folders: the list itself and the thread that keeps it in
//! `recent.json`, beside the settings. Nothing here touches the disk on the UI thread.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};

/// Entries kept of each kind.
pub const LIMIT: usize = 10;

/// Format of `recent.json`. A higher number in the file means a newer app wrote it.
const VERSION: u32 = 1;

/// Newest first, no repeats.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Recent {
    version: u32,
    pub files: Vec<PathBuf>,
    pub folders: Vec<PathBuf>,
}

/// One thing that happened. The file is never overwritten with what this process remembers:
/// it is read again and the changes are applied on top of it, so a second running instance
/// loses nothing, and a cleared list stays cleared.
#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    /// A file was opened; its folder is remembered too.
    File(PathBuf),
    /// A folder was opened as such.
    Folder(PathBuf),
    /// Files renamed or moved: `(old, new)`, all at once (names may swap).
    Renamed(Vec<(PathBuf, PathBuf)>),
    /// Files that are gone (trashed).
    Removed(Vec<PathBuf>),
    Clear,
}

fn push_front(list: &mut Vec<PathBuf>, path: PathBuf) {
    list.retain(|p| *p != path);
    list.insert(0, path);
    list.truncate(LIMIT);
}

/// Without repeats and not longer than [`LIMIT`].
fn tidy(list: &mut Vec<PathBuf>) {
    let mut seen = std::collections::HashSet::new();
    list.retain(|p| seen.insert(p.clone()));
    list.truncate(LIMIT);
}

impl Recent {
    pub fn apply(&mut self, change: &Change) {
        match change {
            Change::File(path) => {
                if let Some(dir) = path.parent() {
                    push_front(&mut self.folders, dir.to_path_buf());
                }
                push_front(&mut self.files, path.clone());
            }
            Change::Folder(dir) => push_front(&mut self.folders, dir.clone()),
            Change::Renamed(pairs) => {
                for entry in &mut self.files {
                    if let Some((_, new)) = pairs.iter().find(|(old, _)| old == entry) {
                        entry.clone_from(new);
                    }
                }
                tidy(&mut self.files);
            }
            Change::Removed(gone) => self.files.retain(|p| !gone.contains(p)),
            Change::Clear => {
                self.files.clear();
                self.folders.clear();
            }
        }
    }
}

/// The list in `file`, and whether it may be written: not over a file of a newer version,
/// nor over one that could not be read at all. A broken file counts as empty.
fn load(file: &Path) -> (Recent, bool) {
    let text = match std::fs::read(file) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return (Recent::default(), true),
        Err(e) => {
            log::warn!("cannot read {}: {e}", file.display());
            return (Recent::default(), false);
        }
    };
    let value: serde_json::Value = match serde_json::from_slice(&text) {
        Ok(value) => value,
        Err(e) => {
            log::warn!("{} is broken, starting empty: {e}", file.display());
            return (Recent::default(), true);
        }
    };
    let version = value.get("version").and_then(serde_json::Value::as_u64);
    if version.is_some_and(|v| v > u64::from(VERSION)) {
        log::warn!("{} is from a newer version, left alone", file.display());
        return (Recent::default(), false);
    }
    let mut recent: Recent = serde_json::from_value(value).unwrap_or_default();
    // Only the file carries the version (it is set when saving).
    recent.version = 0;
    tidy(&mut recent.files);
    tidy(&mut recent.folders);
    (recent, true)
}

fn save(file: &Path, recent: &Recent) {
    let mut recent = recent.clone();
    recent.version = VERSION;
    let result = serde_json::to_vec_pretty(&recent)
        .map_err(std::io::Error::from)
        .and_then(|json| {
            if let Some(dir) = file.parent() {
                std::fs::create_dir_all(dir)?;
            }
            let options = crate::files::WriteOptions::new(crate::files::WriteMode::Replace);
            crate::files::write_atomic_bytes(file, &json, &options)
        });
    if let Err(e) = result {
        log::warn!("cannot write {}: {e}", file.display());
    }
}

enum Msg {
    /// Read the list (nothing may ever be opened: the start screen shows it).
    Load,
    Change(Change),
    /// The list is switched off: empty it and delete the file.
    Forget,
    #[cfg(test)]
    Sync(Sender<()>),
}

struct Worker {
    tx: Sender<Msg>,
    done: Receiver<()>,
}

/// The app's side. Changes are queued until [`Store::start`] (after the first picture).
pub struct Store {
    file: Option<PathBuf>,
    /// False in developer runs: the file is read, never written or deleted.
    write: bool,
    enabled: bool,
    pending: Vec<Msg>,
    worker: Option<Worker>,
    list: Arc<Mutex<Recent>>,
}

impl Store {
    /// `file`: where the list is kept (None: nowhere, it lives as long as the app).
    pub fn new(file: Option<PathBuf>, write: bool, enabled: bool) -> Self {
        Self {
            file,
            write,
            enabled,
            pending: Vec::new(),
            worker: None,
            list: Default::default(),
        }
    }

    /// The list as last read or written.
    pub fn list(&self) -> Recent {
        self.list.lock().map(|l| l.clone()).unwrap_or_default()
    }

    /// Off: the list and its file are emptied, and nothing is recorded or written.
    pub fn set_enabled(&mut self, on: bool) {
        if on == self.enabled {
            return;
        }
        self.enabled = on;
        if !on {
            self.pending.clear();
            if let Ok(mut list) = self.list.lock() {
                *list = Recent::default();
            }
            self.pending.push(Msg::Forget);
            self.start();
        }
    }

    pub fn opened_file(&mut self, path: &Path) {
        if let Some(path) = storable(path) {
            self.record(Change::File(path));
        }
    }

    pub fn opened_folder(&mut self, dir: &Path) {
        if let Some(dir) = storable(dir) {
            self.record(Change::Folder(dir));
        }
    }

    pub fn renamed(&mut self, pairs: &[(PathBuf, PathBuf)]) {
        let pairs: Vec<_> = pairs
            .iter()
            .filter_map(|(old, new)| Some((storable(old)?, storable(new)?)))
            .collect();
        if !pairs.is_empty() {
            self.record(Change::Renamed(pairs));
        }
    }

    pub fn removed(&mut self, paths: &[PathBuf]) {
        let paths: Vec<_> = paths.iter().filter_map(|p| storable(p)).collect();
        if !paths.is_empty() {
            self.record(Change::Removed(paths));
        }
    }

    pub fn clear(&mut self) {
        if let Ok(mut list) = self.list.lock() {
            list.apply(&Change::Clear);
        }
        self.record(Change::Clear);
    }

    fn record(&mut self, change: Change) {
        if !self.enabled {
            return;
        }
        self.pending.push(Msg::Change(change));
        if self.worker.is_some() {
            self.send();
        }
    }

    /// Reads the list and writes what has happened so far, on a thread. Cheap to call again.
    pub fn start(&mut self) {
        if self.worker.is_none() && (self.enabled || !self.pending.is_empty()) {
            let (tx, rx) = channel();
            if self.enabled {
                let _ = tx.send(Msg::Load);
            }
            let (done_tx, done) = channel();
            let (file, write, list) = (self.file.clone(), self.write, Arc::clone(&self.list));
            std::thread::spawn(move || {
                run(file, write, &rx, &list);
                let _ = done_tx.send(());
            });
            self.worker = Some(Worker { tx, done });
        }
        self.send();
    }

    fn send(&mut self) {
        if let Some(worker) = &self.worker {
            for msg in self.pending.drain(..) {
                let _ = worker.tx.send(msg);
            }
        }
    }

    /// At quit: writes what is still waiting, but never holds the app longer than `limit`.
    pub fn finish(&mut self, limit: Duration) {
        if !self.pending.is_empty() {
            self.start();
        }
        if let Some(Worker { tx, done }) = self.worker.take() {
            drop(tx);
            if done.recv_timeout(limit).is_err() {
                log::warn!("recent list: not written in time");
            }
        }
    }

    /// Waits until everything sent so far is done.
    #[cfg(test)]
    pub fn wait_idle(&mut self) {
        self.start();
        let Some(worker) = &self.worker else {
            return;
        };
        let (tx, rx) = channel();
        let _ = worker.tx.send(Msg::Sync(tx));
        rx.recv_timeout(Duration::from_secs(10))
            .expect("the recent thread");
    }
}

/// An absolute path that fits in a JSON file. Only the text is looked at, not the disk.
fn storable(path: &Path) -> Option<PathBuf> {
    let path: PathBuf = std::path::absolute(path).ok()?.components().collect();
    path.to_str().is_some().then_some(path)
}

fn run(file: Option<PathBuf>, write: bool, rx: &Receiver<Msg>, shown: &Mutex<Recent>) {
    let publish = |recent: &Recent| {
        if let Ok(mut list) = shown.lock() {
            list.clone_from(recent);
        }
        crate::wake::wake();
    };
    // Switched off before the thread ever ran: the old list is not even read.
    let mut recent = Recent::default();
    let mut first = rx.recv().ok();
    if let Some(file) = &file
        && !matches!(first, Some(Msg::Forget))
    {
        recent = load(file).0;
        publish(&recent);
    }
    while let Some(msg) = first {
        let mut batch = vec![msg];
        batch.extend(rx.try_iter());
        let mut changes = Vec::new();
        #[cfg(test)]
        let mut syncs = Vec::new();
        for msg in batch {
            match msg {
                Msg::Load => {}
                Msg::Change(Change::File(path)) if !path.is_file() => {
                    log::info!("not remembered, no such file: {}", path.display());
                }
                Msg::Change(change) => changes.push(change),
                Msg::Forget => {
                    changes.clear();
                    recent = Recent::default();
                    if let Some(file) = file.as_ref().filter(|_| write)
                        && let Err(e) = std::fs::remove_file(file)
                        && e.kind() != std::io::ErrorKind::NotFound
                    {
                        log::warn!("cannot delete {}: {e}", file.display());
                    }
                    publish(&recent);
                }
                #[cfg(test)]
                Msg::Sync(tx) => syncs.push(tx),
            }
        }
        if !changes.is_empty() {
            let on_disk = file.as_deref().filter(|_| write).map(load);
            let writable = matches!(on_disk, Some((_, true)));
            if let Some((disk, true)) = &on_disk {
                recent.clone_from(disk);
            }
            let before = recent.clone();
            for change in &changes {
                recent.apply(change);
            }
            if writable
                && recent != before
                && let Some(file) = &file
            {
                save(file, &recent);
            }
            publish(&recent);
        }
        #[cfg(test)]
        for tx in syncs {
            let _ = tx.send(());
        }
        first = rx.recv().ok();
    }
}

#[cfg(test)]
#[path = "recent_tests.rs"]
mod tests;
