//! Folder watching: the operating system reports new, removed and changed files.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};

use notify::{EventKind, RecursiveMode, Watcher as _};

/// The paths of an event that can change the folder list or a picture: a created, removed,
/// renamed or written file the viewer would list. Reading, opening, metadata-only changes
/// (permissions, Finder tags) and dotfiles (our temporary files) are not interesting.
fn relevant_paths(event: &notify::Event) -> Vec<PathBuf> {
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
    event
        .paths
        .iter()
        .filter(|p| crate::folder::is_listable(p))
        .cloned()
        .collect()
}

/// Watches one folder (not its subfolders). Dropping it stops watching.
pub struct FolderWatch {
    dir: PathBuf,
    _watcher: notify::RecommendedWatcher,
    rx: Receiver<Vec<PathBuf>>,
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

    /// The paths changed since the last call (empty if nothing happened).
    pub fn changes(&self) -> Vec<PathBuf> {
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
        let access = EventKind::Access(notify::event::AccessKind::Any);
        assert!(relevant_paths(&event(access, "/d/a.jpg")).is_empty());
    }
}
