//! The thumbnail cache on disk: key, files, size budget and trimming.
//!
//! Layout: `<root>/<first two hex digits>/<16 hex digits>.thm`. The two levels keep any one
//! folder small. Every file is written to a temporary name and renamed (atomic), so a crash
//! never leaves a half-written thumbnail under a real name.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

/// The thumbnail folder inside the platform cache folder.
pub fn default_root() -> Option<PathBuf> {
    crate::platform::cache_dir().map(|d| d.join("thumbs"))
}

/// FNV-1a, 64 bit: a tiny, fast, well known hash. Not secure, but a cache key does not
/// need to be.
fn fnv1a(parts: &[&[u8]]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for part in parts {
        for &byte in *part {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    hash
}

/// The cache key of a thumbnail: path, file size, modification time and size tier. A changed
/// file (new size or time) gets a new key. A file the app rewrites itself with its old
/// modification date kept can keep its size too (BMP, plain TIFF turned by 90°): `forget`
/// removes its thumbnails after such a write.
pub fn key(path: &Path, size: u64, mtime_nanos: u128, tier: u32) -> u64 {
    fnv1a(&[
        path.to_string_lossy().as_bytes(),
        &size.to_le_bytes(),
        &mtime_nanos.to_le_bytes(),
        &tier.to_le_bytes(),
    ])
}

/// The modification time used in the key (nanoseconds since 1970, 0 if unknown).
pub fn mtime_nanos(meta: &std::fs::Metadata) -> u128 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos())
}

/// Removes the cached thumbnails (every tier) of `path` as the file is now. Call it after
/// the app changed the pixels of a file (turn, save, undo of a turn).
pub fn forget(path: &Path) {
    if let Some(root) = default_root() {
        forget_in(&root, path);
    }
}

fn forget_in(root: &Path, path: &Path) {
    let Ok(meta) = std::fs::metadata(path) else {
        return;
    };
    let mtime = mtime_nanos(&meta);
    for tier in crate::grid::layout::TIERS {
        let _ = std::fs::remove_file(file_of(root, key(path, meta.len(), mtime, tier)));
    }
}

/// Moves the thumbnails of `path` (every tier) from the key of `before` to that of `after`
/// (size and modification time): for a write that changed the file but not its pixels.
pub fn rekey_in(root: &Path, path: &Path, before: (u64, u128), after: (u64, u128)) {
    if before == after {
        return;
    }
    for tier in crate::grid::layout::TIERS {
        let old = file_of(root, key(path, before.0, before.1, tier));
        if !old.exists() {
            continue;
        }
        let new = file_of(root, key(path, after.0, after.1, tier));
        if let Some(dir) = new.parent()
            && let Err(e) = std::fs::create_dir_all(dir).and_then(|()| std::fs::rename(&old, &new))
        {
            log::warn!("thumbnail of {} not moved: {e}", path.display());
        }
    }
}

/// The file of `key` under `root`.
pub fn file_of(root: &Path, key: u64) -> PathBuf {
    let hex = format!("{key:016x}");
    root.join(&hex[..2]).join(format!("{hex}.thm"))
}

/// Total size of the files under `root` (0 if it does not exist).
pub fn dir_size(root: &Path) -> u64 {
    files(root).iter().map(|f| f.size).sum()
}

struct Entry {
    path: PathBuf,
    size: u64,
    /// Last use (reads refresh the modification time).
    time: SystemTime,
}

fn files(root: &Path) -> Vec<Entry> {
    let mut out = Vec::new();
    let Ok(dirs) = std::fs::read_dir(root) else {
        return out;
    };
    for dir in dirs.flatten() {
        let Ok(inner) = std::fs::read_dir(dir.path()) else {
            continue;
        };
        for file in inner.flatten() {
            if let Ok(meta) = file.metadata()
                && meta.is_file()
            {
                out.push(Entry {
                    path: file.path(),
                    size: meta.len(),
                    time: meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
                });
            }
        }
    }
    out
}

/// Deletes the least recently used files until at most `budget` bytes remain. Returns the
/// number of bytes left.
pub fn trim(root: &Path, budget: u64) -> u64 {
    let mut all = files(root);
    let mut total: u64 = all.iter().map(|f| f.size).sum();
    if total <= budget {
        return total;
    }
    all.sort_by_key(|f| f.time);
    for file in all {
        if total <= budget {
            break;
        }
        if std::fs::remove_file(&file.path).is_ok() {
            total -= file.size;
        }
    }
    total
}

/// Deletes every thumbnail.
pub fn clear(root: &Path) {
    if let Err(e) = std::fs::remove_dir_all(root)
        && e.kind() != std::io::ErrorKind::NotFound
    {
        log::warn!("clearing the thumbnail cache failed: {e}");
    }
}

/// How often a hit refreshes the "last used" time of a file.
const TOUCH_AFTER: Duration = Duration::from_secs(24 * 3600);

/// The cache used by the generator threads.
pub struct DiskCache {
    root: PathBuf,
    /// Budget in bytes.
    budget: AtomicU64,
    /// Estimated size: measured once in the background, then grows with every write.
    size: AtomicU64,
    trimming: AtomicBool,
}

impl DiskCache {
    /// Starts measuring the current size on a background thread.
    pub fn new(root: PathBuf, budget_bytes: u64) -> Arc<Self> {
        let cache = Arc::new(Self {
            root,
            budget: AtomicU64::new(budget_bytes),
            size: AtomicU64::new(0),
            trimming: AtomicBool::new(false),
        });
        let c = Arc::clone(&cache);
        std::thread::spawn(move || {
            let size = dir_size(&c.root);
            c.size.fetch_add(size, Ordering::Relaxed);
            c.maybe_trim();
        });
        cache
    }

    pub fn set_budget(&self, bytes: u64) {
        self.budget.store(bytes, Ordering::Relaxed);
    }

    /// The stored bytes of `key`, if any.
    pub fn read(&self, key: u64) -> Option<Vec<u8>> {
        let path = file_of(&self.root, key);
        let bytes = std::fs::read(&path).ok()?;
        let old = std::fs::metadata(&path)
            .and_then(|m| m.modified())
            .is_ok_and(|t| t.elapsed().is_ok_and(|age| age > TOUCH_AFTER));
        if old && let Ok(file) = std::fs::File::options().write(true).open(&path) {
            let _ = file.set_modified(SystemTime::now());
        }
        Some(bytes)
    }

    /// Removes a stored file (it was damaged).
    pub fn remove(&self, key: u64) {
        let _ = std::fs::remove_file(file_of(&self.root, key));
    }

    /// Stores `bytes` under `key` (atomically). Failures only cost speed, so they are logged.
    pub fn write(self: &Arc<Self>, key: u64, bytes: &[u8]) {
        let path = file_of(&self.root, key);
        let result = (|| -> std::io::Result<()> {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            crate::files::write_atomic_bytes(
                &path,
                bytes,
                &crate::files::WriteOptions::new(crate::files::WriteMode::Replace),
            )
        })();
        match result {
            Ok(()) => {
                self.size.fetch_add(bytes.len() as u64, Ordering::Relaxed);
                self.maybe_trim();
            }
            Err(e) => log::warn!("thumbnail cache write failed: {e}"),
        }
    }

    /// Starts a background trim when the cache is more than 10% over its budget.
    fn maybe_trim(self: &Arc<Self>) {
        let budget = self.budget.load(Ordering::Relaxed);
        if self.size.load(Ordering::Relaxed) <= budget + budget / 10
            || self.trimming.swap(true, Ordering::AcqRel)
        {
            return;
        }
        let cache = Arc::clone(self);
        std::thread::spawn(move || {
            let left = trim(&cache.root, budget / 10 * 9);
            log::info!("thumbnail cache trimmed to {} KB", left / 1024);
            cache.size.store(left, Ordering::Relaxed);
            cache.trimming.store(false, Ordering::Release);
        });
    }
}

/// Size and clearing for the settings window.
pub struct CacheStatus {
    root: Option<PathBuf>,
    /// `UNKNOWN` until measured.
    bytes: Arc<AtomicU64>,
}

const UNKNOWN: u64 = u64::MAX;

impl Default for CacheStatus {
    fn default() -> Self {
        Self {
            root: default_root(),
            bytes: Arc::new(AtomicU64::new(UNKNOWN)),
        }
    }
}

impl CacheStatus {
    /// Measures the cache on a background thread.
    pub fn refresh(&self) {
        let Some(root) = self.root.clone() else {
            return;
        };
        let bytes = Arc::clone(&self.bytes);
        std::thread::spawn(move || {
            bytes.store(dir_size(&root), Ordering::Relaxed);
            crate::wake::wake();
        });
    }

    /// Deletes all thumbnails on a background thread.
    pub fn clear(&self) {
        let Some(root) = self.root.clone() else {
            return;
        };
        let bytes = Arc::clone(&self.bytes);
        std::thread::spawn(move || {
            clear(&root);
            bytes.store(0, Ordering::Relaxed);
            crate::wake::wake();
        });
    }

    /// The last measured size, if known.
    pub fn bytes(&self) -> Option<u64> {
        let b = self.bytes.load(Ordering::Relaxed);
        (b != UNKNOWN).then_some(b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rv-store-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn forget_removes_every_tier_of_the_file_as_it_is_now() {
        let dir = temp_dir("forget");
        let root = dir.join("cache");
        let img = dir.join("a.bmp");
        std::fs::write(&img, b"12345").unwrap();
        let meta = std::fs::metadata(&img).unwrap();
        let file = |p: &Path, tier| file_of(&root, key(p, meta.len(), mtime_nanos(&meta), tier));
        let other = dir.join("b.bmp");
        for f in crate::grid::layout::TIERS
            .map(|t| file(&img, t))
            .into_iter()
            .chain([file(&other, 192)])
        {
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(&f, b"thumb").unwrap();
        }
        forget_in(&root, &img);
        assert!(
            crate::grid::layout::TIERS
                .iter()
                .all(|&t| !file(&img, t).exists())
        );
        assert!(file(&other, 192).exists(), "other files stay");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn key_changes_with_every_part() {
        let p = Path::new("/a/b.jpg");
        let base = key(p, 100, 5, 192);
        assert_eq!(base, key(p, 100, 5, 192), "stable");
        assert_ne!(base, key(p, 101, 5, 192), "size");
        assert_ne!(base, key(p, 100, 6, 192), "mtime");
        assert_ne!(base, key(p, 100, 5, 384), "tier");
        assert_ne!(base, key(Path::new("/a/c.jpg"), 100, 5, 192), "path");
    }

    #[test]
    fn file_name_is_hex_in_a_two_char_folder() {
        let f = file_of(Path::new("/r"), 0x00ab_cdef_0123_4567);
        assert_eq!(f, Path::new("/r/00/00abcdef01234567.thm"));
    }

    #[test]
    fn write_then_read_round_trip_and_missing_is_none() {
        let root = temp_dir("rw");
        let cache = DiskCache::new(root.clone(), 1 << 30);
        assert!(cache.read(7).is_none());
        cache.write(7, b"hello");
        assert_eq!(cache.read(7).as_deref(), Some(&b"hello"[..]));
        assert!(file_of(&root, 7).exists());
        cache.remove(7);
        assert!(cache.read(7).is_none());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn trim_removes_the_oldest_first_down_to_the_budget() {
        let root = temp_dir("trim");
        let now = SystemTime::now();
        for (i, age_s) in [(1u64, 300u64), (2, 200), (3, 100), (4, 10)] {
            let path = file_of(&root, i << 56);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, vec![0u8; 100]).unwrap();
            let f = std::fs::File::options().write(true).open(&path).unwrap();
            f.set_modified(now - Duration::from_secs(age_s)).unwrap();
        }
        assert_eq!(dir_size(&root), 400);
        assert_eq!(trim(&root, 1000), 400, "under budget: nothing happens");
        assert_eq!(trim(&root, 250), 200);
        assert!(!file_of(&root, 1 << 56).exists(), "oldest gone");
        assert!(!file_of(&root, 2 << 56).exists());
        assert!(file_of(&root, 3 << 56).exists());
        assert!(file_of(&root, 4 << 56).exists(), "newest stays");
        clear(&root);
        assert_eq!(dir_size(&root), 0);
    }

    #[test]
    fn thumbnails_move_to_the_new_key() {
        let root = crate::files::tests::test_dir("thumbs-rekey");
        let path = Path::new("/x/a.jpg");
        let tier = crate::grid::layout::TIERS[0];
        let old = file_of(&root, key(path, 10, 5, tier));
        std::fs::create_dir_all(old.parent().unwrap()).unwrap();
        std::fs::write(&old, b"thumb").unwrap();
        // Same key: nothing happens.
        rekey_in(&root, path, (10, 5), (10, 5));
        assert!(old.exists());
        rekey_in(&root, path, (10, 5), (2058, 5));
        assert!(!old.exists());
        let new = file_of(&root, key(path, 2058, 5, tier));
        assert_eq!(std::fs::read(new).unwrap(), b"thumb");
    }
}
