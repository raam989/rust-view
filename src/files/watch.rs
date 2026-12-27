//! Folder watching: the operating system reports new, removed and changed files.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};

use notify::{EventKind, RecursiveMode, Watcher as _};

/// What an event can have changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    /// A file the viewer lists.
    File(PathBuf),
    /// The `.xmp` file of this picture: only its mark may have changed.
    Mark(PathBuf),
}

fn change_of(path: &Path) -> Option<Change> {
    if crate::folder::is_listable(path) {
        return Some(Change::File(path.to_path_buf()));
    }
    let sidecar = path
        .extension()
        .is_some_and(|x| x.eq_ignore_ascii_case("xmp"));
    let picture = path.with_extension("");
    (sidecar && crate::folder::is_listable(&picture)).then_some(Change::Mark(picture))
}

/// The paths of an event that can change the folder list or a picture: a created, removed,
/// renamed or written file the viewer would list. Reading, opening, metadata-only changes
/// (permissions, Finder tags) and dotfiles (our temporary files) are not interesting. A
/// `.xmp` file counts only for the picture it belongs to.
fn relevant_paths(event: &notify::Event) -> Vec<Change> {
    use notify::event::ModifyKind;
    let content = match event.kind {
        EventKind::Create(_) | EventKind::Remove(_) | EventKind::Any => true,
        EventKind::Modify(ModifyKind::Metadata(_)) => false,
        EventKind::Modify(_) => true,
        _ => false,
    };
    if !content {
        return Vec::new();
    }
    event.paths.iter().filter_map(|p| change_of(p)).collect()
}

/// Watches one folder (not its subfolders). Dropping it stops watching.
pub struct FolderWatch {
    dir: PathBuf,
    _watcher: notify::RecommendedWatcher,
    rx: Receiver<Vec<Change>>,
}

impl FolderWatch {
    pub fn new(dir: &Path) -> Option<Self> {
        let (tx, rx) = channel();
        let handler = move |result: notify::Result<notify::Event>| match result {
            Ok(event) => {
                let paths = relevant_paths(&event);
                if !paths.is_empty() && tx.send(paths).is_ok() {
                    crate::wake::wake();
                }
            }
            Err(e) => log::warn!("folder watch: {e}"),
        };
        let mut watcher = match notify::recommended_watcher(handler) {
            Ok(w) => w,
            Err(e) => {
                log::warn!("folder watch unavailable: {e}");
                return None;
            }
        };
        if let Err(e) = watcher.watch(dir, RecursiveMode::NonRecursive) {
            log::warn!("cannot watch {}: {e}", dir.display());
            return None;
        }
        log::info!("watching {}", dir.display());
        Some(Self {
            dir: dir.to_path_buf(),
            _watcher: watcher,
            rx,
        })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// What changed since the last call (empty if nothing happened).
    pub fn changes(&self) -> Vec<Change> {
        self.rx.try_iter().flatten().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use notify::event::{CreateKind, MetadataKind, ModifyKind};

    fn event(kind: EventKind, path: &str) -> notify::Event {
        notify::Event::new(kind).add_path(PathBuf::from(path))
    }

    #[test]
    fn only_content_changes_of_listed_files_count() {
        let create = EventKind::Create(CreateKind::File);
        assert_eq!(relevant_paths(&event(create, "/d/a.jpg")).len(), 1);
        let data = EventKind::Modify(ModifyKind::Data(notify::event::DataChange::Any));
        assert_eq!(relevant_paths(&event(data, "/d/a.PNG")).len(), 1);
        // Metadata only (tags, permissions), dotfiles, other extensions, reads.
        let meta = EventKind::Modify(ModifyKind::Metadata(MetadataKind::Any));
        assert!(relevant_paths(&event(meta, "/d/a.jpg")).is_empty());
        assert!(relevant_paths(&event(create, "/d/.a.jpg.rustview-tmp")).is_empty());
        assert!(relevant_paths(&event(create, "/d/notes.txt")).is_empty());
        // A sidecar is the mark of its picture, not a change of the list.
        assert_eq!(
            relevant_paths(&event(create, "/d/a.heic.xmp")),
            [Change::Mark("/d/a.heic".into())]
        );
        assert_eq!(
            relevant_paths(&event(data, "/d/a.jpg.XMP")),
            [Change::Mark("/d/a.jpg".into())]
        );
        assert!(relevant_paths(&event(create, "/d/a.xmp")).is_empty());
        assert!(relevant_paths(&event(create, "/d/notes.txt.xmp")).is_empty());
        let access = EventKind::Access(notify::event::AccessKind::Any);
        assert!(relevant_paths(&event(access, "/d/a.jpg")).is_empty());
    }
}
