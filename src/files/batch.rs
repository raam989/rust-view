//! Operations on many files at once (the grid's selection): trash, copy, move, turn.
//!
//! Each function walks the list, reports progress, can be cancelled between files, and
//! returns a `Summary`. The destructive side effects are parameters (the Trash) or go through
//! the safe helpers of `files` (temporary file + rename), so everything is testable.

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, SystemTime};

use image::ImageFormat;

use super::lossless::{self, Mode};
use super::{Undo, copy_to, move_to, replace_contents, trash};
use crate::decode::Orientation;
use crate::meta::dates::{self, Civil, Edit, Field, Skip};
use crate::meta::iptc_write::{self, IptcEdit};

/// Progress counter and cancel flag shared with the UI.
pub struct Progress<'a> {
    pub done: &'a AtomicUsize,
    pub cancel: &'a AtomicBool,
}

/// What a batch did.
#[derive(Debug, Default)]
pub struct Summary {
    /// Files processed successfully (turned files include the trimmed ones).
    pub done: usize,
    /// JPEGs turned with the partial edge blocks cut (a few pixels).
    pub trimmed: usize,
    /// Not supported (e.g. a WebP cannot be turned in place).
    pub skipped: usize,
    /// IPTC texts that do not fit in the file.
    pub too_long: usize,
    pub failed: usize,
    pub cancelled: bool,
    pub first_error: Option<String>,
    /// Files whose content changed (turned).
    pub changed: Vec<PathBuf>,
    /// Files that left their folder (trash, move).
    pub removed: Vec<PathBuf>,
    undo: Vec<Undo>,
}

impl Summary {
    /// Where the moved files went, as `(from, to)`; call before [`Summary::undo`].
    pub fn moves(&self) -> Vec<(PathBuf, PathBuf)> {
        self.undo
            .iter()
            .filter_map(|u| match u {
                Undo::Moved { from, to } => Some((from.clone(), to.clone())),
                _ => None,
            })
            .collect()
    }

    /// All the steps as one undoable group (None if nothing can be taken back).
    pub fn undo(&mut self) -> Option<Undo> {
        match self.undo.len() {
            0 => None,
            1 => self.undo.pop(),
            _ => Some(Undo::Group(std::mem::take(&mut self.undo))),
        }
    }

    fn fail(&mut self, e: impl ToString) {
        self.failed += 1;
        self.first_error.get_or_insert_with(|| e.to_string());
    }
}

/// Runs `step` for every path until cancelled.
fn each(paths: &[PathBuf], p: &Progress, mut step: impl FnMut(&Path, &mut Summary)) -> Summary {
    let mut s = Summary::default();
    for (i, path) in paths.iter().enumerate() {
        if p.cancel.load(Ordering::Relaxed) {
            s.cancelled = true;
            break;
        }
        step(path, &mut s);
        p.done.store(i + 1, Ordering::Relaxed);
    }
    s
}

/// Moves every file to the Trash with `trash_fn` (the platform's, or a fake in tests).
pub fn trash_all(
    paths: &[PathBuf],
    trash_fn: impl Fn(&Path) -> std::io::Result<Option<PathBuf>>,
    p: &Progress,
) -> Summary {
    trash_checked(paths, |_| true, trash_fn, p)
}

/// `trash_all`, asking `still` right before each file: a refused one stays and counts as
/// skipped.
pub fn trash_checked(
    paths: &[PathBuf],
    still: impl Fn(&Path) -> bool,
    trash_fn: impl Fn(&Path) -> std::io::Result<Option<PathBuf>>,
    p: &Progress,
) -> Summary {
    each(paths, p, |path, s| {
        if !still(path) {
            s.skipped += 1;
            return;
        }
        match trash(path, &trash_fn) {
            Ok(undo) => {
                s.done += 1;
                s.removed.push(path.to_path_buf());
                s.undo.extend(undo);
            }
            Err(e) => s.fail(e),
        }
    })
}

/// Copies every file into `dir` (a clash gets a free name).
pub fn copy_all(paths: &[PathBuf], dir: &Path, p: &Progress) -> Summary {
    each(paths, p, |path, s| match copy_to(path, dir) {
        Ok(_) => s.done += 1,
        Err(e) => s.fail(e),
    })
}

/// Moves every file into `dir` (a clash gets a free name).
pub fn move_all(paths: &[PathBuf], dir: &Path, p: &Progress) -> Summary {
    each(paths, p, |path, s| match move_to(path, dir) {
        Ok(undo) => {
            s.done += 1;
            s.removed.push(path.to_path_buf());
            s.undo.push(undo);
        }
        Err(e) => s.fail(e),
    })
}

/// How one file was turned.
#[derive(Debug, PartialEq, Eq)]
pub enum Turned {
    Done,
    /// JPEG with the partial edge blocks cut.
    Trimmed,
    /// This format (or this file) cannot be turned in place.
    Skipped,
}

/// The turn that undoes `op`.
pub fn inverse(op: Orientation) -> Orientation {
    match op {
        Orientation::Rotate90 => Orientation::Rotate270,
        Orientation::Rotate270 => Orientation::Rotate90,
        other => other, // flips and 180 degrees undo themselves
    }
}

/// Turns the file `path` on disk by `op` (as seen on screen) and writes it back safely.
/// JPEG: lossless (the edge blocks are cut when the size is not a multiple of the block
/// size). PNG, TIFF, BMP, QOI: decoded, turned and encoded again in the same format, which
/// is lossless for them (EXIF / ICC data of these formats is not carried over). Everything
/// else, animated images, multi-page TIFFs and files with an EXIF orientation (non-JPEG)
/// are skipped.
pub fn turn_file(path: &Path, op: Orientation, keep_date: bool) -> Result<Turned, String> {
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let (out, result) = if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        match lossless::transform(&bytes, op, Mode::Perfect) {
            Ok(out) => (out, Turned::Done),
            Err(lossless::Error::NotPerfect) => {
                let out =
                    lossless::transform(&bytes, op, Mode::Trim).map_err(|e| format!("{e:?}"))?;
                (out, Turned::Trimmed)
            }
            Err(e) => return Err(format!("{e:?}")),
        }
    } else {
        let format = match image::guess_format(&bytes) {
            Ok(
                f @ (ImageFormat::Png | ImageFormat::Tiff | ImageFormat::Bmp | ImageFormat::Qoi),
            ) => f,
            _ => return Ok(Turned::Skipped),
        };
        if crate::decode::animation::may_be_animated(&bytes)
            || crate::decode::animation::tiff_page_count(&bytes).is_some_and(|n| n > 1)
            || crate::decode::orientation::read(&bytes) != Orientation::Normal
        {
            return Ok(Turned::Skipped);
        }
        let img = image::load_from_memory_with_format(&bytes, format).map_err(|e| e.to_string())?;
        let img = match op {
            Orientation::Rotate90 => img.rotate90(),
            Orientation::Rotate270 => img.rotate270(),
            Orientation::Rotate180 => img.rotate180(),
            Orientation::FlipH => img.fliph(),
            Orientation::FlipV => img.flipv(),
            _ => return Ok(Turned::Skipped),
        };
        let mut out = Vec::new();
        img.write_to(&mut Cursor::new(&mut out), format)
            .map_err(|e| e.to_string())?;
        (out, Turned::Done)
    };
    replace_contents(path, &out, keep_date).map_err(|e| e.to_string())?;
    Ok(result)
}

/// Turns every file (see `turn_file`). The summary's undo is the inverse turn on the files
/// that were changed.
pub fn turn_all(paths: &[PathBuf], op: Orientation, keep_date: bool, p: &Progress) -> Summary {
    let mut s = each(paths, p, |path, s| match turn_file(path, op, keep_date) {
        Ok(Turned::Skipped) => s.skipped += 1,
        Ok(t) => {
            s.done += 1;
            s.trimmed += usize::from(t == Turned::Trimmed);
            s.changed.push(path.to_path_buf());
        }
        Err(e) => {
            log::warn!("turn failed {}: {e}", path.display());
            s.fail(e);
        }
    });
    if !s.changed.is_empty() {
        s.undo.push(Undo::Turned {
            files: s.changed.clone(),
            op: inverse(op),
            keep_date,
        });
    }
    s
}

/// What auto-rotating one file did.
#[derive(Debug, PartialEq, Eq)]
pub enum AutoRotated {
    /// Turned upright; the old EXIF orientation is given (for the undo).
    Done(Orientation),
    /// Like `Done`, with the partial edge blocks cut.
    Trimmed(Orientation),
    /// Not a JPEG, no EXIF orientation, or already upright.
    Skipped,
}

/// Turns a JPEG with an EXIF orientation (not 1) really upright, losslessly, and sets the
/// tag to 1. Everything else is left alone.
pub fn auto_rotate_file(path: &Path, keep_date: bool) -> Result<AutoRotated, String> {
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    if !bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Ok(AutoRotated::Skipped);
    }
    let old = crate::decode::orientation::read(&bytes);
    if old == Orientation::Normal {
        return Ok(AutoRotated::Skipped);
    }
    let (out, trimmed) = match lossless::transform(&bytes, Orientation::Normal, Mode::Perfect) {
        Ok(out) => (out, false),
        Err(lossless::Error::NotPerfect) => (
            lossless::transform(&bytes, Orientation::Normal, Mode::Trim)
                .map_err(|e| format!("{e:?}"))?,
            true,
        ),
        Err(e) => return Err(format!("{e:?}")),
    };
    replace_contents(path, &out, keep_date).map_err(|e| e.to_string())?;
    Ok(if trimmed {
        AutoRotated::Trimmed(old)
    } else {
        AutoRotated::Done(old)
    })
}

/// Takes `auto_rotate_file` back: the pixels turn to the stored layout again and the EXIF
/// orientation tag gets its old value `old`.
pub fn unrotate_file(path: &Path, old: Orientation, keep_date: bool) -> Result<(), String> {
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let mut out =
        lossless::transform(&bytes, inverse(old), Mode::Trim).map_err(|e| format!("{e:?}"))?;
    if !lossless::set_exif_orientation(&mut out, old.exif_value()) {
        return Err("EXIF orientation not found".into());
    }
    replace_contents(path, &out, keep_date).map_err(|e| e.to_string())
}

/// Auto-rotates every file (see `auto_rotate_file`); the undo restores each file's old tag.
pub fn auto_rotate_all(paths: &[PathBuf], keep_date: bool, p: &Progress) -> Summary {
    let mut done = Vec::new();
    let mut s = each(paths, p, |path, s| {
        match auto_rotate_file(path, keep_date) {
            Ok(AutoRotated::Skipped) => s.skipped += 1,
            Ok(r) => {
                let (AutoRotated::Done(old) | AutoRotated::Trimmed(old)) = r else {
                    unreachable!()
                };
                s.done += 1;
                s.trimmed += usize::from(matches!(r, AutoRotated::Trimmed(_)));
                s.changed.push(path.to_path_buf());
                done.push((path.to_path_buf(), old));
            }
            Err(e) => {
                log::warn!("auto-rotate failed {}: {e}", path.display());
                s.fail(e);
            }
        }
    });
    if !done.is_empty() {
        s.undo.push(Undo::AutoRotated {
            files: done,
            keep_date,
        });
    }
    s
}

/// What to do to the EXIF dates of every file.
#[derive(Debug, Clone)]
pub struct DateJob {
    pub fields: Vec<Field>,
    pub edit: Edit,
    /// Also set the file's modification date to the new DateTimeOriginal (local time).
    pub set_mtime: bool,
}

/// What undoes the date change of one file: the old texts and the old modification date.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DateRestore {
    pub path: PathBuf,
    pub old: Vec<dates::Saved>,
    pub old_mtime: Option<SystemTime>,
}

impl DateRestore {
    /// Writes the old dates back (and the old modification date).
    pub fn undo(&self) -> Result<(), String> {
        let mut bytes = std::fs::read(&self.path).map_err(|e| e.to_string())?;
        if dates::restore(&mut bytes, &self.old) == 0 {
            return Err("EXIF dates not found".into());
        }
        replace_contents(&self.path, &bytes, true).map_err(|e| e.to_string())?;
        if let Some(t) = self.old_mtime {
            set_mtime(&self.path, t).map_err(|e| e.to_string())?;
        }
        Ok(())
    }
}

fn set_mtime(path: &Path, time: SystemTime) -> std::io::Result<()> {
    std::fs::OpenOptions::new()
        .write(true)
        .open(path)?
        .set_modified(time)
}

/// The result of changing one file's dates.
#[derive(Debug, PartialEq, Eq)]
pub enum DatesChanged {
    Done(DateRestore),
    Skipped(Skip),
}

/// Changes the EXIF dates of the file `path` in place (only the date characters change) and
/// writes it back safely. The file's modification date stays, unless `job.set_mtime`.
pub fn change_dates(path: &Path, job: &DateJob) -> Result<DatesChanged, String> {
    let mut bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let changes = match dates::plan(&bytes, &job.fields, &job.edit) {
        Ok(c) => c,
        Err(skip) => return Ok(DatesChanged::Skipped(skip)),
    };
    let old_mtime = std::fs::metadata(path).and_then(|m| m.modified()).ok();
    dates::apply(&mut bytes, &changes);
    replace_contents(path, &bytes, true).map_err(|e| e.to_string())?;
    if job.set_mtime {
        // The photo's date is the original one; else the first field that was changed.
        let new = changes
            .iter()
            .find(|c| c.slot.field == Field::Original)
            .or(changes.first())
            .and_then(|c| Civil::parse_exif(&c.new));
        if let Some(civil) = new {
            let unix = crate::platform::local_to_unix(civil.to_secs());
            let time = if unix >= 0 {
                SystemTime::UNIX_EPOCH + Duration::from_secs(unix as u64)
            } else {
                SystemTime::UNIX_EPOCH - Duration::from_secs(unix.unsigned_abs())
            };
            if let Err(e) = set_mtime(path, time) {
                log::warn!("modification date not set for {}: {e}", path.display());
            }
        }
    }
    Ok(DatesChanged::Done(DateRestore {
        path: path.to_path_buf(),
        old: changes.iter().map(dates::Change::saved).collect(),
        old_mtime,
    }))
}

/// Changes the EXIF dates of every file (see `change_dates`). Files without the fields (or
/// of an unsupported kind) are counted as skipped. The summary's undo restores the old texts.
pub fn change_dates_all(paths: &[PathBuf], job: &DateJob, p: &Progress) -> Summary {
    let mut restores = Vec::new();
    let mut s = each(paths, p, |path, s| match change_dates(path, job) {
        Ok(DatesChanged::Skipped(_)) => s.skipped += 1,
        Ok(DatesChanged::Done(r)) => {
            s.done += 1;
            s.changed.push(path.to_path_buf());
            restores.push(r);
        }
        Err(e) => {
            log::warn!("EXIF date change failed {}: {e}", path.display());
            s.fail(e);
        }
    });
    if !restores.is_empty() {
        s.undo.push(Undo::ExifDates(restores));
    }
    s
}

/// What to do to the IPTC fields of every file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IptcJob {
    pub edit: IptcEdit,
    /// The files keep their modification date.
    pub keep_date: bool,
}

/// What undoes the IPTC change of one file: the old APP13 segment and the old date.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IptcRestore {
    pub path: PathBuf,
    /// The segment as it was; None: the file had none (undo removes the new one).
    pub old_segment: Option<Vec<u8>>,
    pub old_mtime: Option<SystemTime>,
}

impl IptcRestore {
    /// Puts the old segment back (and the old modification date).
    pub fn undo(&self) -> Result<(), String> {
        let bytes = std::fs::read(&self.path).map_err(|e| e.to_string())?;
        let back = iptc_write::restore(&bytes, self.old_segment.as_deref())
            .ok_or("IPTC segment not found")?;
        replace_contents(&self.path, &back, true).map_err(|e| e.to_string())?;
        if let Some(t) = self.old_mtime {
            set_mtime(&self.path, t).map_err(|e| e.to_string())?;
        }
        Ok(())
    }
}

/// The result of changing one file's IPTC fields.
#[derive(Debug, PartialEq, Eq)]
pub enum IptcChanged {
    Done(IptcRestore),
    Skipped(iptc_write::Skip),
}

/// Changes the IPTC fields of the file `path` (only its APP13 segment changes) and writes
/// it back safely.
pub fn change_iptc(path: &Path, job: &IptcJob) -> Result<IptcChanged, String> {
    let mut magic = [0u8; 2];
    let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    if std::io::Read::read_exact(&mut file, &mut magic).is_err() || magic != [0xFF, 0xD8] {
        return Ok(IptcChanged::Skipped(iptc_write::Skip::NotJpeg));
    }
    drop(file);
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let written = match iptc_write::rewrite(&bytes, &job.edit) {
        Ok(w) => w,
        Err(skip) => return Ok(IptcChanged::Skipped(skip)),
    };
    let old_mtime = std::fs::metadata(path).and_then(|m| m.modified()).ok();
    replace_contents(path, &written.bytes, job.keep_date).map_err(|e| e.to_string())?;
    Ok(IptcChanged::Done(IptcRestore {
        path: path.to_path_buf(),
        old_segment: written.old_segment,
        old_mtime,
    }))
}

/// Changes the IPTC fields of every file (see `change_iptc`). Files that are not JPEG or
/// have nothing to change count as skipped, texts that do not fit as too long. The
/// summary's undo restores the old segments.
pub fn change_iptc_all(paths: &[PathBuf], job: &IptcJob, p: &Progress) -> Summary {
    let mut restores = Vec::new();
    let mut s = each(paths, p, |path, s| match change_iptc(path, job) {
        Ok(IptcChanged::Skipped(iptc_write::Skip::TooLong)) => s.too_long += 1,
        Ok(IptcChanged::Skipped(_)) => s.skipped += 1,
        Ok(IptcChanged::Done(r)) => {
            s.done += 1;
            s.changed.push(path.to_path_buf());
            restores.push(r);
        }
        Err(e) => {
            log::warn!("IPTC change failed {}: {e}", path.display());
            s.fail(e);
        }
    });
    if !restores.is_empty() {
        s.undo.push(Undo::Iptc(restores));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::tests::test_dir;

    fn progress() -> (AtomicUsize, AtomicBool) {
        (AtomicUsize::new(0), AtomicBool::new(false))
    }

    /// A JPEG of `w` x `h`: red left half, blue right half.
    fn jpeg(w: usize, h: usize) -> Vec<u8> {
        let mut rgb = Vec::new();
        for _ in 0..h {
            for x in 0..w {
                rgb.extend(if x < w / 2 {
                    [255u8, 0, 0]
                } else {
                    [0, 0, 255]
                });
            }
        }
        let image = turbojpeg::Image {
            pixels: rgb.as_slice(),
            width: w,
            pitch: w * 3,
            height: h,
            format: turbojpeg::PixelFormat::RGB,
        };
        turbojpeg::compress(image, 95, turbojpeg::Subsamp::Sub2x2)
            .unwrap()
            .to_vec()
    }

    fn is_jpeg(path: &Path) -> bool {
        path.extension().is_some_and(|e| e == "jpg")
    }

    fn size_of(path: &Path) -> (u32, u32) {
        if is_jpeg(path) {
            let h = turbojpeg::read_header(&std::fs::read(path).unwrap()).unwrap();
            return (h.width as u32, h.height as u32);
        }
        image::image_dimensions(path).unwrap()
    }

    fn pixels(path: &Path) -> Vec<u8> {
        if is_jpeg(path) {
            let img =
                turbojpeg::decompress(&std::fs::read(path).unwrap(), turbojpeg::PixelFormat::RGBA)
                    .unwrap();
            return img.pixels;
        }
        image::open(path).unwrap().to_rgba8().into_raw()
    }

    /// A real one-page TIFF, and the same file with a second page (a copy of the first IFD
    /// chained behind it).
    fn two_page_tiff(path: &Path) -> Vec<u8> {
        image::RgbaImage::from_fn(8, 6, |x, y| image::Rgba([x as u8, y as u8, 1, 255]))
            .save(path)
            .unwrap();
        let mut b = std::fs::read(path).unwrap();
        let little = &b[..2] == b"II";
        let rd16 = |b: &[u8], at: usize| {
            let a = [b[at], b[at + 1]];
            if little {
                u16::from_le_bytes(a)
            } else {
                u16::from_be_bytes(a)
            }
        };
        let ifd = {
            let a = [b[4], b[5], b[6], b[7]];
            (if little {
                u32::from_le_bytes(a)
            } else {
                u32::from_be_bytes(a)
            }) as usize
        };
        let len = 2 + 12 * rd16(&b, ifd) as usize + 4;
        let copy = b[ifd..ifd + len].to_vec();
        let new_at = b.len() as u32;
        b.extend(copy);
        let next = ifd + len - 4;
        let bytes = if little {
            new_at.to_le_bytes()
        } else {
            new_at.to_be_bytes()
        };
        b[next..next + 4].copy_from_slice(&bytes);
        b
    }

    #[test]
    fn multi_page_tiff_is_skipped_not_flattened() {
        let dir = test_dir("batch-tiff-pages");
        let single = dir.join("one.tif");
        let multi = dir.join("two.tif");
        let bytes = two_page_tiff(&single);
        assert_eq!(crate::decode::animation::tiff_page_count(&bytes), Some(2));
        std::fs::write(&multi, &bytes).unwrap();
        image::RgbaImage::new(8, 6).save(&single).unwrap();
        assert_eq!(
            turn_file(&multi, Orientation::Rotate90, false),
            Ok(Turned::Skipped)
        );
        assert_eq!(std::fs::read(&multi).unwrap(), bytes, "file untouched");
        assert_eq!(
            turn_file(&single, Orientation::Rotate90, false),
            Ok(Turned::Done)
        );
        // The decoder side sees the second page too (editor save guard, convert summary).
        let multi_decoded = crate::decode::decode(&multi, None).unwrap();
        assert!(crate::decode::animation::is_multi_frame(
            &multi_decoded,
            &multi
        ));
        let one_decoded = crate::decode::decode(&single, None).unwrap();
        assert!(!crate::decode::animation::is_multi_frame(
            &one_decoded,
            &single
        ));
    }

    #[test]
    fn turning_jpeg_png_and_skipping_the_rest_then_undoing() {
        let dir = test_dir("batch-turn");
        let perfect = dir.join("a.jpg");
        let odd = dir.join("b.jpg");
        let png = dir.join("c.png");
        let webp = dir.join("d.webp");
        std::fs::write(&perfect, jpeg(64, 32)).unwrap();
        std::fs::write(&odd, jpeg(70, 36)).unwrap();
        image::RgbaImage::from_fn(30, 20, |x, y| {
            image::Rgba([x as u8 * 8, y as u8 * 12, 7, 255])
        })
        .save(&png)
        .unwrap();
        image::RgbaImage::new(8, 8).save(&webp).unwrap();
        let before = (pixels(&perfect), pixels(&png));
        let paths = vec![perfect.clone(), odd.clone(), png.clone(), webp.clone()];
        let (done, cancel) = progress();
        let mut s = turn_all(
            &paths,
            Orientation::Rotate90,
            true,
            &Progress {
                done: &done,
                cancel: &cancel,
            },
        );
        assert_eq!((s.done, s.trimmed, s.skipped, s.failed), (3, 1, 1, 0));
        assert_eq!(done.load(Ordering::Relaxed), 4);
        assert_eq!(size_of(&perfect), (32, 64));
        assert_eq!(size_of(&png), (20, 30));
        let (w, h) = size_of(&odd);
        assert!(w <= 36 && h <= 70 && w >= 32 && h >= 64, "trimmed {w}x{h}");
        assert_eq!(size_of(&webp), (8, 8), "skipped file untouched");
        // the inverse turn gives the lossless ones their pixels back
        let undo = s.undo().expect("something to undo");
        undo.undo().unwrap();
        assert_eq!(size_of(&perfect), (64, 32));
        assert_eq!(pixels(&png), before.1);
        let (a, b) = (pixels(&perfect), &before.0);
        assert_eq!(a.len(), b.len());
        let diff: i32 = a
            .iter()
            .zip(b)
            .map(|(x, y)| (i32::from(*x) - i32::from(*y)).abs())
            .sum();
        assert_eq!(diff, 0, "lossless JPEG turn and back is exact");
        // no temporary files left behind
        let left: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().collect();
        assert_eq!(left.len(), 4);
    }

    #[test]
    fn flips_and_cancel() {
        let dir = test_dir("batch-flip");
        let files: Vec<PathBuf> = (0..4)
            .map(|i| {
                let p = dir.join(format!("{i}.png"));
                image::RgbaImage::from_fn(10, 6, |x, _| image::Rgba([x as u8 * 20, 0, 0, 255]))
                    .save(&p)
                    .unwrap();
                p
            })
            .collect();
        let before = pixels(&files[0]);
        let (done, cancel) = progress();
        let s = turn_all(
            &files[..1],
            Orientation::FlipH,
            false,
            &Progress {
                done: &done,
                cancel: &cancel,
            },
        );
        assert_eq!(s.done, 1);
        assert_ne!(pixels(&files[0]), before);
        turn_all(
            &files[..1],
            Orientation::FlipH,
            false,
            &Progress {
                done: &done,
                cancel: &cancel,
            },
        );
        assert_eq!(pixels(&files[0]), before, "flip twice = original");
        cancel.store(true, Ordering::Relaxed);
        let s = turn_all(
            &files,
            Orientation::Rotate90,
            false,
            &Progress {
                done: &done,
                cancel: &cancel,
            },
        );
        assert!(s.cancelled && s.done == 0);
    }

    #[test]
    fn trash_group_with_a_fake_trash_and_undo() {
        let dir = test_dir("batch-trash");
        let bin = dir.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let files: Vec<PathBuf> = ["a.jpg", "b.jpg", "c.jpg"]
            .iter()
            .map(|n| {
                let p = dir.join(n);
                std::fs::write(&p, n.as_bytes()).unwrap();
                p
            })
            .collect();
        let fake = |p: &Path| -> std::io::Result<Option<PathBuf>> {
            if p.ends_with("b.jpg") {
                return Err(std::io::Error::other("locked"));
            }
            let to = bin.join(p.file_name().unwrap());
            std::fs::rename(p, &to)?;
            Ok(Some(to))
        };
        let (done, cancel) = progress();
        let mut s = trash_all(
            &files,
            fake,
            &Progress {
                done: &done,
                cancel: &cancel,
            },
        );
        assert_eq!((s.done, s.failed), (2, 1));
        assert_eq!(s.first_error.as_deref(), Some("locked"));
        assert_eq!(s.removed.len(), 2);
        assert!(!files[0].exists() && files[1].exists() && !files[2].exists());
        let undo = s.undo().unwrap();
        assert!(matches!(undo, Undo::Group(ref g) if g.len() == 2));
        undo.undo().unwrap();
        assert!(files[0].exists() && files[2].exists());
        // a trash without undo information gives no undo
        let mut s = trash_all(
            &files[..1],
            |_| Ok(None),
            &Progress {
                done: &done,
                cancel: &cancel,
            },
        );
        assert!(s.undo().is_none());
    }

    #[test]
    fn copy_and_move_use_free_names_and_move_undoes_as_a_group() {
        let dir = test_dir("batch-copy");
        let target = dir.join("t");
        std::fs::create_dir_all(&target).unwrap();
        std::fs::write(target.join("a.jpg"), b"old").unwrap();
        let files: Vec<PathBuf> = ["a.jpg", "b.jpg"]
            .iter()
            .map(|n| {
                let p = dir.join(n);
                std::fs::write(&p, n.as_bytes()).unwrap();
                p
            })
            .collect();
        let (done, cancel) = progress();
        let p = Progress {
            done: &done,
            cancel: &cancel,
        };
        let s = copy_all(&files, &target, &p);
        assert_eq!(s.done, 2);
        assert_eq!(std::fs::read(target.join("a.jpg")).unwrap(), b"old");
        assert_eq!(std::fs::read(target.join("a (2).jpg")).unwrap(), b"a.jpg");
        let mut s = move_all(&files, &target, &p);
        assert_eq!((s.done, s.removed.len()), (2, 2));
        assert!(!files[0].exists() && target.join("a (3).jpg").exists());
        s.undo().unwrap().undo().unwrap();
        assert!(files[0].exists() && files[1].exists());
    }

    #[test]
    fn exif_dates_batch_skips_and_undoes_exactly() {
        use crate::meta::dates::tests::jpeg_with_dates;
        let dir = test_dir("batch-dates");
        let good = dir.join("a.jpg");
        let no_exif = dir.join("b.jpg");
        let zero = dir.join("c.jpg");
        let png = dir.join("d.png");
        let original = jpeg_with_dates(
            true,
            Some("2020:01:01 00:00:00"),
            Some("2024:12:31 23:30:00"),
            Some("2024:12:31 23:30:05"),
        );
        std::fs::write(&good, &original).unwrap();
        std::fs::write(&no_exif, jpeg(16, 16)).unwrap();
        std::fs::write(
            &zero,
            jpeg_with_dates(false, None, Some("0000:00:00 00:00:00"), None),
        )
        .unwrap();
        image::RgbaImage::new(4, 4).save(&png).unwrap();
        // An old modification date, to see that it stays.
        let old_time = SystemTime::UNIX_EPOCH + Duration::from_secs(1_500_000_000);
        set_mtime(&good, old_time).unwrap();
        let zero_before = std::fs::read(&zero).unwrap();
        let paths = vec![good.clone(), no_exif.clone(), zero.clone(), png.clone()];
        let job = DateJob {
            fields: vec![Field::Original, Field::Digitized],
            edit: Edit::Shift(3600),
            set_mtime: false,
        };
        let (done, cancel) = progress();
        let mut s = change_dates_all(
            &paths,
            &job,
            &Progress {
                done: &done,
                cancel: &cancel,
            },
        );
        assert_eq!((s.done, s.skipped, s.failed), (1, 3, 0));
        let after = std::fs::read(&good).unwrap();
        let dates = dates::read(&after).unwrap();
        assert!(dates.contains(&(Field::Original, "2025:01:01 00:30:00".into())));
        assert!(dates.contains(&(Field::Digitized, "2025:01:01 00:30:05".into())));
        // The field not chosen stays; the modification date stays.
        assert!(dates.contains(&(Field::Modified, "2020:01:01 00:00:00".into())));
        assert_eq!(
            std::fs::metadata(&good).unwrap().modified().unwrap(),
            old_time
        );
        assert_eq!(after.len(), original.len());
        // Skipped files are untouched.
        assert_eq!(std::fs::read(&zero).unwrap(), zero_before);
        // Undo: byte for byte.
        s.undo().unwrap().undo().unwrap();
        assert_eq!(std::fs::read(&good).unwrap(), original);
        assert_eq!(
            std::fs::metadata(&good).unwrap().modified().unwrap(),
            old_time
        );
    }

    #[test]
    fn exif_dates_can_set_the_file_date_and_undo_it() {
        use crate::meta::dates::tests::jpeg_with_dates;
        let dir = test_dir("batch-dates-mtime");
        let f = dir.join("a.jpg");
        std::fs::write(
            &f,
            jpeg_with_dates(true, None, Some("2024:05:01 12:00:00"), None),
        )
        .unwrap();
        let old_time = std::fs::metadata(&f).unwrap().modified().unwrap();
        let job = DateJob {
            fields: vec![Field::Original],
            edit: Edit::Set(Civil::parse_exif("2010:06:15 08:30:00").unwrap()),
            set_mtime: true,
        };
        let DatesChanged::Done(restore) = change_dates(&f, &job).unwrap() else {
            panic!("should change");
        };
        let want = crate::platform::local_to_unix(
            Civil::parse_exif("2010:06:15 08:30:00").unwrap().to_secs(),
        );
        let got = std::fs::metadata(&f)
            .unwrap()
            .modified()
            .unwrap()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64;
        assert_eq!(got, want);
        restore.undo().unwrap();
        assert_eq!(std::fs::metadata(&f).unwrap().modified().unwrap(), old_time);
    }

    #[test]
    fn iptc_batch_skips_and_undoes_exactly() {
        use crate::meta::iptc::{Iptc, TITLE};
        use crate::meta::iptc_write::KeywordMode;
        let dir = test_dir("batch-iptc");
        let plain = dir.join("a.jpg");
        let tagged = dir.join("b.jpg");
        let png = dir.join("c.png");
        let long = dir.join("d.jpg");
        let original = jpeg(16, 16);
        std::fs::write(&plain, &original).unwrap();
        let with = crate::meta::iptc::tests::jpeg_with_iptc(
            &original,
            vec![crate::meta::iptc::Dataset {
                record: 2,
                number: TITLE,
                data: b"old".to_vec(),
            }],
        );
        std::fs::write(&tagged, &with).unwrap();
        std::fs::write(&long, &original).unwrap();
        image::RgbaImage::new(4, 4).save(&png).unwrap();
        let old_time = SystemTime::UNIX_EPOCH + Duration::from_secs(1_500_000_000);
        set_mtime(&plain, old_time).unwrap();
        set_mtime(&tagged, old_time).unwrap();
        let png_before = std::fs::read(&png).unwrap();
        let job = IptcJob {
            edit: IptcEdit {
                title: Some("New".into()),
                keywords: Some((vec!["k".into()], KeywordMode::Add)),
                ..Default::default()
            },
            keep_date: true,
        };
        let (done, cancel) = progress();
        let p = Progress {
            done: &done,
            cancel: &cancel,
        };
        let paths = vec![plain.clone(), tagged.clone(), png.clone()];
        let mut s = change_iptc_all(&paths, &job, &p);
        assert_eq!((s.done, s.skipped, s.too_long, s.failed), (2, 1, 0, 0));
        assert_eq!(std::fs::read(&png).unwrap(), png_before);
        for f in [&plain, &tagged] {
            let iptc = Iptc::parse(&std::fs::read(f).unwrap()).unwrap();
            assert_eq!(iptc.text(TITLE).unwrap(), "New");
            assert_eq!(std::fs::metadata(f).unwrap().modified().unwrap(), old_time);
        }
        // Too long is counted apart.
        let big = IptcJob {
            edit: IptcEdit {
                caption: Some("x".repeat(40_000)),
                ..Default::default()
            },
            keep_date: true,
        };
        let s2 = change_iptc_all(std::slice::from_ref(&long), &big, &p);
        assert_eq!((s2.done, s2.skipped, s2.too_long), (0, 0, 1));
        assert_eq!(std::fs::read(&long).unwrap(), original);
        // Undo: byte for byte, also for the file that got a new segment.
        s.undo().unwrap().undo().unwrap();
        assert_eq!(std::fs::read(&plain).unwrap(), original);
        assert_eq!(std::fs::read(&tagged).unwrap(), with);
        assert_eq!(
            std::fs::metadata(&plain).unwrap().modified().unwrap(),
            old_time
        );
    }

    #[test]
    fn iptc_without_keep_date_changes_the_date_and_undo_restores_it() {
        let dir = test_dir("batch-iptc-date");
        let f = dir.join("a.jpg");
        std::fs::write(&f, jpeg(16, 16)).unwrap();
        let old_time = SystemTime::UNIX_EPOCH + Duration::from_secs(1_500_000_000);
        set_mtime(&f, old_time).unwrap();
        let job = IptcJob {
            edit: IptcEdit {
                title: Some("T".into()),
                ..Default::default()
            },
            keep_date: false,
        };
        let IptcChanged::Done(restore) = change_iptc(&f, &job).unwrap() else {
            panic!("should change");
        };
        assert_ne!(std::fs::metadata(&f).unwrap().modified().unwrap(), old_time);
        restore.undo().unwrap();
        assert_eq!(std::fs::metadata(&f).unwrap().modified().unwrap(), old_time);
    }

    /// A JPEG of `w` x `h` with a pattern that looks different in all eight orientations.
    fn asymmetric_jpeg(w: usize, h: usize, orientation: u16) -> Vec<u8> {
        let mut rgb = Vec::new();
        for y in 0..h {
            for x in 0..w {
                rgb.extend([
                    (x * 255 / w) as u8,
                    (y * 255 / h) as u8,
                    if x < 8 && y < 8 { 255 } else { 40 },
                ]);
            }
        }
        let image = turbojpeg::Image {
            pixels: rgb.as_slice(),
            width: w,
            pitch: w * 3,
            height: h,
            format: turbojpeg::PixelFormat::RGB,
        };
        let mut jpeg = turbojpeg::compress(image, 95, turbojpeg::Subsamp::Sub2x2)
            .unwrap()
            .to_vec();
        let mut app1 = b"Exif\0\0II*\0\x08\0\0\0\x01\0".to_vec();
        app1.extend([
            0x12,
            0x01,
            3,
            0,
            1,
            0,
            0,
            0,
            orientation as u8,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
        ]);
        let mut seg = vec![0xFF, 0xE1];
        seg.extend(((app1.len() + 2) as u16).to_be_bytes());
        seg.extend(app1);
        jpeg.splice(2..2, seg);
        jpeg
    }

    fn rgb(bytes: &[u8]) -> (Vec<[u8; 3]>, [usize; 2]) {
        let img = turbojpeg::decompress(bytes, turbojpeg::PixelFormat::RGB).unwrap();
        let px = img.pixels.as_chunks::<3>().0.to_vec();
        (px, [img.width, img.height])
    }

    fn max_diff(a: &[[u8; 3]], b: &[[u8; 3]]) -> u8 {
        a.iter()
            .zip(b)
            .flat_map(|(p, q)| p.iter().zip(q).map(|(x, y)| x.abs_diff(*y)))
            .max()
            .unwrap_or(0)
    }

    #[test]
    fn auto_rotate_all_eight_orientations_and_undo() {
        let dir = test_dir("auto-rotate-8");
        for value in 1u16..=8 {
            let o = Orientation::from_exif(value.into());
            let path = dir.join(format!("o{value}.jpg"));
            let original = asymmetric_jpeg(32, 16, value);
            std::fs::write(&path, &original).unwrap();
            let (stored, size) = rgb(&original);
            let (upright, upright_size) = o.apply(&stored, size);
            let r = auto_rotate_file(&path, true).unwrap();
            if value == 1 {
                assert_eq!(r, AutoRotated::Skipped);
                assert_eq!(std::fs::read(&path).unwrap(), original);
                continue;
            }
            assert_eq!(r, AutoRotated::Done(o), "orientation {value}");
            let bytes = std::fs::read(&path).unwrap();
            assert_eq!(
                crate::decode::orientation::read(&bytes),
                Orientation::Normal
            );
            let (now, now_size) = rgb(&bytes);
            assert_eq!(now_size, upright_size, "orientation {value}");
            assert!(max_diff(&now, &upright) <= 12, "orientation {value}");
            // Undo gives the old tag value and the stored pixels back, exactly.
            unrotate_file(&path, o, true).unwrap();
            let back = std::fs::read(&path).unwrap();
            let read = crate::decode::orientation::read(&back);
            assert_eq!(read, o);
            assert_eq!(read.exif_value(), value);
            let (px, sz) = rgb(&back);
            assert_eq!((sz, &px), (size, &stored), "orientation {value}");
        }
    }

    #[test]
    fn auto_rotate_trims_an_odd_size_and_the_batch_undoes() {
        let dir = test_dir("auto-rotate-batch");
        let odd = dir.join("odd.jpg");
        let good = dir.join("good.jpg");
        let upright = dir.join("upright.jpg");
        let plain = dir.join("plain.jpg");
        let png = dir.join("p.png");
        std::fs::write(&odd, asymmetric_jpeg(36, 20, 6)).unwrap();
        std::fs::write(&good, asymmetric_jpeg(32, 16, 5)).unwrap();
        std::fs::write(&upright, asymmetric_jpeg(32, 16, 1)).unwrap();
        std::fs::write(&plain, jpeg(32, 16)).unwrap();
        image::save_buffer(&png, &[0u8; 12], 2, 2, image::ColorType::Rgb8).unwrap();
        let keep = |p: &Path| std::fs::read(p).unwrap();
        let (upright_before, plain_before, png_before) = (keep(&upright), keep(&plain), keep(&png));
        let (done, cancel) = progress();
        let paths = vec![
            odd.clone(),
            good.clone(),
            upright.clone(),
            plain.clone(),
            png.clone(),
        ];
        let mut s = auto_rotate_all(
            &paths,
            true,
            &Progress {
                done: &done,
                cancel: &cancel,
            },
        );
        assert_eq!((s.done, s.trimmed, s.skipped, s.failed), (2, 1, 3, 0));
        assert_eq!(s.changed, vec![odd.clone(), good.clone()]);
        // Skipped files are untouched.
        assert_eq!(keep(&upright), upright_before);
        assert_eq!(keep(&plain), plain_before);
        assert_eq!(keep(&png), png_before);
        // The odd one lost its partial edge: 36x20 turned is 20x36, the 4 px strip is cut.
        assert_eq!(size_of(&odd), (16, 36));
        assert_eq!(size_of(&good), (16, 32));
        // One undo group puts both tags back.
        s.undo().unwrap().undo().unwrap();
        for (path, value) in [(&odd, 6), (&good, 5)] {
            let o = crate::decode::orientation::read(&keep(path));
            assert_eq!(o.exif_value(), value);
        }
    }
}
