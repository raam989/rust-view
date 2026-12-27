//! File operations on the shown file: trash, rename, copy and move, with undo.
//!
//! Nothing here deletes a file for good: "delete" means the Trash, and every write goes to
//! a temporary file first that is renamed into place (a half-written file never appears).

pub mod batch;
pub mod lossless;
pub mod marks;
pub mod purge;
pub mod watch;

use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// A finished operation that can be taken back.
#[derive(Debug, Clone, PartialEq)]
pub enum Undo {
    /// Moved to the Trash; `trashed` is where it is now, `sidecar` where its `.xmp` went.
    Trashed {
        original: PathBuf,
        trashed: PathBuf,
        sidecar: Option<PathBuf>,
    },
    /// Renamed or moved to another folder.
    Moved { from: PathBuf, to: PathBuf },
    /// Files turned on disk; undone by turning them by `op` (the inverse) again.
    Turned {
        files: Vec<PathBuf>,
        op: crate::decode::Orientation,
        keep_date: bool,
    },
    /// JPEGs turned upright by their EXIF orientation; undone by turning them back and
    /// writing the old orientation value (per file) again.
    AutoRotated {
        files: Vec<(PathBuf, crate::decode::Orientation)>,
        keep_date: bool,
    },
    /// EXIF dates changed in place; undone by writing the old texts (and mtime) back.
    ExifDates(Vec<batch::DateRestore>),
    /// IPTC fields changed; undone by putting the old APP13 segment (and mtime) back.
    Iptc(Vec<batch::IptcRestore>),
    /// Many files renamed together (a name pattern); `(from, to)` pairs. Undone as one
    /// two-phase set, so swapped names (a <-> b) can be put back.
    RenamedSet(Vec<(PathBuf, PathBuf)>),
    /// Favourite / rejected marks changed.
    Marks(Vec<marks::MarkRestore>),
    /// Several steps taken back together (a batch on the grid's selection).
    Group(Vec<Undo>),
}

/// What an undo achieved: a file that was put back, and how many could not be.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reverted {
    pub path: PathBuf,
    /// Files of a batch that could not be put back (0 for a single file).
    pub failed: usize,
}

impl Undo {
    /// Puts the file back. Returns its path again. Never overwrites: if something else has
    /// taken the old name in the meantime, it fails.
    #[cfg(test)]
    pub fn undo(&self) -> io::Result<PathBuf> {
        self.undo_counted().map(|r| r.path)
    }

    /// Like `undo`, and tells how many files of a batch could not be put back. An error
    /// means that nothing at all was undone.
    pub fn undo_counted(&self) -> io::Result<Reverted> {
        let (now, back, sidecar) = match self {
            Undo::Trashed {
                original,
                trashed,
                sidecar,
            } => {
                let sidecar = sidecar.clone().filter(|s| {
                    let there = present(s);
                    if !there {
                        log::warn!("the trashed sidecar is gone: {}", s.display());
                    }
                    there
                });
                (trashed, original, sidecar)
            }
            Undo::Moved { from, to } => (to, from, existing_sidecar(to)),
            Undo::Marks(items) => {
                return counted(items.iter().map(|i| (&i.path, i.undo())));
            }
            Undo::Turned {
                files,
                op,
                keep_date,
            } => {
                return counted(files.iter().map(|f| {
                    (
                        f,
                        batch::turn_file(f, *op, *keep_date)
                            .map(drop)
                            .map_err(|e| e.to_string()),
                    )
                }));
            }
            Undo::AutoRotated { files, keep_date } => {
                return counted(
                    files
                        .iter()
                        .map(|(f, old)| (f, batch::unrotate_file(f, *old, *keep_date))),
                );
            }
            Undo::ExifDates(items) => {
                return counted(items.iter().map(|i| (&i.path, i.undo())));
            }
            Undo::Iptc(items) => {
                return counted(items.iter().map(|i| (&i.path, i.undo())));
            }
            Undo::RenamedSet(pairs) => {
                let back: Vec<_> = pairs.iter().map(|(f, t)| (t.clone(), f.clone())).collect();
                let all = with_sidecar_pairs(&back)?;
                rename_set(&all, &rename_no_replace, None)
                    .map_err(|f| io::Error::other(f.error))?;
                let path = pairs
                    .first()
                    .map(|(f, _)| f.clone())
                    .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
                return Ok(Reverted { path, failed: 0 });
            }
            Undo::Group(steps) => {
                let mut first_ok = None;
                let mut first_err = None;
                let mut failed = 0;
                for step in steps.iter().rev() {
                    match step.undo_counted() {
                        Ok(r) => {
                            failed += r.failed;
                            first_ok = Some(r.path);
                        }
                        Err(e) => {
                            log::warn!("group undo step failed: {e}");
                            failed += 1;
                            first_err.get_or_insert(e);
                        }
                    }
                }
                return match first_ok {
                    Some(path) => Ok(Reverted { path, failed }),
                    None => {
                        Err(first_err.unwrap_or_else(|| io::Error::from(io::ErrorKind::NotFound)))
                    }
                };
            }
        };
        move_pair(now, back, sidecar.as_deref(), &move_file)?;
        Ok(Reverted {
            path: back.clone(),
            failed: 0,
        })
    }
}

/// The first file that went well and the number of failures; an error (the first one) only
/// if nothing went well (a batch undo is not all or nothing).
fn counted<'a>(
    results: impl Iterator<Item = (&'a PathBuf, Result<(), String>)>,
) -> io::Result<Reverted> {
    let mut first_ok = None;
    let mut first_err = None;
    let mut failed = 0;
    for (path, result) in results {
        match result {
            Ok(()) => {
                first_ok.get_or_insert_with(|| path.clone());
            }
            Err(e) => {
                failed += 1;
                first_err.get_or_insert_with(|| io::Error::other(e));
            }
        }
    }
    match first_ok {
        Some(path) => Ok(Reverted { path, failed }),
        None => Err(first_err.unwrap_or_else(|| io::Error::from(io::ErrorKind::NotFound))),
    }
}

impl Undo {
    /// The files this step touches (their paths before and after), to refresh thumbnails
    /// and caches.
    pub fn paths(&self) -> Vec<PathBuf> {
        match self {
            Undo::Trashed { original, .. } => vec![original.clone()],
            Undo::Moved { from, to } => vec![from.clone(), to.clone()],
            Undo::Turned { files, .. } => files.clone(),
            Undo::AutoRotated { files, .. } => files.iter().map(|(f, _)| f.clone()).collect(),
            Undo::ExifDates(items) => items.iter().map(|i| i.path.clone()).collect(),
            Undo::Iptc(items) => items.iter().map(|i| i.path.clone()).collect(),
            Undo::RenamedSet(pairs) => pairs
                .iter()
                .flat_map(|(f, t)| [f.clone(), t.clone()])
                .collect(),
            Undo::Marks(items) => items.iter().map(|i| i.path.clone()).collect(),
            Undo::Group(steps) => steps.iter().flat_map(Undo::paths).collect(),
        }
    }
}

/// Whether something is at `path`, even a broken symlink.
fn present(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok()
}

/// The `.xmp` file that travels with `path`, if there is one.
fn existing_sidecar(path: &Path) -> Option<PathBuf> {
    Some(marks::sidecar_path(path)).filter(|s| marks::has_sidecar_at(s))
}

/// Whether the name is in use for a new picture: by a file, or by a `.xmp` left or kept
/// there, whose mark the newcomer would adopt.
pub fn taken(path: &Path) -> bool {
    path.exists() || present(&marks::sidecar_path(path))
}

/// Moves the picture `from` to `to` and `sidecar` (if any) next to it, with `mover`: both
/// or neither. Never over another file (a change of case only is fine).
fn move_pair(
    from: &Path,
    to: &Path,
    sidecar: Option<&Path>,
    mover: &dyn Fn(&Path, &Path) -> io::Result<()>,
) -> io::Result<()> {
    let to_sidecar = marks::sidecar_path(to);
    let picture_taken = to.exists() && !crate::platform::same_file(from, to);
    let sidecar_taken = present(&to_sidecar)
        && !sidecar.is_some_and(|s| crate::platform::same_file(s, &to_sidecar));
    if picture_taken || sidecar_taken {
        return Err(io::Error::from(io::ErrorKind::AlreadyExists));
    }
    mover(from, to)?;
    if let Some(sidecar) = sidecar
        && let Err(e) = mover(sidecar, &to_sidecar)
    {
        if let Err(back) = mover(to, from) {
            log::error!(
                "{} is left without its {}: {back}",
                to.display(),
                sidecar.display()
            );
        }
        return Err(e);
    }
    Ok(())
}

/// `pairs` of a rename set, followed by those of their sidecars. Fails if a target's
/// sidecar name is held by a `.xmp` that does not move away with the set.
pub fn with_sidecar_pairs(pairs: &[(PathBuf, PathBuf)]) -> io::Result<Vec<(PathBuf, PathBuf)>> {
    let leaving: Vec<(PathBuf, PathBuf)> = pairs
        .iter()
        .filter_map(|(from, to)| Some((existing_sidecar(from)?, marks::sidecar_path(to))))
        .collect();
    for (_, to) in pairs {
        let sidecar = marks::sidecar_path(to);
        if present(&sidecar)
            && !leaving
                .iter()
                .any(|(f, _)| crate::platform::same_file(f, &sidecar))
        {
            return Err(io::Error::from(io::ErrorKind::AlreadyExists));
        }
    }
    Ok(pairs.iter().cloned().chain(leaving).collect())
}

/// Moves `path` and its sidecar to the Trash. `trash` does the actual work (the platform's
/// Trash, or a fake one in tests); it returns where a file went, if it can be put back.
pub fn trash(
    path: &Path,
    trash: impl Fn(&Path) -> io::Result<Option<PathBuf>>,
) -> io::Result<Option<Undo>> {
    let sidecar = existing_sidecar(path);
    let trashed = trash(path)?;
    let trashed_sidecar = match &sidecar {
        None => None,
        Some(sidecar) => match trash(sidecar) {
            Ok(to) => to,
            Err(e) => {
                let back = match &trashed {
                    Some(trashed) => move_file(trashed, path).map_err(|e| e.to_string()),
                    None => Err("the Trash cannot give files back".to_owned()),
                };
                if let Err(back) = back {
                    log::error!(
                        "{} is in the Trash without its {}: {back}",
                        path.display(),
                        sidecar.display()
                    );
                }
                return Err(e);
            }
        },
    };
    log::info!("trashed {} -> {trashed:?}", path.display());
    Ok(trashed.map(|trashed| Undo::Trashed {
        original: path.to_path_buf(),
        trashed,
        sidecar: trashed_sidecar,
    }))
}

/// Why a new name is not usable.
#[derive(Debug, PartialEq)]
pub enum NameError {
    Empty,
    /// Contains a path separator or a character the file system refuses.
    Invalid,
    /// Another file already has this name.
    Exists,
}

impl NameError {
    pub fn key(&self) -> &'static str {
        match self {
            NameError::Empty => "files.name_empty",
            NameError::Invalid => "files.name_invalid",
            NameError::Exists => "files.name_exists",
        }
    }
}

/// Checks a new file name for `path` and returns the new full path.
pub fn check_new_name(path: &Path, name: &str) -> Result<PathBuf, NameError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(NameError::Empty);
    }
    let bad = |c: char| {
        matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control()
    };
    if name == "." || name == ".." || name.chars().any(bad) {
        return Err(NameError::Invalid);
    }
    let target = path.with_file_name(name);
    let sidecar = marks::sidecar_path(&target);
    let picture_taken = target.exists() && !crate::platform::same_file(path, &target);
    let sidecar_taken =
        present(&sidecar) && !crate::platform::same_file(&marks::sidecar_path(path), &sidecar);
    // The unchanged name is always fine.
    if target != path && (picture_taken || sidecar_taken) {
        return Err(NameError::Exists);
    }
    Ok(target)
}

/// Renames `path` to `name` in the same folder.
pub fn rename(path: &Path, name: &str) -> Result<Undo, RenameError> {
    let target = check_new_name(path, name).map_err(RenameError::Name)?;
    let sidecar = existing_sidecar(path);
    move_pair(path, &target, sidecar.as_deref(), &rename_no_replace).map_err(|e| {
        match e.kind() {
            io::ErrorKind::AlreadyExists => RenameError::Name(NameError::Exists),
            _ => RenameError::Io(e),
        }
    })?;
    log::info!("renamed {} -> {}", path.display(), target.display());
    Ok(Undo::Moved {
        from: path.to_path_buf(),
        to: target,
    })
}

#[derive(Debug)]
pub enum RenameError {
    Name(NameError),
    Io(io::Error),
}

/// A free name for `name` in `dir`: "kep.jpg", else "kep (2).jpg", "kep (3).jpg"...
/// `exists` tells whether a path is taken (the disk, or a list in tests).
pub fn free_name(dir: &Path, name: &str, exists: impl Fn(&Path) -> bool) -> PathBuf {
    let first = dir.join(name);
    if !exists(&first) {
        return first;
    }
    let as_path = Path::new(name);
    let stem = as_path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let ext = as_path
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    (2..)
        .map(|n| dir.join(format!("{stem} ({n}){ext}")))
        .find(|p| !exists(p))
        .expect("some number is free")
}

/// Copies `path` and its sidecar into `dir` (a free name if taken). Returns the new file.
pub fn copy_to(path: &Path, dir: &Path) -> io::Result<PathBuf> {
    let name = file_name(path)?;
    let target = free_name(dir, &name, taken);
    copy_pair(path, &target, existing_sidecar(path).as_deref(), &copy_file)?;
    log::info!("copied {} -> {}", path.display(), target.display());
    Ok(target)
}

/// Copies the picture and `sidecar` (if any) with `copier`: both or neither.
fn copy_pair(
    from: &Path,
    to: &Path,
    sidecar: Option<&Path>,
    copier: &dyn Fn(&Path, &Path) -> io::Result<()>,
) -> io::Result<()> {
    copier(from, to)?;
    if let Some(sidecar) = sidecar
        && let Err(e) = copier(sidecar, &marks::sidecar_path(to))
    {
        // Our own fresh copy: removing it loses nothing.
        if let Err(back) = std::fs::remove_file(to) {
            log::error!(
                "{} is left without its {}: {back}",
                to.display(),
                sidecar.display()
            );
        }
        return Err(e);
    }
    Ok(())
}

/// Moves `path` and its sidecar into `dir` (a free name if taken).
pub fn move_to(path: &Path, dir: &Path) -> io::Result<Undo> {
    let name = file_name(path)?;
    let target = free_name(dir, &name, taken);
    move_pair(path, &target, existing_sidecar(path).as_deref(), &move_file)?;
    log::info!("moved {} -> {}", path.display(), target.display());
    Ok(Undo::Moved {
        from: path.to_path_buf(),
        to: target,
    })
}

fn file_name(path: &Path) -> io::Result<String> {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))
}

/// A fresh temporary name next to `target` used while writing it (hidden, so the viewer
/// and the Finder do not list it). Every call returns a different name (process id and a
/// counter), so two writers of the same target never share a temporary file.
pub fn temp_path(target: &Path) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    const SUFFIX: &str = ".rustview-tmp";
    /// Most file systems allow 255 bytes per name.
    const MAX_NAME: usize = 255;
    let unique = format!(
        ".{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    let name = target
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let room = MAX_NAME - 1 - SUFFIX.len() - unique.len();
    let name = if name.len() <= room {
        name
    } else {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        name.hash(&mut h);
        let id = format!("-{:08x}", h.finish() as u32);
        let mut cut = room - id.len();
        while !name.is_char_boundary(cut) {
            cut -= 1;
        }
        format!("{}{id}", &name[..cut])
    };
    target.with_file_name(format!(".{name}{unique}{SUFFIX}"))
}

/// The file name of `path` as text (empty if it has none). The one place that turns a name
/// into a `String` for the UI and the log.
pub fn name_of(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// What `write_atomic` does when the target exists already.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriteMode {
    /// Replace it (rename over).
    Replace,
    /// Fail with `AlreadyExists`; the existing file is never touched.
    NoReplace,
}

/// How `write_atomic` finishes the file. All the extras are best effort: a disk that
/// cannot do them (NAS, SMB) only costs a warning in the log.
#[derive(Clone, Debug)]
pub struct WriteOptions {
    pub mode: WriteMode,
    /// Flush to the disk before the rename (on a Mac `F_FULLFSYNC`, often unsupported on NAS).
    pub sync: bool,
    pub permissions: Option<std::fs::Permissions>,
    pub mtime: Option<SystemTime>,
    /// Copy the Finder tags (xattrs) and ACL of this file onto the new one (macOS).
    pub attributes_from: Option<PathBuf>,
}

impl WriteOptions {
    pub fn new(mode: WriteMode) -> Self {
        Self {
            mode,
            sync: false,
            permissions: None,
            mtime: None,
            attributes_from: None,
        }
    }
}

/// Writes a file safely: `fill` writes the content into a unique hidden temporary file
/// (opened with `create_new`, so no other writer's file is ever reused), the extras of
/// `options` are applied, then it is renamed to `target`. On any error the temporary file
/// is removed.
pub fn write_atomic(
    target: &Path,
    options: &WriteOptions,
    fill: impl FnOnce(&mut std::fs::File) -> io::Result<()>,
) -> io::Result<()> {
    let tmp = temp_path(target);
    let result = (|| {
        let mut file = std::fs::File::create_new(&tmp)?;
        fill(&mut file)?;
        let optional = [
            (
                "tags",
                match &options.attributes_from {
                    Some(from) => crate::platform::copy_attributes(from, &tmp),
                    None => Ok(()),
                },
            ),
            (
                "sync",
                if options.sync {
                    file.sync_all()
                } else {
                    Ok(())
                },
            ),
            (
                "permissions",
                match &options.permissions {
                    Some(p) => file.set_permissions(p.clone()),
                    None => Ok(()),
                },
            ),
            (
                "date",
                match options.mtime {
                    Some(t) => file.set_modified(t),
                    None => Ok(()),
                },
            ),
        ];
        for (what, r) in optional {
            if let Err(e) = r {
                log::warn!("{what} not kept for {}: {e}", target.display());
            }
        }
        drop(file);
        match options.mode {
            WriteMode::Replace => rename_keeping_date(&tmp, target),
            WriteMode::NoReplace => rename_no_replace(&tmp, target),
        }
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// `write_atomic` for bytes already in memory.
pub fn write_atomic_bytes(target: &Path, bytes: &[u8], options: &WriteOptions) -> io::Result<()> {
    write_atomic(target, options, |f| io::Write::write_all(f, bytes))
}

/// Renames `from` to `to` (replacing it) and puts the modification date back if the disk
/// changed it.
fn rename_keeping_date(from: &Path, to: &Path) -> io::Result<()> {
    let date = std::fs::metadata(from).and_then(|m| m.modified()).ok();
    std::fs::rename(from, to)?;
    if let Some(date) = date
        && let Err(e) = restore_date(to, date)
    {
        log::warn!("date not kept for {}: {e}", to.display());
    }
    Ok(())
}

/// Sets the modification date of `path` to `date` unless it is (nearly) that already.
fn restore_date(path: &Path, date: SystemTime) -> io::Result<()> {
    let now = std::fs::metadata(path)?.modified()?;
    let off = now
        .duration_since(date)
        .unwrap_or_else(|earlier| earlier.duration());
    // Some disks store dates in steps of two seconds.
    if off <= std::time::Duration::from_secs(2) {
        return Ok(());
    }
    // A write-protected file can still have its date set through a read-only handle.
    std::fs::File::options()
        .write(true)
        .open(path)
        .or_else(|_| std::fs::File::open(path))?
        .set_modified(date)
}

/// Renames `from` to `to`, but never over an existing file (`AlreadyExists`). Only the
/// case of the name may change on a case-insensitive disk.
pub fn rename_no_replace(from: &Path, to: &Path) -> io::Result<()> {
    if to.exists() {
        if crate::platform::same_file(from, to) {
            return rename_keeping_date(from, to);
        }
        return Err(io::Error::from(io::ErrorKind::AlreadyExists));
    }
    match std::fs::hard_link(from, to) {
        Ok(()) => {
            if let Err(e) = std::fs::remove_file(from) {
                let _ = std::fs::remove_file(to);
                return Err(e);
            }
            Ok(())
        }
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::AlreadyExists
                    | io::ErrorKind::CrossesDevices
                    | io::ErrorKind::NotFound
            ) =>
        {
            Err(e)
        }
        Err(e) => {
            log::debug!("no hard link on this disk ({e}), plain rename");
            rename_keeping_date(from, to)
        }
    }
}

/// Why `rename_set` failed.
#[derive(Debug)]
pub struct SetFailure {
    pub error: String,
    pub cancelled: bool,
    /// `(from, to)` pairs that could not be put back: the file is at `to` now.
    pub stuck: Vec<(PathBuf, PathBuf)>,
}

/// Renames every `(from, to)` pair, all or nothing. Phase 1 moves each file to a unique
/// hidden temporary name in its folder, phase 2 gives the final names, so swaps (a <-> b)
/// and chains work. If anything fails, what was moved is put back as far as possible.
/// `rename` does the moving (never replacing; a fake in tests). `cancel` is checked
/// between files of phase 1 only: from phase 2 on the set is finished.
pub fn rename_set(
    pairs: &[(PathBuf, PathBuf)],
    rename: &dyn Fn(&Path, &Path) -> io::Result<()>,
    cancel: Option<&std::sync::atomic::AtomicBool>,
) -> Result<(), SetFailure> {
    use std::sync::atomic::Ordering;
    let temps: Vec<PathBuf> = pairs.iter().map(|(f, _)| temp_path(f)).collect();
    let failure = |error: String, cancelled: bool, at_temp: usize, finished: usize| {
        let mut stuck = Vec::new();
        let mut error = error;
        let lost = |error: &mut String, path: &Path, e: io::Error| {
            *error = format!("{error}; could not put back {}: {e}", path.display());
        };
        let lower = |p: &Path| p.to_string_lossy().to_lowercase();
        let new_names: HashSet<String> = pairs[..finished].iter().map(|p| lower(&p.1)).collect();
        let chained = pairs[..finished]
            .iter()
            .any(|p| new_names.contains(&lower(&p.0)));
        for i in (0..finished).rev() {
            let back = if chained { &temps[i] } else { &pairs[i].0 };
            if let Err(e) = rename(&pairs[i].1, back) {
                lost(&mut error, &pairs[i].1, e);
                stuck.push(pairs[i].clone());
            }
        }
        for i in (0..at_temp).rev() {
            if i < finished && (!chained || stuck.contains(&pairs[i])) {
                continue;
            }
            if let Err(e) = rename(&temps[i], &pairs[i].0) {
                lost(&mut error, &pairs[i].0, e);
                // Better at its new name than at a hidden one.
                if i < finished && rename(&temps[i], &pairs[i].1).is_ok() {
                    stuck.push(pairs[i].clone());
                }
            }
        }
        SetFailure {
            error,
            cancelled,
            stuck,
        }
    };
    for i in 0..pairs.len() {
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            return Err(failure("cancelled".to_owned(), true, i, 0));
        }
        if let Err(e) = rename(&pairs[i].0, &temps[i]) {
            return Err(failure(
                format!("{}: {e}", pairs[i].0.display()),
                false,
                i,
                0,
            ));
        }
    }
    for i in 0..pairs.len() {
        if let Err(e) = rename(&temps[i], &pairs[i].1) {
            return Err(failure(
                format!("{}: {e}", pairs[i].1.display()),
                false,
                pairs.len(),
                i,
            ));
        }
    }
    Ok(())
}

/// Copies to a temporary file, then renames it to `target` (never over an existing file).
/// The modification date goes along, as in the Finder.
fn copy_file(from: &Path, target: &Path) -> io::Result<()> {
    let mut options = WriteOptions::new(WriteMode::NoReplace);
    if let Ok(meta) = std::fs::metadata(from) {
        options.mtime = meta.modified().ok();
        options.permissions = Some(meta.permissions());
    }
    write_atomic(target, &options, |out| {
        io::copy(&mut std::fs::File::open(from)?, out).map(drop)
    })
}

/// Moves a file: a rename on the same disk, else copy and remove the original.
fn move_file(from: &Path, to: &Path) -> io::Result<()> {
    match rename_no_replace(from, to) {
        Err(e) if e.kind() == io::ErrorKind::CrossesDevices => {
            copy_file(from, to)?;
            std::fs::remove_file(from).inspect_err(|_| {
                if std::fs::symlink_metadata(from).is_ok() {
                    let _ = std::fs::remove_file(to);
                }
            })
        }
        other => other,
    }
}

/// Writes `bytes` over `path` safely: temporary file, then rename. Keeps the permissions
/// and, if `keep_date`, the modification date of the old file where the disk allows it.
pub fn replace_contents(path: &Path, bytes: &[u8], keep_date: bool) -> io::Result<()> {
    let resolved;
    let path = if std::fs::symlink_metadata(path)?.is_symlink() {
        resolved = std::fs::canonicalize(path)?;
        resolved.as_path()
    } else {
        path
    };
    let old = std::fs::metadata(path)?;
    let mut options = WriteOptions::new(WriteMode::Replace);
    options.attributes_from = Some(path.to_path_buf());
    options.sync = true;
    options.permissions = Some(old.permissions());
    options.mtime = old.modified().ok().filter(|_| keep_date);
    let result = write_atomic_bytes(path, bytes, &options);
    if let Err(e) = &result {
        log::warn!("writing {} failed: {e}", path.display());
    }
    result
}

/// The backup copy made before the first overwrite: "kep.jpg" -> "kep.orig.jpg".
pub fn backup_path(path: &Path) -> PathBuf {
    let mut stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let ext = path
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    let room = 255usize.saturating_sub(".orig".len() + ext.len());
    if stem.len() > room {
        let mut cut = room;
        while !stem.is_char_boundary(cut) {
            cut -= 1;
        }
        stem.truncate(cut);
    }
    path.with_file_name(format!("{stem}.orig{ext}"))
}

/// Saves `bytes` to `path`: a new file, or over an existing one (atomically, see
/// `replace_contents`). With `backup`, the old file is first copied to `backup_path` -
/// only if that copy does not exist yet, so it always holds the real original.
pub fn write_file(path: &Path, bytes: &[u8], backup: bool, keep_date: bool) -> io::Result<()> {
    if path.exists() {
        let copy = backup_path(path);
        if backup && !copy.exists() {
            copy_file(path, &copy)?;
            log::info!("backup {}", copy.display());
        }
        return replace_contents(path, bytes, keep_date);
    }
    write_atomic_bytes(path, bytes, &WriteOptions::new(WriteMode::NoReplace))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A fresh empty folder for one test.
    pub(crate) fn test_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rustview-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// How many hidden (temporary) files are left in `dir`.
    fn hidden_files(dir: &Path) -> usize {
        std::fs::read_dir(dir)
            .unwrap()
            .filter(|e| {
                e.as_ref()
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .starts_with('.')
            })
            .count()
    }

    #[test]
    fn temp_names_are_unique_and_short_enough() {
        let target = Path::new("/d/a.jpg");
        assert_ne!(temp_path(target), temp_path(target));
        let long = format!("/d/{}.jpg", "é".repeat(126));
        let a = temp_path(Path::new(&long));
        assert!(a.file_name().unwrap().len() <= 255);
        assert!(a.file_name().unwrap().to_string_lossy().starts_with('.'));
    }

    #[test]
    fn write_atomic_modes_and_cleanup() {
        let dir = test_dir("atomic");
        let file = dir.join("a.bin");
        let no_replace = WriteOptions::new(WriteMode::NoReplace);
        write_atomic_bytes(&file, b"one", &no_replace).unwrap();
        let e = write_atomic_bytes(&file, b"two", &no_replace).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read(&file).unwrap(), b"one");
        assert_eq!(
            hidden_files(&dir),
            0,
            "temporary file removed after failure"
        );
        write_atomic_bytes(&file, b"two", &WriteOptions::new(WriteMode::Replace)).unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"two");
        // A failing writer leaves nothing behind and the old content stays.
        let r = write_atomic(&file, &WriteOptions::new(WriteMode::Replace), |_| {
            Err(io::Error::other("boom"))
        });
        assert!(r.is_err());
        assert_eq!(std::fs::read(&file).unwrap(), b"two");
        assert_eq!(hidden_files(&dir), 0);
    }

    #[test]
    fn free_names_count_up() {
        let taken = [PathBuf::from("/d/a.jpg"), PathBuf::from("/d/a (2).jpg")];
        let exists = |p: &Path| taken.iter().any(|t| t == p);
        assert_eq!(
            free_name(Path::new("/d"), "b.jpg", exists),
            PathBuf::from("/d/b.jpg")
        );
        assert_eq!(
            free_name(Path::new("/d"), "a.jpg", exists),
            PathBuf::from("/d/a (3).jpg")
        );
        assert_eq!(
            free_name(Path::new("/d"), "noext", |p| p.ends_with("noext")),
            PathBuf::from("/d/noext (2)")
        );
    }

    #[test]
    fn bad_names_are_refused() {
        let dir = test_dir("names");
        let file = dir.join("a.jpg");
        std::fs::write(&file, b"x").unwrap();
        std::fs::write(dir.join("b.jpg"), b"y").unwrap();
        assert_eq!(check_new_name(&file, "  "), Err(NameError::Empty));
        assert_eq!(check_new_name(&file, "x/y.jpg"), Err(NameError::Invalid));
        assert_eq!(check_new_name(&file, ".."), Err(NameError::Invalid));
        assert_eq!(check_new_name(&file, "b.jpg"), Err(NameError::Exists));
        assert_eq!(check_new_name(&file, " c.jpg "), Ok(dir.join("c.jpg")));
        // Only the case changes: allowed (same file on a case-insensitive disk).
        assert_eq!(check_new_name(&file, "A.jpg"), Ok(dir.join("A.jpg")));
    }

    #[test]
    fn rename_and_undo() {
        let dir = test_dir("rename");
        let file = dir.join("a.jpg");
        std::fs::write(&file, b"x").unwrap();
        let undo = rename(&file, "b.jpg").unwrap();
        assert!(!file.exists() && dir.join("b.jpg").exists());
        assert_eq!(undo.undo().unwrap(), file);
        assert!(file.exists() && !dir.join("b.jpg").exists());
    }

    #[test]
    fn trash_with_fake_trash_and_undo() {
        let dir = test_dir("trash");
        let bin = dir.join("bin");
        std::fs::create_dir(&bin).unwrap();
        let file = dir.join("a.jpg");
        std::fs::write(&file, b"x").unwrap();
        let fake_trash = |p: &Path| {
            let to = bin.join(p.file_name().unwrap());
            std::fs::rename(p, &to).map(|()| Some(to))
        };
        let undo = trash(&file, fake_trash).unwrap().unwrap();
        assert!(!file.exists());
        // Something else took the name meanwhile: undo refuses to overwrite.
        std::fs::write(&file, b"new").unwrap();
        assert!(undo.undo().is_err());
        std::fs::remove_file(&file).unwrap();
        assert_eq!(undo.undo().unwrap(), file);
        assert_eq!(std::fs::read(&file).unwrap(), b"x");
    }

    #[test]
    fn copy_and_move_pick_free_names() {
        let dir = test_dir("copy");
        let other = dir.join("other");
        std::fs::create_dir(&other).unwrap();
        let file = dir.join("a.jpg");
        std::fs::write(&file, b"x").unwrap();
        assert_eq!(copy_to(&file, &other).unwrap(), other.join("a.jpg"));
        assert_eq!(copy_to(&file, &other).unwrap(), other.join("a (2).jpg"));
        let undo = move_to(&file, &other).unwrap();
        assert_eq!(
            undo,
            Undo::Moved {
                from: file.clone(),
                to: other.join("a (3).jpg")
            }
        );
        assert!(!file.exists());
        undo.undo().unwrap();
        assert!(file.exists());
        // No temporary files left behind.
        let hidden = std::fs::read_dir(&other)
            .unwrap()
            .filter(|e| {
                e.as_ref()
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .starts_with('.')
            })
            .count();
        assert_eq!(hidden, 0);
    }

    #[test]
    fn write_file_makes_one_backup_of_the_real_original() {
        let dir = test_dir("write");
        let file = dir.join("kep.jpg");
        write_file(&file, b"one", true, false).unwrap();
        assert!(!backup_path(&file).exists(), "new file: nothing to back up");
        write_file(&file, b"two", true, false).unwrap();
        write_file(&file, b"three", true, false).unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"three");
        assert_eq!(backup_path(&file), dir.join("kep.orig.jpg"));
        assert_eq!(std::fs::read(backup_path(&file)).unwrap(), b"one");
    }

    #[test]
    fn a_date_changed_by_the_disk_is_put_back() {
        let dir = test_dir("restore-date");
        let file = dir.join("a.jpg");
        std::fs::write(&file, b"x").unwrap();
        let read = |p: &Path| std::fs::metadata(p).unwrap().modified().unwrap();
        let date = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
        // As after a rename on a NAS that sets it to now.
        restore_date(&file, date).unwrap();
        assert_eq!(read(&file), date);
        // Within the two seconds of a coarse disk: left alone.
        restore_date(&file, date + std::time::Duration::from_secs(1)).unwrap();
        assert_eq!(read(&file), date);
        // Also for a write-protected file.
        let mut permissions = std::fs::metadata(&file).unwrap().permissions();
        permissions.set_readonly(true);
        std::fs::set_permissions(&file, permissions).unwrap();
        #[cfg(unix)]
        {
            let later = date + std::time::Duration::from_secs(100);
            restore_date(&file, later).unwrap();
            assert_eq!(read(&file), later);
            restore_date(&file, date).unwrap();
        }
        // A copy and a rename keep it.
        copy_file(&file, &dir.join("b.jpg")).unwrap();
        assert_eq!(read(&dir.join("b.jpg")), date);
        rename_no_replace(&file, &dir.join("c.jpg")).unwrap();
        assert_eq!(read(&dir.join("c.jpg")), date);
    }

    #[test]
    fn replace_keeps_the_date() {
        let dir = test_dir("replace");
        let file = dir.join("a.jpg");
        std::fs::write(&file, b"old").unwrap();
        let date =
            std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
        std::fs::File::options()
            .write(true)
            .open(&file)
            .unwrap()
            .set_modified(date)
            .unwrap();
        replace_contents(&file, b"new", true).unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"new");
        assert_eq!(std::fs::metadata(&file).unwrap().modified().unwrap(), date);
        assert_eq!(hidden_files(&dir), 0);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn replace_keeps_finder_tags_and_other_xattrs() {
        let dir = test_dir("xattr");
        let file = dir.join("a.jpg");
        std::fs::write(&file, b"old").unwrap();
        let set = std::process::Command::new("xattr")
            .args(["-w", "com.rustview.test", "tagged"])
            .arg(&file)
            .status()
            .unwrap();
        assert!(set.success());
        replace_contents(&file, b"new", false).unwrap();
        let got = std::process::Command::new("xattr")
            .args(["-p", "com.rustview.test"])
            .arg(&file)
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&got.stdout).trim(), "tagged");
        assert_eq!(std::fs::read(&file).unwrap(), b"new");
    }

    #[cfg(unix)]
    #[test]
    fn replacing_through_a_symlink_writes_the_target_and_keeps_the_link() {
        let dir = test_dir("symlink");
        let real = dir.join("real.jpg");
        let link = dir.join("link.jpg");
        std::fs::write(&real, b"old").unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        replace_contents(&link, b"new", false).unwrap();
        assert!(std::fs::symlink_metadata(&link).unwrap().is_symlink());
        assert_eq!(std::fs::read(&real).unwrap(), b"new");
        assert_eq!(hidden_files(&dir), 0);
    }

    #[test]
    fn long_names_can_be_saved() {
        let dir = test_dir("longname");
        // 250 bytes with two-byte letters: the temporary name must still fit.
        let name = format!("{}.jpg", "é".repeat(123));
        assert_eq!(name.len(), 250);
        let tmp = temp_path(&dir.join(&name));
        assert!(tmp.file_name().unwrap().len() <= 255);
        let file = dir.join(&name);
        write_file(&file, b"one", true, false).unwrap();
        write_file(&file, b"two", true, false).unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"two");
        assert_eq!(std::fs::read(backup_path(&file)).unwrap(), b"one");
        assert_ne!(
            temp_path(&dir.join(format!("{}a.jpg", "é".repeat(122)))),
            temp_path(&dir.join(format!("{}b.jpg", "é".repeat(122))))
        );
    }

    #[test]
    fn a_partial_undo_counts_its_failures_and_a_total_failure_is_an_error() {
        let dir = test_dir("undo-count");
        let (a, b) = (dir.join("a.jpg"), dir.join("b.jpg"));
        std::fs::write(&b, b"x").unwrap();
        let ok = Undo::Moved {
            from: a.clone(),
            to: b.clone(),
        };
        let missing = Undo::Moved {
            from: dir.join("c.jpg"),
            to: dir.join("d.jpg"),
        };
        let group = Undo::Group(vec![missing.clone(), ok]);
        let r = group.undo_counted().unwrap();
        assert_eq!((r.path, r.failed), (a.clone(), 1));
        assert!(a.exists() && !b.exists());
        // Nothing can be undone: an error (the caller keeps the entry).
        assert!(Undo::Group(vec![missing]).undo_counted().is_err());
    }

    #[test]
    fn rename_never_overwrites() {
        let dir = test_dir("noreplace");
        let (a, b) = (dir.join("a.jpg"), dir.join("b.jpg"));
        std::fs::write(&a, b"a").unwrap();
        std::fs::write(&b, b"b").unwrap();
        let e = rename_no_replace(&a, &b).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read(&b).unwrap(), b"b");
        // A free name works, and the old name is gone.
        let c = dir.join("c.jpg");
        rename_no_replace(&a, &c).unwrap();
        assert!(!a.exists() && std::fs::read(&c).unwrap() == b"a");
        // Only the case changes: allowed.
        let upper = dir.join("C.jpg");
        rename_no_replace(&c, &upper).unwrap();
        assert!(upper.exists());
    }
}
