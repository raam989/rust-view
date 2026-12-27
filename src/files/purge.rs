//! "Move the pictures marked for the Trash": which files are meant, the check each of them
//! gets right before it goes, and where they go. No interface code here.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};

use super::batch::{self, Progress, Summary};
use crate::folder::Folder;
use crate::marks::{Mark, Stamp, stamp};

/// Which list the files were counted in: if it is another one now, nothing may be moved.
#[derive(Debug, Clone, PartialEq)]
pub enum ListId {
    /// The listing of this folder (files may come and go in it).
    Folder(Option<PathBuf>),
    /// Search results: exactly these files.
    Results(Vec<PathBuf>),
}

impl ListId {
    pub fn of(folder: &Folder) -> Self {
        if folder.is_mixed() {
            Self::Results(folder.all().to_vec())
        } else {
            let parent = folder.all().first().and_then(|p| p.parent());
            Self::Folder(parent.map(Path::to_path_buf))
        }
    }
}

/// What the open question does next.
#[derive(Debug, PartialEq)]
pub enum Step {
    /// Another list is open: nothing may be moved.
    GiveUp,
    /// Not every mark is read yet.
    Wait,
    /// Everything is known: count.
    Count,
}

pub fn step(asked_for: &ListId, open: Option<&Folder>, all_known: bool) -> Step {
    match open {
        Some(folder) if ListId::of(folder) == *asked_for => {
            if all_known {
                Step::Count
            } else {
                Step::Wait
            }
        }
        _ => Step::GiveUp,
    }
}

/// A rejected file as it was when it was counted.
#[derive(Debug, Clone, PartialEq)]
pub struct Counted {
    pub path: PathBuf,
    stamp: Option<Stamp>,
}

/// The rejected files of the whole list, whatever the filter shows. `known` tells a file's
/// mark; an unread one does not count.
pub fn rejected(all: &[PathBuf], known: impl Fn(&Path) -> Option<Option<Mark>>) -> Vec<Counted> {
    all.iter()
        .filter(|p| known(p) == Some(Some(Mark::Rejected)))
        .map(|p| Counted {
            path: p.clone(),
            stamp: stamp(p),
        })
        .collect()
}

/// Whether the file on disk is still the counted one and still rejected.
fn still_rejected(file: &Counted) -> bool {
    crate::files::marks::read_mark(&file.path) == Some(Mark::Rejected)
        && file.stamp.is_some()
        && stamp(&file.path) == file.stamp
}

/// Moves the counted files (with their sidecars) to the Trash with `trash_fn`; each one is
/// looked at again right before it goes, and left alone if it is no longer rejected.
pub fn run(
    files: &[Counted],
    trash_fn: impl Fn(&Path) -> io::Result<Option<PathBuf>>,
    p: &Progress,
) -> Summary {
    let paths: Vec<PathBuf> = files.iter().map(|f| f.path.clone()).collect();
    let by_path: HashMap<&Path, &Counted> = files.iter().map(|f| (f.path.as_path(), f)).collect();
    let check = |path: &Path| by_path.get(path).is_some_and(|f| still_rejected(f));
    batch::trash_checked(&paths, check, trash_fn, p)
}

/// Moves one file to the Trash; says where it went if it can be put back.
pub type TrashFn = Box<dyn Fn(&Path) -> io::Result<Option<PathBuf>> + Send>;

/// Where the files go.
#[derive(Debug, Clone)]
pub enum Bin {
    /// The system's Trash / Recycle Bin.
    System,
    /// Developer runs: a plain folder stands in for the Trash.
    #[cfg(any(test, feature = "dev-tools"))]
    Folder(PathBuf),
}

impl Bin {
    /// The function that moves one file there.
    pub fn trash_fn(self) -> TrashFn {
        match self {
            Bin::System => Box::new(crate::platform::trash),
            #[cfg(any(test, feature = "dev-tools"))]
            Bin::Folder(dir) => Box::new(move |path| move_into(path, &dir)),
        }
    }
}

/// Renames `path` into `dir` (same disk) without overwriting anything.
#[cfg(any(test, feature = "dev-tools"))]
fn move_into(path: &Path, dir: &Path) -> io::Result<Option<PathBuf>> {
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
    let mut to = dir.join(name);
    for n in 1.. {
        if std::fs::symlink_metadata(&to).is_err() {
            break;
        }
        to = dir.join(format!("{n}-{}", name.to_string_lossy()));
    }
    std::fs::rename(path, &to)?;
    Ok(Some(to))
}

#[cfg(test)]
mod tests;
