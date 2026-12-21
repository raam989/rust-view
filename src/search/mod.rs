//! File search (M9.5), UI-free: walks a folder tree and streams the matching files.
//!
//! The name pattern is a glob (`*` any run of characters, `?` one character), compared
//! case-insensitively on NFC-normalized text, against the whole file name with extension.
//! A pattern without any wildcard matches as a substring ("beach" finds "my_beach_1.jpg");
//! with wildcards it must match the whole name ("beach*" finds names that start with it).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};

use unicode_normalization::UnicodeNormalization;

use crate::media::{self, Kind};
use crate::meta::dates::Civil;

pub mod options;

/// The most results one search returns.
pub const LIMIT: usize = 20_000;
/// Results go to the receiver in groups of this size (and when the walk ends).
const BATCH: usize = 200;

/// Folders whose name ends in one of these are packages (opaque to the Finder): skipped.
const PACKAGE_EXTENSIONS: &[&str] = &[
    "app",
    "photoslibrary",
    "bundle",
    "framework",
    "plugin",
    "appex",
    "xcodeproj",
    "xcworkspace",
    "lrlibrary",
    "imovielibrary",
    "fcpbundle",
    "musiclibrary",
    "tvlibrary",
    "pkg",
];

/// Which files count.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kinds {
    Images,
    /// Images, videos and audio (what the viewer shows).
    ImagesVideos,
    All,
    /// Only these extensions (lower case, without the dot).
    Custom(Vec<String>),
}

/// A calendar day (local time).
pub type Day = (i32, u32, u32);

#[derive(Debug, Clone)]
pub struct Query {
    pub root: PathBuf,
    pub subfolders: bool,
    /// Empty: any name.
    pub name_pattern: String,
    pub kinds: Kinds,
    /// Modified on or after / on or before this day (local time).
    pub modified_from: Option<Day>,
    pub modified_to: Option<Day>,
    /// Size limits in bytes, inclusive.
    pub size_min: Option<u64>,
    pub size_max: Option<u64>,
    /// At most this many results (`LIMIT`; tests use less).
    pub limit: usize,
}

impl Query {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            subfolders: true,
            name_pattern: String::new(),
            kinds: Kinds::Images,
            modified_from: None,
            modified_to: None,
            size_min: None,
            size_max: None,
            limit: LIMIT,
        }
    }

    fn needs_metadata(&self) -> bool {
        self.modified_from.is_some()
            || self.modified_to.is_some()
            || self.size_min.is_some()
            || self.size_max.is_some()
    }
}

/// What the walk tells.
#[derive(Debug)]
pub enum Msg {
    Found(Vec<PathBuf>),
    Done(Finished),
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Finished {
    pub found: usize,
    pub limit_reached: bool,
    pub cancelled: bool,
    /// Folders that could not be read.
    pub unreadable: usize,
}

/// Comparable text: NFC normalized, lower case.
fn norm(s: &str) -> Vec<char> {
    s.nfc().collect::<String>().to_lowercase().chars().collect()
}

/// A compiled name pattern.
pub struct NameMatcher {
    pattern: Vec<char>,
    /// No wildcard: the pattern is a substring test.
    plain: bool,
}

impl NameMatcher {
    pub fn new(pattern: &str) -> Self {
        let pattern = norm(pattern.trim());
        let plain = !pattern.iter().any(|&c| c == '*' || c == '?');
        Self { pattern, plain }
    }

    pub fn is_match(&self, name: &str) -> bool {
        if self.pattern.is_empty() {
            return true;
        }
        let name = norm(name);
        if self.plain {
            return name.windows(self.pattern.len()).any(|w| w == self.pattern);
        }
        glob(&self.pattern, &name)
    }
}

/// `*` / `?` matching without recursion (the usual two-pointer walk with backtracking).
fn glob(pattern: &[char], text: &[char]) -> bool {
    let (mut p, mut t) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while t < text.len() {
        if p < pattern.len() && (pattern[p] == '?' || pattern[p] == text[t]) && pattern[p] != '*' {
            p += 1;
            t += 1;
        } else if p < pattern.len() && pattern[p] == '*' {
            star = Some((p, t));
            p += 1;
        } else if let Some((sp, st)) = star {
            p = sp + 1;
            t = st + 1;
            star = Some((sp, st + 1));
        } else {
            return false;
        }
    }
    pattern[p..].iter().all(|&c| c == '*')
}

fn kind_matches(kinds: &Kinds, path: &Path) -> bool {
    match kinds {
        Kinds::All => true,
        Kinds::Images => media::kind(path) == Some(Kind::Image),
        Kinds::ImagesVideos => media::kind(path).is_some(),
        Kinds::Custom(list) => path
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .is_some_and(|e| list.contains(&e)),
    }
}

/// The local calendar day of a modification time.
fn local_day(time: std::time::SystemTime) -> Option<Day> {
    let unix = time
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .map(|d| d.as_secs() as i64)
        .or_else(|| {
            std::time::UNIX_EPOCH
                .duration_since(time)
                .ok()
                .map(|d| -(d.as_secs() as i64))
        })?;
    let c = Civil::from_secs(unix + crate::platform::local_offset(unix))?;
    Some((c.year, c.month, c.day))
}

fn is_hidden(name: &str) -> bool {
    name.starts_with('.')
}

fn is_package(name: &str) -> bool {
    Path::new(name)
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .is_some_and(|e| PACKAGE_EXTENSIONS.contains(&e.as_str()))
}

/// Runs the search on this thread; `send` gets the messages. Never follows symlinks, skips
/// hidden entries and packages, counts folders it cannot read.
pub fn run(query: &Query, cancel: &AtomicBool, mut send: impl FnMut(Msg)) {
    let matcher = NameMatcher::new(&query.name_pattern);
    let mut finished = Finished::default();
    let mut batch: Vec<PathBuf> = Vec::new();
    let mut stack = vec![query.root.clone()];
    'walk: while let Some(dir) = stack.pop() {
        let entries = match std::fs::read_dir(&dir) {
            Ok(e) => e,
            Err(_) => {
                finished.unreadable += 1;
                continue;
            }
        };
        for entry in entries.filter_map(Result::ok) {
            if cancel.load(Ordering::Relaxed) {
                finished.cancelled = true;
                break 'walk;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            if is_hidden(&name) {
                continue;
            }
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if file_type.is_symlink() {
                continue;
            }
            let path = entry.path();
            if file_type.is_dir() {
                if query.subfolders && !is_package(&name) {
                    stack.push(path);
                }
                continue;
            }
            if !file_type.is_file()
                || !kind_matches(&query.kinds, &path)
                || !matcher.is_match(&name)
            {
                continue;
            }
            if query.needs_metadata() {
                let Ok(meta) = entry.metadata() else { continue };
                if query.size_min.is_some_and(|m| meta.len() < m)
                    || query.size_max.is_some_and(|m| meta.len() > m)
                {
                    continue;
                }
                if query.modified_from.is_some() || query.modified_to.is_some() {
                    let Some(day) = meta.modified().ok().and_then(local_day) else {
                        continue;
                    };
                    if query.modified_from.is_some_and(|f| day < f)
                        || query.modified_to.is_some_and(|t| day > t)
                    {
                        continue;
                    }
                }
            }
            finished.found += 1;
            batch.push(path);
            if batch.len() >= BATCH {
                send(Msg::Found(std::mem::take(&mut batch)));
            }
            if finished.found >= query.limit {
                finished.limit_reached = true;
                break 'walk;
            }
        }
    }
    if !batch.is_empty() {
        send(Msg::Found(batch));
    }
    send(Msg::Done(finished));
}

/// A search running on its own thread.
pub struct Running {
    pub rx: Receiver<Msg>,
    pub cancel: Arc<AtomicBool>,
}

pub fn spawn(query: Query) -> Running {
    let (tx, rx) = channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&cancel);
    std::thread::spawn(move || {
        run(&query, &flag, |m| {
            let _ = tx.send(m);
            crate::wake::wake();
        });
    });
    Running { rx, cancel }
}

#[cfg(test)]
mod tests;
