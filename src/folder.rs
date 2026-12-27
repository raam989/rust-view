//! The folder of the current image: listing, natural sorting, paging.

mod filter;

use std::cmp::Ordering;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, channel};

use unicode_normalization::UnicodeNormalization;

use crate::settings::{Show, SortBy};

pub use filter::{Choice, Filter, Follow, Status};

/// How a folder is listed: order and which files.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Order {
    pub by: SortBy,
    pub descending: bool,
    pub show: Show,
}

/// The images of one folder, sorted. With a filter on, `paths`, `len`, `get`, `index_of`
/// and `step` work on the filtered view; `all` is the whole folder.
pub struct Folder {
    entries: Vec<PathBuf>,
    /// The filtered list; `None`: nothing is filtered.
    view: Option<filter::View>,
    /// Changes with every change of what `paths` gives.
    view_revision: u64,
    /// A virtual folder (search results): the files come from many folders, so two can
    /// share a name and files are told apart by their whole path.
    mixed: bool,
    /// Changes with every new list and every change of the entries.
    revision: u64,
    /// The pictures (lower case file names) that had a `.xmp` file next to them when the
    /// folder was listed. `None`: not known, look next to each file.
    sidecars: Option<HashSet<String>>,
}

fn next_revision() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Relaxed)
}

fn lower_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

/// Comparable name: NFC normalized, lower case.
fn sort_key(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().nfc().collect::<String>().to_lowercase())
        .unwrap_or_default()
}

/// Natural order: "kep2" before "kep10", case-insensitive, Unicode-normalized.
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    natord::compare(a, b)
}

/// The folder lists this file (by name and extension alone, not by the Show filter or by
/// existing): no dotfiles, only known extensions.
pub fn is_listable(path: &Path) -> bool {
    let hidden = path
        .file_name()
        .is_none_or(|n| n.to_string_lossy().starts_with('.'));
    !hidden && crate::media::kind(path).is_some()
}

/// Files the viewer pages through with this filter.
fn is_shown(path: &Path, show: Show) -> bool {
    match (crate::media::kind(path), show) {
        (None, _) => false,
        (Some(_), Show::All) => true,
        (Some(kind), Show::ImagesOnly) => kind == crate::media::Kind::Image,
    }
}

/// One listed file with what it is sorted by.
struct Item {
    path: PathBuf,
    name: String,
    /// Modification time or size (only read when sorting by them).
    number: u128,
}

impl Folder {
    /// Lists `dir`. For name and type order only names are read: fast even with thousands
    /// of files. Date and size order read each file's metadata as well.
    pub fn scan(dir: &Path, order: Order) -> std::io::Result<Self> {
        let needs_metadata = matches!(order.by, SortBy::Date | SortBy::Size);
        let mut sidecars = HashSet::new();
        let mut items: Vec<Item> = std::fs::read_dir(dir)?
            .filter_map(|e| e.ok())
            .filter_map(|e| {
                let path = e.path();
                let hidden = path
                    .file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with('.'));
                if !hidden
                    && path
                        .extension()
                        .is_some_and(|x| x.eq_ignore_ascii_case("xmp"))
                {
                    sidecars.insert(lower_name(&path.with_extension("")));
                }
                if hidden || !is_shown(&path, order.show) {
                    return None;
                }
                let number = if needs_metadata {
                    let meta = e.metadata().ok();
                    match order.by {
                        SortBy::Size => meta.map_or(0, |m| u128::from(m.len())),
                        _ => meta
                            .and_then(|m| m.modified().ok())
                            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                            .map_or(0, |d| d.as_nanos()),
                    }
                } else {
                    0
                };
                Some(Item {
                    name: sort_key(&path),
                    path,
                    number,
                })
            })
            .collect();
        items.sort_by(|a, b| compare(a, b, order.by));
        if order.descending {
            items.reverse();
        }
        Ok(Self {
            entries: items.into_iter().map(|i| i.path).collect(),
            view: None,
            view_revision: next_revision(),
            mixed: false,
            revision: next_revision(),
            sidecars: Some(sidecars),
        })
    }

    /// A "virtual folder": the given files (from anywhere), sorted by `order`. The files
    /// that are not there any more are left out.
    pub fn from_list(paths: Vec<PathBuf>, order: Order) -> Self {
        let needs_metadata = matches!(order.by, SortBy::Date | SortBy::Size);
        let mut items: Vec<Item> = paths
            .into_iter()
            .filter_map(|path| {
                let meta = std::fs::symlink_metadata(&path).ok()?;
                let number = match order.by {
                    SortBy::Size => u128::from(meta.len()),
                    SortBy::Date if needs_metadata => meta
                        .modified()
                        .ok()
                        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                        .map_or(0, |d| d.as_nanos()),
                    _ => 0,
                };
                Some(Item {
                    name: sort_key(&path),
                    path,
                    number,
                })
            })
            .collect();
        items.sort_by(|a, b| compare(a, b, order.by).then_with(|| a.path.cmp(&b.path)));
        if order.descending {
            items.reverse();
        }
        Self {
            entries: items.into_iter().map(|i| i.path).collect(),
            view: None,
            view_revision: next_revision(),
            mixed: true,
            revision: next_revision(),
            sidecars: None,
        }
    }

    /// Changes with the files of the folder, not with the filter.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Changes with what `paths` gives.
    pub fn view_revision(&self) -> u64 {
        self.view_revision
    }

    /// The files changed: both revisions move on.
    fn touched(&mut self) {
        self.revision = next_revision();
        self.view_revision = self.revision;
    }

    /// Whether the list mixes files of several folders (search results).
    pub fn is_mixed(&self) -> bool {
        self.mixed
    }

    /// The list is from an earlier listing: its knowledge of `.xmp` files is old.
    pub fn forget_sidecars(&mut self) {
        self.sidecars = None;
    }

    /// Whether `path` had a `.xmp` file when the folder was listed; `None`: unknown.
    pub fn sidecar_hint(&self, path: &Path) -> Option<bool> {
        Some(self.sidecars.as_ref()?.contains(&lower_name(path)))
    }

    /// Sorts the list again (and drops the files that are gone).
    pub fn resort(&mut self, order: Order, keep: Option<&Path>, status: &Status) {
        let mut sorted = Self::from_list(self.entries.clone(), order);
        sorted.carry_filter(self, keep, status);
        *self = sorted;
    }

    /// Lists the folder of `file` on a background thread.
    pub fn scan_in_background(file: &Path, order: Order) -> Receiver<Folder> {
        let (tx, rx) = channel();
        let dir = file
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        std::thread::spawn(move || {
            let start = std::time::Instant::now();
            match Folder::scan(&dir, order) {
                Ok(folder) => {
                    log::info!(
                        "folder {}: {} images in {:.1} ms",
                        dir.display(),
                        folder.len(),
                        start.elapsed().as_secs_f64() * 1000.0
                    );
                    let _ = tx.send(folder);
                    crate::wake::wake();
                }
                Err(e) => log::warn!("folder scan failed {}: {e}", dir.display()),
            }
        });
        rx
    }

    /// Takes `path` out of the list (it was moved away). Returns its old position in
    /// `paths`, if it was there.
    pub fn remove(&mut self, path: &Path) -> Option<usize> {
        let index = self.index_of(path);
        let gone = match index {
            Some(i) => self.paths()[i].clone(),
            None => path.to_path_buf(),
        };
        self.remove_many(&HashSet::from([gone]));
        index
    }

    /// `old` was renamed to `new`: same position until the next listing.
    pub fn rename_entry(&mut self, old: &Path, new: PathBuf) {
        if let Some(i) = self.position(&self.entries, old) {
            let old = self.entries[i].clone();
            self.rename_many(&std::collections::HashMap::from([(old, new)]));
        }
    }

    /// Gives many entries new names at once (a swap works); the order stays until the
    /// folder is listed again.
    pub fn rename_many(&mut self, map: &std::collections::HashMap<PathBuf, PathBuf>) {
        let view = self.view.as_mut();
        let (shown, pins) = match view {
            Some(v) => (Some(&mut v.paths), Some(&mut v.pins)),
            None => (None, None),
        };
        for entry in self.entries.iter_mut().chain(shown.into_iter().flatten()) {
            if let Some(new) = map.get(entry) {
                *entry = new.clone();
            }
        }
        if let Some(pins) = pins {
            *pins = pins
                .iter()
                .map(|p| map.get(p).unwrap_or(p).clone())
                .collect();
        }
        self.touched();
        self.sidecars = None;
    }

    /// The files in order, as filtered.
    pub fn paths(&self) -> &[PathBuf] {
        self.view.as_ref().map_or(&self.entries, |v| &v.paths)
    }

    /// Every file of the folder, filtered or not.
    pub fn all(&self) -> &[PathBuf] {
        &self.entries
    }

    /// Takes many files out of the list at once (they were moved away or trashed).
    pub fn remove_many(&mut self, gone: &std::collections::HashSet<PathBuf>) {
        self.entries.retain(|p| !gone.contains(p));
        if let Some(view) = self.view.as_mut() {
            view.paths.retain(|p| !gone.contains(p));
            view.pins.retain(|p| !gone.contains(p));
        }
        self.touched();
    }

    pub fn len(&self) -> usize {
        self.paths().len()
    }

    pub fn get(&self, index: usize) -> Option<&PathBuf> {
        self.paths().get(index)
    }

    /// Position of `file` in the folder (compared by normalized name).
    pub fn index_of(&self, file: &Path) -> Option<usize> {
        self.position(self.paths(), file)
    }

    fn position(&self, list: &[PathBuf], file: &Path) -> Option<usize> {
        if let Some(i) = list.iter().position(|p| p == file) {
            return Some(i);
        }
        if self.mixed {
            return None;
        }
        let key = sort_key(file);
        list.iter().position(|p| sort_key(p) == key)
    }

    /// Index after stepping `delta` from `index`; wraps around at the ends if `wrap`.
    pub fn step(&self, index: usize, delta: isize, wrap: bool) -> Option<usize> {
        let len = self.len() as isize;
        if len == 0 {
            return None;
        }
        let target = index as isize + delta;
        if (0..len).contains(&target) {
            Some(target as usize)
        } else if wrap {
            Some(target.rem_euclid(len) as usize)
        } else {
            None
        }
    }
}

/// Order of two items; ties (same date, size or type) fall back to the name.
fn compare(a: &Item, b: &Item, by: SortBy) -> Ordering {
    let by_name = || natural_cmp(&a.name, &b.name);
    match by {
        SortBy::Name => by_name(),
        SortBy::Date | SortBy::Size => a.number.cmp(&b.number).then_with(by_name),
        SortBy::Type => extension(&a.name)
            .cmp(extension(&b.name))
            .then_with(by_name),
    }
}

fn extension(name: &str) -> &str {
    name.rsplit_once('.').map_or("", |(_, ext)| ext)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(names: &[&str]) -> Folder {
        let mut entries: Vec<(String, PathBuf)> = names
            .iter()
            .map(|n| PathBuf::from(format!("/x/{n}")))
            .map(|p| (sort_key(&p), p))
            .collect();
        entries.sort_by(|a, b| natural_cmp(&a.0, &b.0));
        Folder {
            entries: entries.into_iter().map(|(_, p)| p).collect(),
            view: None,
            view_revision: 0,
            mixed: false,
            revision: 0,
            sidecars: None,
        }
    }

    #[test]
    fn the_listing_notes_sidecars_and_every_change_gets_a_revision() {
        let dir = crate::files::tests::test_dir("folder-sidecars");
        for name in ["a.jpg", "A.JPG.XMP", "b.jpg", "c.png.xmp"] {
            std::fs::write(dir.join(name), b"1").unwrap();
        }
        let mut f = Folder::scan(&dir, Order::default()).unwrap();
        assert_eq!(f.len(), 2);
        assert_eq!(f.sidecar_hint(&dir.join("a.jpg")), Some(true));
        assert_eq!(f.sidecar_hint(&dir.join("b.jpg")), Some(false));
        let listed = f.revision();
        f.rename_entry(&dir.join("b.jpg"), dir.join("z.jpg"));
        assert_ne!(f.revision(), listed);
        // After a rename the listing cannot tell any more.
        assert_eq!(f.sidecar_hint(&dir.join("a.jpg")), None);
        let renamed = f.revision();
        f.remove(&dir.join("a.jpg"));
        assert_ne!(f.revision(), renamed);
    }

    #[test]
    fn index_of_prefers_the_exact_name() {
        let f = folder(&["A.jpg", "a.jpg", "\u{e9}.png"]);
        let at = |n: &str| f.index_of(Path::new(&format!("/x/{n}"))).unwrap();
        assert_eq!(f.entries[at("A.jpg")], Path::new("/x/A.jpg"));
        assert_eq!(f.entries[at("a.jpg")], Path::new("/x/a.jpg"));
        // Not there exactly: the normalized spelling (decomposed e + accent) is found.
        assert_eq!(f.entries[at("e\u{301}.png")], Path::new("/x/\u{e9}.png"));
        assert_eq!(f.index_of(Path::new("/x/none.png")), None);
    }

    fn names(f: &Folder) -> Vec<String> {
        f.entries
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn natural_and_case_insensitive_order() {
        let f = folder(&["kep10.jpg", "Kep2.jpg", "kep1.jpg", "a.png"]);
        assert_eq!(names(&f), ["a.png", "kep1.jpg", "Kep2.jpg", "kep10.jpg"]);
    }

    #[test]
    fn virtual_folder_keeps_same_names_apart_and_drops_gone_files() {
        let dir = crate::files::tests::test_dir("virtual");
        let (a, b) = (dir.join("a"), dir.join("b"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        let files = [a.join("x.jpg"), b.join("x.jpg"), b.join("c.jpg")];
        for f in &files {
            std::fs::write(f, b"1").unwrap();
        }
        let order = Order::default();
        let mut list = files.to_vec();
        list.push(dir.join("gone.jpg"));
        let mut f = Folder::from_list(list, order);
        assert_eq!(f.len(), 3);
        assert_eq!(f.get(0), Some(&files[2])); // c.jpg first
        assert_eq!(f.index_of(&files[0]), Some(1));
        assert_eq!(f.index_of(&files[1]), Some(2));
        std::fs::remove_file(&files[0]).unwrap();
        f.resort(order, None, &|_| None);
        assert_eq!(f.len(), 2);
        assert_eq!(f.index_of(&files[1]), Some(1));
    }

    #[test]
    fn nfd_and_nfc_names_are_the_same_file() {
        let f = folder(&["\u{151}z.jpg"]); // "o with double acute" + "z", in NFC
        assert_eq!(f.index_of(Path::new("/x/o\u{30b}z.jpg")), Some(0)); // NFD form, as from Finder
    }

    #[test]
    fn sorts_by_type_size_and_date_and_filters() {
        let dir = crate::files::tests::test_dir("sort");
        // name, size, age in seconds
        for (name, size, age) in [
            ("b.png", 30, 1),
            ("a.jpg", 10, 3),
            ("c.jpg", 20, 2),
            ("d.mp4", 5, 4),
        ] {
            let p = dir.join(name);
            std::fs::write(&p, vec![0u8; size]).unwrap();
            let t = std::time::SystemTime::now() - std::time::Duration::from_secs(age * 100);
            std::fs::File::options()
                .write(true)
                .open(&p)
                .unwrap()
                .set_modified(t)
                .unwrap();
        }
        let list = |by, descending, show| {
            names(
                &Folder::scan(
                    &dir,
                    Order {
                        by,
                        descending,
                        show,
                    },
                )
                .unwrap(),
            )
            .join(" ")
        };
        assert_eq!(
            list(SortBy::Name, false, Show::All),
            "a.jpg b.png c.jpg d.mp4"
        );
        assert_eq!(
            list(SortBy::Name, true, Show::All),
            "d.mp4 c.jpg b.png a.jpg"
        );
        assert_eq!(
            list(SortBy::Type, false, Show::All),
            "a.jpg c.jpg d.mp4 b.png"
        );
        assert_eq!(
            list(SortBy::Size, false, Show::All),
            "d.mp4 a.jpg c.jpg b.png"
        );
        assert_eq!(
            list(SortBy::Date, false, Show::All),
            "d.mp4 a.jpg c.jpg b.png"
        );
        assert_eq!(
            list(SortBy::Date, true, Show::ImagesOnly),
            "b.png c.jpg a.jpg"
        );
    }

    #[test]
    fn stepping_wraps_or_stops() {
        let f = folder(&["a.jpg", "b.jpg", "c.jpg"]);
        assert_eq!(f.step(2, 1, true), Some(0));
        assert_eq!(f.step(0, -1, true), Some(2));
        assert_eq!(f.step(2, 1, false), None);
        assert_eq!(f.step(1, 1, false), Some(2));
    }

    #[test]
    fn scan_lists_only_images_of_the_test_folder() {
        let dir = crate::test_data().join("kepek/sok-fajl");
        let f =
            Folder::scan(&dir, Order::default()).expect("run python3 scripts/make_test_images.py");
        assert_eq!(f.len(), 2000);
        assert!(f.get(1).unwrap().ends_with("kep2.jpg"));
        assert!(f.get(9).unwrap().ends_with("kep10.jpg"));
    }
}
