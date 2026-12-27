//! The favourite / rejected mark of a picture on disk: in the JPEG itself or in a sidecar
//! `.xmp` file next to it, whose name is the full file name + ".xmp" (`IMG_1.heic.xmp`).
//!
//! A rating in the sidecar (0 included) wins over the one in the picture. The picture is
//! never created, and a read-only one is never replaced.

#[cfg(test)]
mod tests;

use std::fs;
use std::io::{self, BufReader, Read, Seek};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use super::{WriteMode, WriteOptions, replace_contents, write_atomic_bytes};
use crate::meta::xmp::{self, Found, Mark, Sidecar, Written};

/// `IMG_1.heic` -> `IMG_1.heic.xmp`. `IMG_1.xmp` (another program's, for a raw file) is
/// never touched.
pub fn sidecar_path(picture: &Path) -> PathBuf {
    let mut name = picture.as_os_str().to_owned();
    name.push(".xmp");
    name.into()
}

/// Whether there is a sidecar file at `sidecar` (a folder of that name is not one).
pub(super) fn has_sidecar_at(sidecar: &Path) -> bool {
    fs::symlink_metadata(sidecar).is_ok_and(|m| !m.is_dir())
}

/// The sidecar's content; `None`: there is none. A huge one is cut just above the limit,
/// so it reads as unreadable and is never written.
fn load_sidecar(sidecar: &Path) -> io::Result<Option<Vec<u8>>> {
    let file = match fs::File::open(sidecar) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let mut bytes = Vec::new();
    file.take(xmp::SIDECAR_LIMIT as u64 + 1)
        .read_to_end(&mut bytes)?;
    Ok(Some(bytes))
}

fn is_jpeg(path: &Path) -> io::Result<bool> {
    let mut magic = [0; 2];
    match fs::File::open(path)?.read_exact(&mut magic) {
        Ok(()) => Ok(magic == [0xFF, 0xD8]),
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => Ok(false),
        Err(e) => Err(e),
    }
}

/// The parts of a JPEG that can hold XMP: SOI and the APP1 segments before the image data.
/// The other segments are skipped with a seek, the image data is never read.
fn jpeg_head(file: impl Read + Seek) -> io::Result<Vec<u8>> {
    let mut file = BufReader::new(file);
    let mut head = Vec::new();
    let mut soi = [0; 2];
    if !read_fully(&mut file, &mut soi)? || soi != [0xFF, 0xD8] {
        return Ok(head);
    }
    head.extend_from_slice(&soi);
    let mut byte = [0; 1];
    while read_fully(&mut file, &mut byte)? && byte[0] == 0xFF {
        // Fill bytes may come before the marker.
        while read_fully(&mut file, &mut byte)? && byte[0] == 0xFF {}
        let marker = byte[0];
        let mut len = [0; 2];
        if matches!(marker, 0x00 | 0x01 | 0xD0..=0xDA | 0xFF) || !read_fully(&mut file, &mut len)? {
            break;
        }
        let Some(body) = u16::from_be_bytes(len).checked_sub(2) else {
            break;
        };
        if marker == 0xE1 {
            head.extend_from_slice(&[0xFF, marker]);
            head.extend_from_slice(&len);
            (&mut file).take(u64::from(body)).read_to_end(&mut head)?;
        } else {
            file.seek_relative(i64::from(body))?;
        }
    }
    Ok(head)
}

/// Like `read_exact`, but the end of the file is `false`, not an error.
fn read_fully(from: &mut impl Read, into: &mut [u8]) -> io::Result<bool> {
    match from.read_exact(into) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => Ok(false),
        Err(e) => Err(e),
    }
}

/// The rating inside the picture itself (`Nothing` for other than JPEG).
fn file_rating(path: &Path) -> io::Result<Found> {
    Ok(xmp::read_jpeg(&jpeg_head(fs::File::open(path)?)?))
}

/// The mark of the picture at `path`.
pub fn read_mark(path: &Path) -> Option<Mark> {
    read_mark_with(path, has_sidecar_at(&sidecar_path(path)))
}

/// `read_mark` when the folder listing has already told whether there is a sidecar. Files
/// that are only in the cloud are not read (that would download them): unmarked.
pub fn read_mark_with(path: &Path, has_sidecar: bool) -> Option<Mark> {
    read_mark_using(path, has_sidecar, &crate::platform::is_dataless)
}

fn read_mark_using(
    path: &Path,
    has_sidecar: bool,
    dataless: &dyn Fn(&Path) -> bool,
) -> Option<Mark> {
    if has_sidecar {
        let sidecar = sidecar_path(path);
        // It would win over the picture's own mark, which therefore cannot be trusted.
        if dataless(&sidecar) {
            return None;
        }
        if let Ok(Some(bytes)) = load_sidecar(&sidecar)
            && let Found::Rating(mark) = xmp::read_sidecar(&bytes)
        {
            return mark;
        }
    }
    if dataless(path) {
        return None;
    }
    file_rating(path).ok()?.mark()
}

/// What `set_mark` did.
#[derive(Debug, Clone, PartialEq)]
pub enum MarkChange {
    Unchanged,
    Changed(MarkRestore),
}

/// What undoes one `set_mark`.
#[derive(Debug, Clone, PartialEq)]
pub struct MarkRestore {
    /// The picture.
    pub path: PathBuf,
    change: Change,
}

#[derive(Debug, Clone, PartialEq)]
enum Change {
    InFile(xmp::Undo),
    /// The sidecar's bytes before and after (`None`: no file).
    Sidecar {
        old: Option<Vec<u8>>,
        new: Option<Vec<u8>>,
        old_mtime: Option<SystemTime>,
    },
}

/// An error if `path` may not be written: replacing it through a rename would get around
/// its protection.
fn check_writable(path: &Path, dataless: bool) -> Result<(), String> {
    let meta = fs::metadata(path).map_err(|e| e.to_string())?;
    if meta.permissions().readonly() {
        return Err(format!("{} is read-only", path.display()));
    }
    if !dataless {
        fs::OpenOptions::new()
            .append(true)
            .open(path)
            .map_err(|e| format!("{} cannot be written: {e}", path.display()))?;
    }
    Ok(())
}

/// Reads the file, lets `change` make new bytes, and replaces the file (date, permissions
/// and tags kept) if it did not change meanwhile; one retry. `between` runs after reading
/// (tests change the file there).
fn replace_checked<T>(
    path: &Path,
    between: &dyn Fn(&Path),
    change: impl Fn(&[u8]) -> (Option<Vec<u8>>, T),
) -> Result<T, String> {
    let stamp = || {
        fs::metadata(path)
            .map(|m| (m.len(), m.modified().ok()))
            .map_err(|e| e.to_string())
    };
    for _ in 0..2 {
        let before = stamp()?;
        let bytes = fs::read(path).map_err(|e| e.to_string())?;
        let (new, result) = change(&bytes);
        let Some(new) = new else {
            return Ok(result);
        };
        between(path);
        if stamp()? == before {
            replace_contents(path, &new, true).map_err(|e| e.to_string())?;
            return Ok(result);
        }
    }
    Err(format!("{} keeps changing", path.display()))
}

/// Marks or unmarks the picture. `in_file`: a JPEG gets the mark inside (unless its
/// sidecar has a rating, or its XMP cannot be edited safely); else the sidecar does.
/// Afterwards `read_mark` gives `mark`.
pub fn set_mark(path: &Path, mark: Option<Mark>, in_file: bool) -> Result<MarkChange, String> {
    set_mark_using(path, mark, in_file, &crate::platform::is_dataless, &|_| {})
}

fn set_mark_using(
    path: &Path,
    mark: Option<Mark>,
    in_file: bool,
    dataless: &dyn Fn(&Path) -> bool,
    between: &dyn Fn(&Path),
) -> Result<MarkChange, String> {
    let meta = fs::metadata(path).map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err(format!("{} is not a file", path.display()));
    }
    // A picture that is only in the cloud is neither read nor written: the sidecar does it.
    let away = dataless(path);
    let sidecar = sidecar_path(path);
    let old = load_sidecar(&sidecar).map_err(|e| e.to_string())?;
    let own = old.as_deref().map(xmp::read_sidecar);
    let inside = if away {
        None
    } else {
        file_rating(path).map_err(|e| e.to_string())?.mark()
    };
    let current = match own {
        Some(Found::Rating(m)) => m,
        _ => inside,
    };
    if current == mark {
        return Ok(MarkChange::Unchanged);
    }
    check_writable(path, away)?;
    let changed = |change| {
        Ok(MarkChange::Changed(MarkRestore {
            path: path.to_path_buf(),
            change,
        }))
    };

    let rated = matches!(own, Some(Found::Rating(_)));
    if in_file && !away && !rated && is_jpeg(path).map_err(|e| e.to_string())? {
        let written = replace_checked(path, between, |bytes| match xmp::write_jpeg(bytes, mark) {
            Ok(Written::Unchanged) => (None, Ok(None)),
            Ok(Written::Changed { bytes, undo }) => (Some(bytes), Ok(Some(undo))),
            Err(refused) => (None, Err(refused)),
        })?;
        match written {
            Ok(None) => return Ok(MarkChange::Unchanged),
            Ok(Some(undo)) => return changed(Change::InFile(undo)),
            Err(refused) => log::info!(
                "mark goes to a sidecar, {} cannot take it: {refused:?}",
                path.display()
            ),
        }
    }

    // Removing the sidecar's rating would let a mark inside the picture show through.
    let edit = if mark.is_none() && (away || inside.is_some()) {
        xmp::write_sidecar_zero(old.as_deref())
    } else {
        xmp::write_sidecar(old.as_deref(), mark)
    }
    .map_err(|r| format!("{} cannot be edited: {r:?}", sidecar.display()))?;
    let old_mtime = fs::metadata(&sidecar).and_then(|m| m.modified()).ok();
    let new = match edit {
        Sidecar::Unchanged => return Ok(MarkChange::Unchanged),
        Sidecar::Write(new) => Some(new),
        Sidecar::Delete => None,
    };
    put_sidecar(&sidecar, old.is_some(), new.as_deref())?;
    changed(Change::Sidecar {
        old,
        new,
        old_mtime,
    })
}

/// Writes (atomically) or removes (`None`) a sidecar; `exists`: there is one now.
fn put_sidecar(sidecar: &Path, exists: bool, bytes: Option<&[u8]>) -> Result<(), String> {
    if exists {
        check_writable(sidecar, false)?;
    }
    match bytes {
        Some(bytes) if exists => replace_contents(sidecar, bytes, false),
        Some(bytes) => write_atomic_bytes(sidecar, bytes, &WriteOptions::new(WriteMode::NoReplace)),
        None => fs::remove_file(sidecar),
    }
    .map_err(|e| format!("{}: {e}", sidecar.display()))
}

impl MarkRestore {
    /// Takes the change back, only if what we wrote is still there.
    pub fn undo(&self) -> Result<(), String> {
        match &self.change {
            Change::InFile(undo) => {
                check_writable(&self.path, false)?;
                let restored = replace_checked(&self.path, &|_| {}, |bytes| {
                    let back = xmp::undo_jpeg(bytes, undo);
                    let found = back.is_some();
                    (back, found)
                })?;
                if !restored {
                    return Err("the mark was changed by something else".into());
                }
            }
            Change::Sidecar {
                old,
                new,
                old_mtime,
            } => {
                if !self.path.exists() {
                    return Err(format!("{} is gone", self.path.display()));
                }
                let sidecar = sidecar_path(&self.path);
                let current = load_sidecar(&sidecar).map_err(|e| e.to_string())?;
                if current != *new {
                    return Err("the sidecar was changed by something else".into());
                }
                put_sidecar(&sidecar, current.is_some(), old.as_deref())?;
                if old.is_some()
                    && let Some(time) = old_mtime
                    && let Err(e) = fs::OpenOptions::new()
                        .write(true)
                        .open(&sidecar)
                        .and_then(|f| f.set_modified(*time))
                {
                    log::warn!("date of {} not restored: {e}", sidecar.display());
                }
            }
        }
        Ok(())
    }
}

/// What happens to the mark when a picture is saved or converted. Saving a file onto
/// itself keeps its mark; another file may take a favourite along with the metadata,
/// never a rejected mark. Nothing here makes the save fail.
#[derive(Debug)]
pub struct SaveMark {
    same_file: bool,
    jpeg: bool,
    /// What the mark inside a written JPEG should be.
    wanted: Option<Mark>,
    /// Unknown source: keep a favourite that the new bytes already carry.
    keep_carried: bool,
}

impl SaveMark {
    /// Call before writing. `target`: `None` if the name is not chosen yet and cannot be
    /// the source. `carried`: the new JPEG takes the source's metadata along.
    pub fn new(source: Option<&Path>, target: Option<&Path>, jpeg: bool, carried: bool) -> Self {
        let same_file = source
            .zip(target)
            .is_some_and(|(s, t)| t.exists() && (s == t || crate::platform::same_file(s, t)));
        let wanted = match (same_file, target, source) {
            (true, Some(target), _) => file_rating(target).ok().and_then(Found::mark),
            (_, _, Some(source)) if carried => {
                read_mark_with(source, has_sidecar_at(&sidecar_path(source)))
                    .filter(|&m| m == Mark::Favourite)
            }
            _ => None,
        };
        Self {
            same_file,
            jpeg,
            wanted,
            keep_carried: carried && source.is_none(),
        }
    }

    /// Puts the wanted mark into the bytes of the new JPEG, before they are written.
    pub fn apply(&self, bytes: &mut Vec<u8>) {
        if !self.jpeg {
            return;
        }
        let has = xmp::read_jpeg(bytes).mark();
        let wanted = if self.keep_carried {
            has.filter(|&m| m == Mark::Favourite)
        } else {
            self.wanted
        };
        if has == wanted {
            return;
        }
        match xmp::write_jpeg(bytes, wanted) {
            Ok(Written::Changed { bytes: new, .. }) => *bytes = new,
            Ok(Written::Unchanged) => {}
            Err(e) => log::warn!("mark not set in the saved picture: {e:?}"),
        }
    }

    /// Call after `target` was written.
    pub fn finish(&self, target: &Path) {
        let result = if self.same_file {
            self.keep_mark(target)
        } else {
            clear_rejected(target)
        };
        if let Err(e) = result {
            log::warn!("mark of {} not handled: {e}", target.display());
        }
    }

    /// The same file: if the bytes could not take the mark, the sidecar does.
    fn keep_mark(&self, target: &Path) -> Result<(), String> {
        let rated = load_sidecar(&sidecar_path(target))
            .map_err(|e| e.to_string())?
            .is_some_and(|b| matches!(xmp::read_sidecar(&b), Found::Rating(_)));
        if self.jpeg && !rated {
            set_mark(target, self.wanted, true)?;
        }
        Ok(())
    }
}

/// A new picture must not be rejected because of what was at its name before.
fn clear_rejected(target: &Path) -> Result<(), String> {
    let sidecar = sidecar_path(target);
    if let Some(old) = load_sidecar(&sidecar).map_err(|e| e.to_string())?
        && xmp::read_sidecar(&old) == Found::Rating(Some(Mark::Rejected))
    {
        match xmp::write_sidecar(Some(&old), None).map_err(|r| format!("{r:?}"))? {
            Sidecar::Unchanged => {}
            Sidecar::Write(new) => put_sidecar(&sidecar, true, Some(&new))?,
            Sidecar::Delete => put_sidecar(&sidecar, true, None)?,
        }
    }
    // The bytes themselves, if the mark could not be taken out before writing.
    if read_mark_with(target, has_sidecar_at(&sidecar)) == Some(Mark::Rejected) {
        set_mark(target, None, true)?;
    }
    Ok(())
}
