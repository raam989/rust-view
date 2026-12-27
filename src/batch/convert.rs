//! Batch conversion core (UI-free): decode, turn, resize, sharpen, watermark, encode, write.
//!
//! Per image the order is: decode at full size (EXIF turn applied) -> turn -> resize ->
//! sharpen -> watermark -> encode -> atomic write. Workers run in parallel on whole images
//! (`std::thread::scope`), the cancel flag is checked between images.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use crate::decode::{self, MAX_PIXELS, Orientation};
use crate::editor::effects::Effect;
use crate::editor::effects::watermark::Watermark;
use crate::editor::ops;
use crate::editor::pixels::Pixels;
use crate::editor::save::{self, Format};
use crate::files::batch::Progress;
use crate::files::{self, lossless, marks::SaveMark};
use crate::media::{self, Kind};

use super::pattern;

/// The output format.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutFormat {
    /// The source's own format; a source we cannot write (GIF, HEIC, SVG...) becomes PNG.
    Keep,
    To(Format),
}

/// How to resize.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ResizeMode {
    None,
    /// The longer side becomes this many pixels.
    LongSide(u32),
    /// As large as possible inside `w` x `h`, keeping the proportions.
    Fit {
        w: u32,
        h: u32,
    },
    /// Percent of the current size.
    Percent(f32),
}

/// Where the outputs go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OutDir {
    /// A subfolder next to each source (default "converted").
    Beside(String),
    Folder(PathBuf),
}

/// What happens when the output name is taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Conflict {
    /// "kep (2).jpg", "kep (3).jpg"...
    Number,
    Skip,
    /// Replace the file, except when it is a source of this batch (then skipped).
    Overwrite,
}

/// What the output name (without extension) is made from. The extension comes from the format.
#[derive(Clone)]
pub enum Naming {
    /// The source's name.
    Original,
    /// A function of the image (M9.2 plugs the name pattern in here).
    With(Arc<dyn Fn(&NameCtx) -> String + Send + Sync>),
}

/// What a naming function may use.
pub struct NameCtx<'a> {
    /// Position of the source in the list given to `convert_all`.
    pub index: usize,
    pub source: &'a Path,
    /// Size of the output image in pixels.
    pub size: [usize; 2],
}

#[derive(Clone)]
pub struct ConvertJob {
    pub format: OutFormat,
    /// JPEG quality 1-100.
    pub quality: u8,
    pub resize: ResizeMode,
    /// Never enlarge (only used with `resize`).
    pub only_shrink: bool,
    /// Extra turn on top of the EXIF orientation, which always applies.
    pub turn: Orientation,
    /// `Effect::Sharpen` settings.
    pub sharpen: Option<(u32, f32)>,
    pub watermark: Option<Watermark>,
    /// Carry EXIF over from a JPEG source (orientation reset to 1).
    pub keep_exif: bool,
    /// The output gets the source's modification date.
    pub keep_date: bool,
    pub out_dir: OutDir,
    pub naming: Naming,
    pub conflict: Conflict,
}

impl Default for ConvertJob {
    fn default() -> Self {
        Self {
            format: OutFormat::Keep,
            quality: 90,
            resize: ResizeMode::None,
            only_shrink: true,
            turn: Orientation::Normal,
            sharpen: None,
            watermark: None,
            keep_exif: true,
            keep_date: false,
            out_dir: OutDir::Beside("converted".to_owned()),
            naming: Naming::Original,
            conflict: Conflict::Number,
        }
    }
}

/// What a conversion did.
#[derive(Debug, Default)]
pub struct ConvertSummary {
    pub done: usize,
    /// Output name taken and the rule is `Skip`.
    pub skipped_exists: usize,
    /// The output would have replaced a source of the batch (its own or another one).
    pub skipped_same: usize,
    /// Video, audio or not an image.
    pub skipped_media: usize,
    /// Animated sources and multi-page TIFFs: only the first frame or page was converted.
    pub first_frame_only: usize,
    /// EXIF was wanted and present, but the format cannot carry it (TIFF, BMP).
    pub exif_dropped: usize,
    pub failed: usize,
    pub cancelled: bool,
    pub first_error: Option<String>,
    /// The files written, in input order.
    pub outputs: Vec<PathBuf>,
}

/// The result for one image.
enum Outcome {
    Done {
        output: PathBuf,
        first_frame_only: bool,
        exif_dropped: bool,
    },
    SkippedExists,
    SkippedSame,
    SkippedMedia,
    Failed(String),
}

/// Half the cores, at least 2, at most 6: a worker holds a whole image in memory and the
/// effects use several threads inside.
pub fn worker_count() -> usize {
    let cores = std::thread::available_parallelism().map_or(2, |n| n.get());
    (cores / 2).clamp(2, 6)
}

/// Converts every path with `job`, on `worker_count()` threads.
pub fn convert_all(paths: &[PathBuf], job: &ConvertJob, p: &Progress) -> ConvertSummary {
    convert_with(paths, job, p, worker_count())
}

fn convert_with(
    paths: &[PathBuf],
    job: &ConvertJob,
    p: &Progress,
    workers: usize,
) -> ConvertSummary {
    let next = AtomicUsize::new(0);
    let sources: HashSet<crate::platform::FileKey> = paths
        .iter()
        .filter_map(|p| crate::platform::file_key(p))
        .collect();
    let results: Mutex<Vec<(usize, Outcome)>> = Mutex::new(Vec::new());
    let cancelled = std::sync::atomic::AtomicBool::new(false);
    std::thread::scope(|scope| {
        for _ in 0..workers.max(1) {
            scope.spawn(|| {
                loop {
                    if p.cancel.load(Ordering::Relaxed) {
                        cancelled.store(true, Ordering::Relaxed);
                        break;
                    }
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(path) = paths.get(i) else { break };
                    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        convert_one(i, path, job, &sources)
                    }))
                    .unwrap_or_else(|_| Outcome::Failed("internal error".to_owned()));
                    results.lock().unwrap().push((i, outcome));
                    p.done.fetch_add(1, Ordering::Relaxed);
                }
            });
        }
    });
    let mut results = results.into_inner().unwrap();
    results.sort_by_key(|(i, _)| *i);
    let mut s = ConvertSummary {
        cancelled: cancelled.load(Ordering::Relaxed),
        ..Default::default()
    };
    for (_, outcome) in results {
        match outcome {
            Outcome::Done {
                output,
                first_frame_only,
                exif_dropped,
            } => {
                s.done += 1;
                s.first_frame_only += first_frame_only as usize;
                s.exif_dropped += exif_dropped as usize;
                s.outputs.push(output);
            }
            Outcome::SkippedExists => s.skipped_exists += 1,
            Outcome::SkippedSame => s.skipped_same += 1,
            Outcome::SkippedMedia => s.skipped_media += 1,
            Outcome::Failed(e) => {
                s.failed += 1;
                s.first_error.get_or_insert(e);
            }
        }
    }
    s
}

/// The size after `mode`, or None if the image stays as it is.
pub fn resized_size(size: [usize; 2], mode: ResizeMode, only_shrink: bool) -> Option<[usize; 2]> {
    let [w, h] = size;
    let scale = match mode {
        ResizeMode::None => return None,
        ResizeMode::LongSide(n) => n as f64 / w.max(h).max(1) as f64,
        ResizeMode::Fit { w: fw, h: fh } => {
            (fw as f64 / w.max(1) as f64).min(fh as f64 / h.max(1) as f64)
        }
        ResizeMode::Percent(pct) => pct as f64 / 100.0,
    };
    if !scale.is_finite() || scale <= 0.0 || (only_shrink && scale >= 1.0) {
        return None;
    }
    let out = [
        ((w as f64 * scale).round() as usize).max(1),
        ((h as f64 * scale).round() as usize).max(1),
    ];
    (out != size).then_some(out)
}

fn convert_one(
    index: usize,
    path: &Path,
    job: &ConvertJob,
    sources: &HashSet<crate::platform::FileKey>,
) -> Outcome {
    if media::kind(path) != Some(Kind::Image) {
        return Outcome::SkippedMedia;
    }
    match convert_image(index, path, job, sources) {
        Ok(o) => o,
        Err(e) => Outcome::Failed(format!("{}: {e}", path.display())),
    }
}

fn convert_image(
    index: usize,
    path: &Path,
    job: &ConvertJob,
    sources: &HashSet<crate::platform::FileKey>,
) -> Result<Outcome, String> {
    let decoded = decode::decode(path, None).map_err(|e| e.code().to_owned())?;
    let first_frame_only = decode::animation::is_multi_frame(&decoded, path);
    let format = output_format(path, job.format);

    // 1. EXIF turn, 2. the job's turn
    let mut px = Pixels::from_decoded(&decoded.image, decoded.orientation);
    drop(decoded);
    if job.turn != Orientation::Normal {
        px = px.turn(job.turn);
    }
    // 3. resize
    if let Some([w, h]) = resized_size(px.size(), job.resize, job.only_shrink) {
        if w.saturating_mul(h) > MAX_PIXELS {
            return Err("too large".to_owned());
        }
        px = ops::resize(&px, w, h);
    }
    // 4. sharpen, 5. watermark
    if let Some((amount, radius)) = job.sharpen {
        px = Effect::Sharpen { amount, radius }.apply(&px);
    }
    if let Some(w) = &job.watermark {
        px = Effect::Watermark(w.clone()).apply(&px);
    }

    // 6. encode
    let original = if job.keep_exif || format == Format::Jpeg {
        std::fs::read(path)
            .ok()
            .filter(|b| b.starts_with(&[0xFF, 0xD8, 0xFF]))
    } else {
        None
    };
    let has_exif = job.keep_exif && original.as_deref().is_some_and(has_exif);
    let mut bytes = save::encode(
        &px,
        format,
        job.quality,
        original.as_deref().and_then(lossless::subsampling),
        original.as_deref().filter(|_| job.keep_exif),
    )?;
    let exif_dropped = has_exif && matches!(format, Format::Tiff | Format::Bmp);
    let jpeg_out = format == Format::Jpeg;
    let carried = jpeg_out && job.keep_exif && original.is_some();
    let mark = SaveMark::new(Some(path), None, jpeg_out, carried);
    mark.apply(&mut bytes);

    // 7. name and atomic write
    let dir = out_folder(path, &job.out_dir);
    let stem = match &job.naming {
        Naming::Original => path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default(),
        Naming::With(f) => f(&NameCtx {
            index,
            source: path,
            size: px.size(),
        }),
    };
    let name = format!("{}.{}", pattern::safe_stem(&stem), extension(path, format));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mtime = job
        .keep_date
        .then(|| std::fs::metadata(path).and_then(|m| m.modified()).ok())
        .flatten();
    let target = dir.join(&name);
    let output = match job.conflict {
        Conflict::Number => write_numbered(&dir, &name, &bytes, mtime)?,
        Conflict::Skip => match write_new(&target, &bytes, mtime, false) {
            Ok(()) => target,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                return Ok(Outcome::SkippedExists);
            }
            Err(e) => return Err(e.to_string()),
        },
        Conflict::Overwrite => {
            let is_source =
                crate::platform::file_key(&target).is_some_and(|k| sources.contains(&k));
            if is_source || same_file(path, &target) {
                return Ok(Outcome::SkippedSame);
            }
            write_new(&target, &bytes, mtime, true).map_err(|e| e.to_string())?;
            target
        }
    };
    mark.finish(&output);
    Ok(Outcome::Done {
        output,
        first_frame_only,
        exif_dropped,
    })
}

fn has_exif(jpeg: &[u8]) -> bool {
    lossless::exif_block_for_save(jpeg).is_some()
}

fn same_file(a: &Path, b: &Path) -> bool {
    a == b || crate::platform::same_file(a, b)
}

/// The format a source is written as.
pub fn output_format(source: &Path, out: OutFormat) -> Format {
    match out {
        OutFormat::To(f) => f,
        OutFormat::Keep => Format::from_path(source).unwrap_or(Format::Png),
    }
}

/// The folder the output of `source` goes to.
pub fn out_folder(source: &Path, out: &OutDir) -> PathBuf {
    match out {
        OutDir::Beside(sub) => source.parent().unwrap_or(Path::new(".")).join(sub),
        OutDir::Folder(d) => d.clone(),
    }
}

/// The output extension: the source's own when the format is unchanged, else the format's.
pub fn extension(source: &Path, format: Format) -> String {
    match source
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
    {
        Some(e) if Format::from_path(source) == Some(format) => e,
        _ => format.extensions()[0].to_owned(),
    }
}

/// Writes `bytes` to a temporary file and renames it to `target`: over an existing file
/// if `replace`, else failing with `AlreadyExists`.
fn write_new(
    target: &Path,
    bytes: &[u8],
    mtime: Option<SystemTime>,
    replace: bool,
) -> std::io::Result<()> {
    let mut options = files::WriteOptions::new(if replace {
        files::WriteMode::Replace
    } else {
        files::WriteMode::NoReplace
    });
    options.mtime = mtime;
    files::write_atomic_bytes(target, bytes, &options)
}

/// Writes to the first free name ("kep.jpg", "kep (2).jpg"...). A name taken in the
/// meantime (by another worker) just means the next number.
fn write_numbered(
    dir: &Path,
    name: &str,
    bytes: &[u8],
    mtime: Option<SystemTime>,
) -> Result<PathBuf, String> {
    loop {
        let target = files::free_name(dir, name, files::taken);
        match write_new(&target, bytes, mtime, false) {
            Ok(()) => return Ok(target),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::tests::test_dir;
    use std::sync::atomic::AtomicBool;

    fn progress() -> (AtomicUsize, AtomicBool) {
        (AtomicUsize::new(0), AtomicBool::new(false))
    }

    fn run(paths: &[PathBuf], job: &ConvertJob) -> ConvertSummary {
        let (done, cancel) = progress();
        convert_all(
            paths,
            job,
            &Progress {
                done: &done,
                cancel: &cancel,
            },
        )
    }

    /// Red left half, blue right half.
    fn halves(w: usize, h: usize) -> Vec<[u8; 3]> {
        (0..w * h)
            .map(|i| {
                if i % w < w / 2 {
                    [255, 0, 0]
                } else {
                    [0, 0, 255]
                }
            })
            .collect()
    }

    fn write_jpeg(path: &Path, w: usize, h: usize, orientation: Option<u8>) {
        let rgb = halves(w, h).concat();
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
        if let Some(o) = orientation {
            let mut tiff = b"II*\0\x08\0\0\0\x01\0".to_vec();
            tiff.extend([0x12, 0x01, 3, 0, 1, 0, 0, 0, o, 0, 0, 0, 0, 0, 0, 0]);
            let mut app1 = b"Exif\0\0".to_vec();
            app1.extend(tiff);
            let mut seg = vec![0xFF, 0xE1];
            seg.extend(((app1.len() + 2) as u16).to_be_bytes());
            seg.extend(app1);
            jpeg.splice(2..2, seg);
        }
        std::fs::write(path, jpeg).unwrap();
    }

    fn write_png(path: &Path, w: usize, h: usize) {
        let rgb = halves(w, h).concat();
        image::save_buffer(path, &rgb, w as u32, h as u32, image::ColorType::Rgb8).unwrap();
    }

    fn size_of(path: &Path) -> [usize; 2] {
        let d = decode::decode(path, None).unwrap();
        let p = Pixels::from_decoded(&d.image, d.orientation);
        p.size()
    }

    fn job() -> ConvertJob {
        ConvertJob {
            out_dir: OutDir::Beside("out".to_owned()),
            ..Default::default()
        }
    }

    #[test]
    fn resize_sizes() {
        let s = [400, 200];
        let f = |m, shrink| resized_size(s, m, shrink);
        assert_eq!(f(ResizeMode::None, true), None);
        assert_eq!(f(ResizeMode::LongSide(100), true), Some([100, 50]));
        assert_eq!(f(ResizeMode::LongSide(800), true), None);
        assert_eq!(f(ResizeMode::LongSide(800), false), Some([800, 400]));
        assert_eq!(f(ResizeMode::Fit { w: 100, h: 100 }, true), Some([100, 50]));
        assert_eq!(f(ResizeMode::Fit { w: 1000, h: 50 }, true), Some([100, 50]));
        assert_eq!(f(ResizeMode::Percent(25.0), true), Some([100, 50]));
        assert_eq!(f(ResizeMode::Percent(0.0), false), None);
        assert_eq!(
            resized_size([3, 1], ResizeMode::Percent(10.0), true),
            Some([1, 1])
        );
    }

    #[test]
    fn converts_format_size_and_turn() {
        let dir = test_dir("convert-basic");
        let src = dir.join("a.png");
        write_png(&src, 40, 20);
        let mut j = job();
        j.format = OutFormat::To(Format::Jpeg);
        j.resize = ResizeMode::LongSide(20);
        j.turn = Orientation::Rotate90;
        let s = run(std::slice::from_ref(&src), &j);
        assert_eq!((s.done, s.failed), (1, 0), "{:?}", s.first_error);
        let out = dir.join("out/a.jpg");
        assert_eq!(s.outputs, vec![out.clone()]);
        // 40x20 -> 20x10 -> turned 10x20
        assert_eq!(size_of(&out), [10, 20]);
        assert!(src.exists());
    }

    #[test]
    fn every_format_is_written() {
        let dir = test_dir("convert-formats");
        let src = dir.join("a.png");
        write_png(&src, 16, 8);
        for f in Format::ALL {
            let mut j = job();
            j.format = OutFormat::To(f);
            let s = run(std::slice::from_ref(&src), &j);
            assert_eq!(s.done, 1, "{f:?}: {:?}", s.first_error);
            let out = &s.outputs[0];
            assert_eq!(Format::from_path(out), Some(f));
            assert_eq!(size_of(out), [16, 8]);
        }
    }

    #[test]
    fn keep_format_and_unwritable_source() {
        let dir = test_dir("convert-keep");
        write_jpeg(&dir.join("a.jpeg"), 16, 8, None);
        write_png(&dir.join("b.png"), 16, 8);
        let s = run(&[dir.join("a.jpeg"), dir.join("b.png")], &job());
        assert_eq!(s.done, 2);
        assert!(dir.join("out/a.jpeg").exists());
        assert!(dir.join("out/b.png").exists());
        // A GIF source cannot be written as GIF: becomes PNG.
        let gif = dir.join("c.gif");
        image::save_buffer(&gif, &[0u8; 4 * 4 * 3], 4, 4, image::ColorType::Rgb8).unwrap();
        let s = run(&[gif], &job());
        assert_eq!(s.done, 1, "{:?}", s.first_error);
        assert!(dir.join("out/c.png").exists());
    }

    #[test]
    fn exif_turn_applies_and_orientation_resets() {
        let dir = test_dir("convert-exif");
        let src = dir.join("a.jpg");
        write_jpeg(&src, 32, 16, Some(6)); // stored 32x16, shown 16x32
        let s = run(std::slice::from_ref(&src), &job());
        assert_eq!(s.done, 1, "{:?}", s.first_error);
        let out = &s.outputs[0];
        let d = decode::decode(out, None).unwrap();
        assert_eq!(d.orientation, Orientation::Normal);
        assert_eq!([d.image.width(), d.image.height()], [16, 32]);
        // Without keep_exif the EXIF block is gone.
        let mut j = job();
        j.keep_exif = false;
        j.conflict = Conflict::Overwrite;
        let s = run(&[src], &j);
        let bytes = std::fs::read(&s.outputs[0]).unwrap();
        assert!(lossless::exif_block_for_save(&bytes).is_none());
    }

    #[test]
    fn exif_is_carried_to_png() {
        let dir = test_dir("convert-exif-png");
        let src = dir.join("a.jpg");
        write_jpeg(&src, 32, 16, Some(3));
        let mut j = job();
        j.format = OutFormat::To(Format::Png);
        let s = run(&[src], &j);
        assert_eq!(s.done, 1, "{:?}", s.first_error);
        assert_eq!(s.exif_dropped, 0);
        let mut j = job();
        j.format = OutFormat::To(Format::Bmp);
        let s = run(&[dir.join("a.jpg")], &j);
        assert_eq!(s.exif_dropped, 1);
    }

    #[test]
    fn sharpen_and_watermark_change_pixels() {
        use crate::editor::effects::watermark::{Placement, WatermarkContent};
        let dir = test_dir("convert-effects");
        let src = dir.join("a.png");
        // A soft edge (sharpening clamps pure red / blue, so use mid greys).
        let grey: Vec<u8> = (0..64 * 32)
            .flat_map(|i| if i % 64 < 32 { [100u8; 3] } else { [150u8; 3] })
            .collect();
        image::save_buffer(&src, &grey, 64, 32, image::ColorType::Rgb8).unwrap();
        let plain = run(std::slice::from_ref(&src), &job());
        let mut j = job();
        j.sharpen = Some((200, 1.5));
        let sharp = run(std::slice::from_ref(&src), &j);
        j.sharpen = None;
        j.watermark = Some(Watermark {
            content: WatermarkContent::Text {
                text: "W".into(),
                font: crate::fonts::default_family(),
                bold: true,
                color: [255, 255, 255],
                size_pct: 50.0,
            },
            placement: Placement::Anchor(4),
            margin_pct: 0.0,
            opacity_pct: 100,
            rotation_deg: 0.0,
        });
        let marked = run(std::slice::from_ref(&src), &j);
        let bytes = |s: &ConvertSummary| std::fs::read(&s.outputs[0]).unwrap();
        assert_ne!(bytes(&plain), bytes(&sharp));
        assert_ne!(bytes(&plain), bytes(&marked));
    }

    #[test]
    fn name_clash_rules() {
        let dir = test_dir("convert-clash");
        let src = dir.join("a.png");
        write_png(&src, 8, 8);
        let first = run(std::slice::from_ref(&src), &job());
        assert_eq!(first.outputs, vec![dir.join("out/a.png")]);
        // Number (default)
        let second = run(std::slice::from_ref(&src), &job());
        assert_eq!(second.outputs, vec![dir.join("out/a (2).png")]);
        // Skip
        let mut j = job();
        j.conflict = Conflict::Skip;
        let s = run(std::slice::from_ref(&src), &j);
        assert_eq!((s.done, s.skipped_exists), (0, 1));
        // Overwrite replaces the earlier output
        std::fs::write(dir.join("out/a.png"), b"old").unwrap();
        j.conflict = Conflict::Overwrite;
        let s = run(&[src], &j);
        assert_eq!(s.outputs, vec![dir.join("out/a.png")]);
        assert!(std::fs::metadata(dir.join("out/a.png")).unwrap().len() > 3);
        assert!(!dir.join("out/a (3).png").exists());
    }

    #[test]
    fn never_overwrites_the_source() {
        let dir = test_dir("convert-same");
        let src = dir.join("a.png");
        write_png(&src, 8, 8);
        let before = std::fs::read(&src).unwrap();
        let mut j = job();
        j.out_dir = OutDir::Beside(String::new()); // the source's own folder
        j.conflict = Conflict::Overwrite;
        let s = run(std::slice::from_ref(&src), &j);
        assert_eq!((s.done, s.skipped_same), (0, 1));
        assert_eq!(std::fs::read(&src).unwrap(), before);
        // Number: a new numbered file next to it
        j.conflict = Conflict::Number;
        let s = run(std::slice::from_ref(&src), &j);
        assert_eq!(s.outputs, vec![dir.join("a (2).png")]);
        assert_eq!(std::fs::read(&src).unwrap(), before);
    }

    #[test]
    fn never_overwrites_another_source_of_the_batch() {
        let dir = test_dir("convert-other-source");
        // b.jpg is converted to PNG as "a.png" (name pattern), which is the other source.
        let (a, b) = (dir.join("a.png"), dir.join("b.jpg"));
        write_png(&a, 8, 8);
        write_jpeg(&b, 16, 16, None);
        let (before_a, before_b) = (std::fs::read(&a).unwrap(), std::fs::read(&b).unwrap());
        let mut j = job();
        j.format = OutFormat::To(Format::Png);
        j.out_dir = OutDir::Beside(String::new());
        j.conflict = Conflict::Overwrite;
        j.naming = Naming::With(Arc::new(|_| "a".to_owned()));
        let s = run(&[a.clone(), b.clone()], &j);
        assert_eq!((s.done, s.skipped_same), (0, 2), "{:?}", s.first_error);
        assert_eq!(std::fs::read(&a).unwrap(), before_a);
        assert_eq!(std::fs::read(&b).unwrap(), before_b);
    }

    #[test]
    fn same_names_from_two_folders_get_numbers() {
        let dir = test_dir("convert-two-folders");
        std::fs::create_dir_all(dir.join("x")).unwrap();
        std::fs::create_dir_all(dir.join("y")).unwrap();
        let paths = [dir.join("x/a.png"), dir.join("y/a.png")];
        for p in &paths {
            write_png(p, 8, 8);
        }
        let mut j = job();
        j.out_dir = OutDir::Folder(dir.join("all"));
        let (done, cancel) = progress();
        let p = Progress {
            done: &done,
            cancel: &cancel,
        };
        let s = convert_with(&paths, &j, &p, 4);
        assert_eq!(s.done, 2);
        assert!(dir.join("all/a.png").exists());
        assert!(dir.join("all/a (2).png").exists());
    }

    #[test]
    fn naming_function_and_safe_names() {
        let dir = test_dir("convert-naming");
        let src = dir.join("a.png");
        write_png(&src, 8, 4);
        let mut j = job();
        j.naming = Naming::With(Arc::new(|c: &NameCtx| {
            format!("n{}_{}x{}/../x", c.index, c.size[0], c.size[1])
        }));
        let s = run(&[src], &j);
        assert_eq!(s.outputs, vec![dir.join("out/n0_8x4_.._x.png")]);
    }

    #[test]
    fn keeps_the_date_when_asked() {
        let dir = test_dir("convert-date");
        let src = dir.join("a.png");
        write_png(&src, 8, 8);
        let old = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
        std::fs::File::options()
            .write(true)
            .open(&src)
            .unwrap()
            .set_modified(old)
            .unwrap();
        let mut j = job();
        j.keep_date = true;
        let s = run(&[src], &j);
        let m = std::fs::metadata(&s.outputs[0])
            .unwrap()
            .modified()
            .unwrap();
        assert_eq!(m, old);
    }

    #[test]
    fn video_and_broken_files() {
        let dir = test_dir("convert-skip");
        std::fs::write(dir.join("v.mp4"), b"x").unwrap();
        std::fs::write(dir.join("bad.png"), b"not an image").unwrap();
        write_png(&dir.join("ok.png"), 8, 8);
        let s = run(
            &[dir.join("v.mp4"), dir.join("bad.png"), dir.join("ok.png")],
            &job(),
        );
        assert_eq!((s.done, s.skipped_media, s.failed), (1, 1, 1));
        assert!(s.first_error.is_some());
        assert!(!dir.join("out/v.mp4").exists());
    }

    #[test]
    fn animated_gif_gives_first_frame() {
        let dir = test_dir("convert-anim");
        let gif = dir.join("a.gif");
        {
            let mut enc = image::codecs::gif::GifEncoder::new(std::fs::File::create(&gif).unwrap());
            for c in [[255u8, 0, 0, 255], [0, 0, 255, 255]] {
                let img = image::RgbaImage::from_pixel(8, 8, image::Rgba(c));
                enc.encode_frame(image::Frame::new(img)).unwrap();
            }
        }
        let mut j = job();
        j.format = OutFormat::To(Format::Png);
        let s = run(&[gif], &j);
        assert_eq!((s.done, s.first_frame_only), (1, 1), "{:?}", s.first_error);
        let d = decode::decode(&s.outputs[0], None).unwrap();
        assert_eq!(
            d.image.pixels()[0].to_srgba_unmultiplied(),
            [255, 0, 0, 255]
        );
    }

    #[test]
    fn cancel_stops_between_images() {
        let dir = test_dir("convert-cancel");
        let paths: Vec<PathBuf> = (0..40)
            .map(|i| {
                let p = dir.join(format!("{i}.png"));
                write_png(&p, 256, 256);
                p
            })
            .collect();
        let (done, cancel) = progress();
        cancel.store(true, Ordering::Relaxed);
        let s = convert_all(
            &paths,
            &job(),
            &Progress {
                done: &done,
                cancel: &cancel,
            },
        );
        assert!(s.cancelled);
        assert_eq!(s.done, 0);
        // Cancelled midway: stops after at least one image, before all of them.
        let (done, cancel) = progress();
        let s = std::thread::scope(|sc| {
            sc.spawn(|| {
                while done.load(Ordering::Relaxed) < 1 {
                    std::thread::yield_now();
                }
                cancel.store(true, Ordering::Relaxed);
            });
            convert_with(
                &paths,
                &job(),
                &Progress {
                    done: &done,
                    cancel: &cancel,
                },
                1,
            )
        });
        assert!(s.cancelled);
        assert!(s.done >= 1 && s.done < 40, "done {}", s.done);
        assert_eq!(done.load(Ordering::Relaxed), s.done);
    }

    #[test]
    fn parallel_run_converts_everything() {
        let dir = test_dir("convert-parallel");
        let paths: Vec<PathBuf> = (0..20)
            .map(|i| {
                let p = dir.join(format!("{i}.png"));
                write_png(&p, 24, 12);
                p
            })
            .collect();
        let s = run(&paths, &job());
        assert_eq!(s.done, 20);
        let expected: Vec<PathBuf> = (0..20).map(|i| dir.join(format!("out/{i}.png"))).collect();
        assert_eq!(s.outputs, expected);
        assert!((2..=6).contains(&worker_count()));
    }

    /// Timing, not a check: `RV_BENCH_DIR=<folder of JPEGs> cargo test --release
    /// bench_convert_folder -- --ignored --nocapture`. Converts the folder to 1920 px, q90.
    #[test]
    #[ignore]
    fn bench_convert_folder() {
        let dir = PathBuf::from(std::env::var("RV_BENCH_DIR").expect("set RV_BENCH_DIR"));
        let mut paths: Vec<PathBuf> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| Some(e.ok()?.path()))
            .filter(|p| p.extension().is_some_and(|e| e == "jpg"))
            .collect();
        paths.sort();
        let job = ConvertJob {
            resize: ResizeMode::LongSide(1920),
            conflict: Conflict::Overwrite,
            ..Default::default()
        };
        for workers in [1, worker_count()] {
            let (done, cancel) = (
                AtomicUsize::new(0),
                std::sync::atomic::AtomicBool::new(false),
            );
            let t = std::time::Instant::now();
            let s = convert_with(
                &paths,
                &job,
                &Progress {
                    done: &done,
                    cancel: &cancel,
                },
                workers,
            );
            println!(
                "BENCH convert: {} files, {} workers, {:.2} s",
                s.done,
                workers,
                t.elapsed().as_secs_f64()
            );
        }
    }
}
