//! Files waiting to be opened, from the command line or the OS (Finder, second instance).

use std::path::PathBuf;
use std::sync::Mutex;

use crate::loader::LoaderHandle;

static QUEUE: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

static EARLY: Mutex<Option<LoaderHandle>> = Mutex::new(None);

/// Lets `push_all` start decoding the first file at once, until `disarm_early` (the first
/// frame of the UI).
pub fn arm_early_decode(loader: LoaderHandle) {
    *EARLY.lock().unwrap_or_else(|e| e.into_inner()) = Some(loader);
}

/// The UI is up and takes over: later files are opened by the UI itself (it may have to ask
/// about unsaved edits first).
pub fn disarm_early() {
    EARLY.lock().unwrap_or_else(|e| e.into_inner()).take();
}

/// Adds files to the queue and wakes the UI if it is already running.
pub fn push_all(files: impl IntoIterator<Item = PathBuf>) {
    let files: Vec<PathBuf> = files.into_iter().collect();
    if let Some(path) = files.last()
        && !crate::media::is_playable(path)
        // Anything else may be a folder.
        && crate::media::named_like_a_file(path)
        && let Some(loader) = EARLY.lock().unwrap_or_else(|e| e.into_inner()).as_ref()
    {
        loader.request(path.clone());
    }
    let mut queue = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
    let before = queue.len();
    queue.extend(files);
    if queue.len() > before {
        crate::wake::wake();
    }
}

/// Removes and returns all queued files.
pub fn take_all() -> Vec<PathBuf> {
    std::mem::take(&mut *QUEUE.lock().unwrap_or_else(|e| e.into_inner()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn push_then_take_returns_files_in_order_and_empties_queue() {
        push_all([PathBuf::from("a.jpg"), PathBuf::from("b.png")]);
        assert_eq!(
            take_all(),
            vec![PathBuf::from("a.jpg"), PathBuf::from("b.png")]
        );
        assert!(take_all().is_empty());
    }
}
