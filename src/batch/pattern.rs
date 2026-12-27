//! Name patterns for batch rename and batch convert: parsing, rendering, previews, clash
//! detection and the in-place rename core.
//!
//! Tokens: a run of `#` is the counter (as many digits as `#`s, never truncated),
//! `{name}` the original name without extension, `{date}` the shooting date `YYYY-MM-DD`
//! (EXIF DateTimeOriginal, else the file's modification date in local time), `{time}`
//! `hh-mm-ss`, `{w}` / `{h}` the image size. Anything else, including unknown `{...}`, is
//! literal text. Forbidden characters in the result become `_`.

use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use unicode_normalization::UnicodeNormalization;

use super::convert::{self, NameCtx, Naming, OutDir, OutFormat};
use crate::files::batch::Progress;
use crate::files::{self, Undo};
use crate::meta::dates::{self, Civil, Field};

#[derive(Debug, Clone, PartialEq, Eq)]
enum Part {
    Text(String),
    Counter(usize),
    Name,
    Date,
    Time,
    Width,
    Height,
}

/// A parsed name pattern with the counter's start number and step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pattern {
    parts: Vec<Part>,
    pub start: u64,
    pub step: u64,
}

/// What the tokens of one file are made from.
#[derive(Debug, Clone, Default)]
pub struct Fields {
    /// The original name without extension.
    pub name: String,
    pub date: Option<Civil>,
    pub size: Option<[usize; 2]>,
}

impl Pattern {
    pub fn parse(text: &str, start: u64, step: u64) -> Self {
        const TOKENS: [(&str, Part); 5] = [
            ("{name}", Part::Name),
            ("{date}", Part::Date),
            ("{time}", Part::Time),
            ("{w}", Part::Width),
            ("{h}", Part::Height),
        ];
        let mut parts = Vec::new();
        let mut lit = String::new();
        let mut rest = text;
        'outer: while let Some(c) = rest.chars().next() {
            if c == '#' {
                let n = rest.chars().take_while(|&c| c == '#').count();
                if !lit.is_empty() {
                    parts.push(Part::Text(std::mem::take(&mut lit)));
                }
                parts.push(Part::Counter(n));
                rest = &rest[n..];
                continue;
            }
            if c == '{' {
                for (name, part) in &TOKENS {
                    if rest.starts_with(name) {
                        if !lit.is_empty() {
                            parts.push(Part::Text(std::mem::take(&mut lit)));
                        }
                        parts.push(part.clone());
                        rest = &rest[name.len()..];
                        continue 'outer;
                    }
                }
            }
            lit.push(c);
            rest = &rest[c.len_utf8()..];
        }
        if !lit.is_empty() {
            parts.push(Part::Text(lit));
        }
        Self { parts, start, step }
    }

    pub fn needs_date(&self) -> bool {
        self.parts
            .iter()
            .any(|p| matches!(p, Part::Date | Part::Time))
    }

    pub fn needs_size(&self) -> bool {
        self.parts
            .iter()
            .any(|p| matches!(p, Part::Width | Part::Height))
    }

    /// The file name (without extension) of the `index`th file (0-based). Already safe.
    pub fn render(&self, index: usize, f: &Fields) -> String {
        let number = self
            .start
            .saturating_add((index as u64).saturating_mul(self.step));
        let mut out = String::new();
        for part in &self.parts {
            match part {
                Part::Text(t) => out.push_str(t),
                Part::Counter(digits) => out.push_str(&format!("{number:0digits$}")),
                Part::Name => out.push_str(&f.name),
                Part::Date => {
                    if let Some(c) = f.date {
                        out.push_str(&format!("{:04}-{:02}-{:02}", c.year, c.month, c.day));
                    }
                }
                Part::Time => {
                    if let Some(c) = f.date {
                        out.push_str(&format!("{:02}-{:02}-{:02}", c.hour, c.minute, c.second));
                    }
                }
                Part::Width => out.extend(f.size.map(|s| s[0].to_string())),
                Part::Height => out.extend(f.size.map(|s| s[1].to_string())),
            }
        }
        safe_stem(&out)
    }

    /// A naming function for `convert_all`; the tokens come from the source file and the
    /// output size.
    pub fn naming(&self) -> Naming {
        let pattern = self.clone();
        Naming::With(Arc::new(move |c: &NameCtx| {
            let mut f = fields(c.source, &pattern, |_| Some(c.size));
            f.size = Some(c.size);
            pattern.render(c.index, &f)
        }))
    }
}

/// A file-name-safe stem: no separators, no control characters, never empty.
pub fn safe_stem(stem: &str) -> String {
    let s: String = stem
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '/' | '\\' | ':') {
                '_'
            } else {
                c
            }
        })
        .collect();
    let s = s.trim().trim_start_matches('.').to_owned();
    if s.is_empty() { "image".to_owned() } else { s }
}

/// When the picture was taken: EXIF DateTimeOriginal (then Digitized, then DateTime), else
/// the file's modification time in local time.
pub fn capture_date(path: &Path) -> Option<Civil> {
    let mut head = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(1 << 20)
        .read_to_end(&mut head)
        .ok()?;
    if let Ok(found) = dates::read(&head) {
        for field in [Field::Original, Field::Digitized, Field::Modified] {
            let date = found
                .iter()
                .find(|(f, _)| *f == field)
                .and_then(|(_, text)| Civil::parse_exif(text));
            if date.is_some() {
                return date;
            }
        }
    }
    let unix = std::fs::metadata(path)
        .ok()?
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_secs() as i64;
    Civil::from_secs(unix + crate::platform::local_offset(unix))
}

/// The size as stored in the file header (cheap; the EXIF turn is not applied).
pub fn header_size(path: &Path) -> Option<[usize; 2]> {
    let (w, h) = image::image_dimensions(path).ok()?;
    Some([w as usize, h as usize])
}

/// The token values of `path`; only what the pattern needs is looked up.
fn fields(path: &Path, pattern: &Pattern, size_of: impl Fn(&Path) -> Option<[usize; 2]>) -> Fields {
    Fields {
        name: path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default(),
        date: pattern.needs_date().then(|| capture_date(path)).flatten(),
        size: pattern.needs_size().then(|| size_of(path)).flatten(),
    }
}

/// What the new names look like.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ext {
    /// Rename in place, the extension stays.
    Keep,
    /// Convert: the folder and the extension follow the job.
    Convert(OutFormat, OutDir),
}

/// The full new path of every file, in list order (that is the counter's order).
/// `size_of` gives the size for `{w}` / `{h}` (for converting: the size after resize and
/// turn; for renaming: `header_size`).
pub fn plan(
    paths: &[PathBuf],
    pattern: &Pattern,
    ext: &Ext,
    size_of: &dyn Fn(&Path) -> Option<[usize; 2]>,
) -> Vec<PathBuf> {
    paths
        .iter()
        .enumerate()
        .map(|(i, path)| {
            let stem = pattern.render(i, &fields(path, pattern, size_of));
            match ext {
                Ext::Keep => {
                    let name = match path.extension() {
                        Some(e) => format!("{stem}.{}", e.to_string_lossy()),
                        None => stem,
                    };
                    path.with_file_name(name)
                }
                Ext::Convert(format, dir) => {
                    let e = convert::extension(path, convert::output_format(path, *format));
                    convert::out_folder(path, dir).join(format!("{stem}.{e}"))
                }
            }
        })
        .collect()
}

/// The first `n` "old name -> new name" pairs, for the preview.
#[allow(dead_code)]
pub fn preview(
    paths: &[PathBuf],
    pattern: &Pattern,
    ext: &Ext,
    n: usize,
    size_of: &dyn Fn(&Path) -> Option<[usize; 2]>,
) -> Vec<(String, String)> {
    let first = &paths[..n.min(paths.len())];
    plan(first, pattern, ext, size_of)
        .into_iter()
        .zip(first)
        .map(|(new, old)| (file_name(old), file_name(&new)))
        .collect()
}

#[allow(dead_code)]
fn file_name(p: &Path) -> String {
    crate::files::name_of(p)
}

/// Comparable path: NFC normalized, lower case (macOS and Windows disks ignore case, and
/// the Mac may give names decomposed).
fn key(p: &Path) -> String {
    p.to_string_lossy().nfc().collect::<String>().to_lowercase()
}

/// The indexes of the targets that share a name with another one (same folder, ignoring
/// case and Unicode form), in order. Empty: no clash, the batch may start.
pub fn clashes(targets: &[PathBuf]) -> Vec<usize> {
    let mut count: HashMap<String, usize> = HashMap::new();
    let keys: Vec<String> = targets.iter().map(|t| key(t)).collect();
    for k in &keys {
        *count.entry(k.clone()).or_default() += 1;
    }
    (0..targets.len())
        .filter(|&i| count[&keys[i]] > 1)
        .collect()
}

/// What an in-place rename did.
#[derive(Debug, Default)]
pub struct RenameSummary {
    pub done: usize,
    /// The file already has the new name.
    pub skipped_same: usize,
    /// Another file (not part of the batch) has the new name.
    pub skipped_blocked: usize,
    pub failed: usize,
    pub cancelled: bool,
    pub first_error: Option<String>,
    /// `(old, new)` of the files renamed.
    pub renamed: Vec<(PathBuf, PathBuf)>,
}

impl RenameSummary {
    /// The whole rename as one undoable step (None if nothing was renamed).
    pub fn undo(&self) -> Option<Undo> {
        (!self.renamed.is_empty()).then(|| Undo::RenamedSet(self.renamed.clone()))
    }
}

/// Renames the files in place to the pattern (`paths` in the order the user sees them).
pub fn rename_all(paths: &[PathBuf], pattern: &Pattern, p: &Progress) -> RenameSummary {
    rename_all_with(paths, pattern, p, &files::rename_no_replace)
}

/// `rename_all` with the moving as a parameter (a fake that fails in tests).
pub fn rename_all_with(
    paths: &[PathBuf],
    pattern: &Pattern,
    p: &Progress,
    rename: &dyn Fn(&Path, &Path) -> std::io::Result<()>,
) -> RenameSummary {
    let mut s = RenameSummary::default();
    let targets = plan(paths, pattern, &Ext::Keep, &header_size);
    let clashing: HashSet<usize> = clashes(&targets).into_iter().collect();
    // Files that really move: everything that is not already right.
    let movers: Vec<usize> = (0..paths.len())
        .filter(|&i| {
            if paths[i] == targets[i] {
                s.skipped_same += 1;
                false
            } else if clashing.contains(&i) {
                s.failed += 1;
                s.first_error
                    .get_or_insert_with(|| format!("name clash: {}", targets[i].display()));
                false
            } else {
                true
            }
        })
        .collect();
    let mut movers = movers;
    loop {
        let leaving: HashSet<String> = movers.iter().map(|&i| key(&paths[i])).collect();
        let before = movers.len();
        // A `.xmp` at the new name blocks too, unless its picture moves away with it.
        movers.retain(|&i| !files::taken(&targets[i]) || leaving.contains(&key(&targets[i])));
        s.skipped_blocked += before - movers.len();
        if movers.len() == before {
            break;
        }
    }
    let pairs: Vec<(PathBuf, PathBuf)> = movers
        .iter()
        .map(|&i| (paths[i].clone(), targets[i].clone()))
        .collect();
    // The summary and its undo list pictures only.
    let result = files::with_sidecar_pairs(&pairs)
        .map_err(|e| files::SetFailure {
            error: e.to_string(),
            cancelled: false,
            stuck: Vec::new(),
        })
        .and_then(|all| files::rename_set(&all, rename, Some(p.cancel)));
    match result {
        Ok(()) => {
            s.done = pairs.len();
            s.renamed = pairs;
        }
        Err(f) => {
            let (stuck, sidecars): (Vec<_>, Vec<_>) =
                f.stuck.into_iter().partition(|pair| pairs.contains(pair));
            for (from, to) in sidecars {
                log::error!("sidecar {} is left at {}", from.display(), to.display());
            }
            s.cancelled = f.cancelled;
            s.failed += pairs.len() - stuck.len();
            s.done = stuck.len();
            s.renamed = stuck;
            s.first_error.get_or_insert(f.error);
        }
    }
    p.done.store(paths.len(), Ordering::Relaxed);
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::tests::test_dir;
    use std::sync::atomic::{AtomicBool, AtomicUsize};

    fn f(name: &str) -> Fields {
        Fields {
            name: name.to_owned(),
            ..Default::default()
        }
    }

    fn civil(y: i32, mo: u32, d: u32, h: u32, mi: u32, s: u32) -> Civil {
        Civil {
            year: y,
            month: mo,
            day: d,
            hour: h,
            minute: mi,
            second: s,
        }
    }

    fn write_png(path: &Path, w: u32, h: u32) {
        let rgb = vec![120u8; (w * h * 3) as usize];
        image::save_buffer(path, &rgb, w, h, image::ColorType::Rgb8).unwrap();
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    }

    fn touch(dir: &Path, name: &str) -> PathBuf {
        let p = dir.join(name);
        std::fs::write(&p, name).unwrap();
        p
    }

    fn progress() -> (AtomicUsize, AtomicBool) {
        (AtomicUsize::new(0), AtomicBool::new(false))
    }

    fn rename(paths: &[PathBuf], pat: &Pattern) -> RenameSummary {
        let (done, cancel) = progress();
        rename_all(
            paths,
            pat,
            &Progress {
                done: &done,
                cancel: &cancel,
            },
        )
    }

    #[test]
    fn counter_digits_start_and_step() {
        let p = Pattern::parse("nyaralas_###", 1, 1);
        assert_eq!(p.render(0, &f("x")), "nyaralas_001");
        assert_eq!(p.render(41, &f("x")), "nyaralas_042");
        assert_eq!(p.render(1233, &f("x")), "nyaralas_1234"); // never truncated
        let p = Pattern::parse("a#b##", 10, 5);
        assert_eq!(p.render(2, &f("x")), "a20b20");
        let p = Pattern::parse("#", 0, 0);
        assert_eq!(p.render(9, &f("x")), "0");
    }

    #[test]
    fn tokens_and_literals() {
        let mut fields = f("IMG_1");
        fields.date = Some(civil(2024, 5, 1, 7, 8, 9));
        fields.size = Some([800, 600]);
        let p = Pattern::parse("{name}_{date}_{time}_{w}x{h}", 1, 1);
        assert_eq!(p.render(0, &fields), "IMG_1_2024-05-01_07-08-09_800x600");
        assert!(p.needs_date() && p.needs_size());
        // Unknown braces, a lone brace and no-date stay as they are / empty.
        let p = Pattern::parse("{foo}{name", 1, 1);
        assert_eq!(p.render(0, &f("a")), "{foo}{name");
        assert!(!p.needs_date() && !p.needs_size());
        let p = Pattern::parse("[{date}]", 1, 1);
        assert_eq!(p.render(0, &f("a")), "[]");
    }

    #[test]
    fn forbidden_characters_become_underscores() {
        let p = Pattern::parse("a/b:c\\d{name}", 1, 1);
        assert_eq!(p.render(0, &f("x\ty")), "a_b_c_dx_y");
        assert_eq!(Pattern::parse("", 1, 1).render(0, &f("x")), "image");
        assert_eq!(
            Pattern::parse("..hidden", 1, 1).render(0, &f("x")),
            "hidden"
        );
    }

    #[test]
    fn date_comes_from_exif_then_from_the_file() {
        let dir = test_dir("pattern-date");
        // A JPEG-shaped file with EXIF DateTimeOriginal 2021-03-04 05:06:07.
        let mut tiff = b"II*\0\x08\0\0\0".to_vec();
        tiff.extend([
            1, 0, 0x69, 0x87, 4, 0, 1, 0, 0, 0, 0x1A, 0, 0, 0, 0, 0, 0, 0,
        ]);
        tiff.extend([
            1, 0, 0x03, 0x90, 2, 0, 20, 0, 0, 0, 0x30, 0, 0, 0, 0, 0, 0, 0,
        ]);
        tiff.extend([0; 4]); // pad to offset 0x30
        tiff.extend(b"2021:03:04 05:06:07\0");
        let mut jpeg = vec![0xFF, 0xD8, 0xFF, 0xE1];
        jpeg.extend(((tiff.len() + 8) as u16).to_be_bytes());
        jpeg.extend(b"Exif\0\0");
        jpeg.extend(tiff);
        jpeg.extend([0xFF, 0xD9]);
        let with = dir.join("a.jpg");
        std::fs::write(&with, jpeg).unwrap();
        assert_eq!(capture_date(&with), Some(civil(2021, 3, 4, 5, 6, 7)));
        // No EXIF: the modification time in local time.
        let plain = touch(&dir, "b.png");
        let old = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
        std::fs::File::options()
            .write(true)
            .open(&plain)
            .unwrap()
            .set_modified(old)
            .unwrap();
        let got = capture_date(&plain).unwrap();
        let expect = Civil::from_secs(1_000_000_000 + crate::platform::local_offset(1_000_000_000));
        assert_eq!(Some(got), expect);
    }

    #[test]
    fn plan_and_preview() {
        let dir = test_dir("pattern-plan");
        let a = dir.join("a.JPG");
        let b = dir.join("b.png");
        let p = Pattern::parse("pic_##", 5, 2);
        let size = |_: &Path| None;
        assert_eq!(
            plan(&[a.clone(), b.clone()], &p, &Ext::Keep, &size),
            vec![dir.join("pic_05.JPG"), dir.join("pic_07.png")]
        );
        let ext = Ext::Convert(
            OutFormat::To(crate::editor::save::Format::Jpeg),
            OutDir::Beside("out".into()),
        );
        assert_eq!(
            plan(&[a.clone(), b.clone()], &p, &ext, &size),
            vec![dir.join("out/pic_05.jpg"), dir.join("out/pic_07.jpg")]
        );
        assert_eq!(
            preview(&[a, b], &p, &Ext::Keep, 1, &size),
            vec![("a.JPG".to_owned(), "pic_05.JPG".to_owned())]
        );
        // {w}x{h} use the given size function.
        let p = Pattern::parse("{w}x{h}", 1, 1);
        let got = plan(&[dir.join("c.png")], &p, &Ext::Keep, &|_| Some([3, 2]));
        assert_eq!(got, vec![dir.join("3x2.png")]);
    }

    #[test]
    fn clash_detection_ignores_case_and_unicode_form() {
        let t = |s: &str| PathBuf::from(s);
        assert!(clashes(&[t("/d/a.jpg"), t("/d/b.jpg"), t("/e/a.jpg")]).is_empty());
        assert_eq!(
            clashes(&[t("/d/a.jpg"), t("/d/b.jpg"), t("/d/A.JPG")]),
            vec![0, 2]
        );
        // "ő" as one character and as o + combining double acute.
        assert_eq!(
            clashes(&[t("/d/\u{151}.jpg"), t("/d/o\u{30b}.jpg")]),
            vec![0, 1]
        );
    }

    #[test]
    fn renames_in_place_keeping_extensions() {
        let dir = test_dir("rename-basic");
        let paths = vec![touch(&dir, "x.jpg"), touch(&dir, "y.PNG"), touch(&dir, "z")];
        let s = rename(&paths, &Pattern::parse("img_##", 1, 1));
        assert_eq!((s.done, s.failed), (3, 0), "{:?}", s.first_error);
        assert_eq!(names(&dir), vec!["img_01.jpg", "img_02.PNG", "img_03"]);
        assert_eq!(
            std::fs::read_to_string(dir.join("img_02.PNG")).unwrap(),
            "y.PNG"
        );
    }

    #[test]
    fn same_name_is_skipped_and_blocked_name_is_never_overwritten() {
        let dir = test_dir("rename-skip");
        let a = touch(&dir, "a.jpg");
        let b = touch(&dir, "b_02.jpg");
        let other = touch(&dir, "b_01.jpg"); // not in the batch, in the way of `a`
        let s = rename(&[a, b], &Pattern::parse("b_##", 1, 1));
        assert_eq!((s.done, s.skipped_same, s.skipped_blocked), (0, 1, 1));
        assert_eq!(names(&dir), vec!["a.jpg", "b_01.jpg", "b_02.jpg"]);
        assert_eq!(std::fs::read_to_string(other).unwrap(), "b_01.jpg");
    }

    #[test]
    fn one_blocked_rename_blocks_only_the_chain_behind_it() {
        let dir = test_dir("rename-chain");
        let img1 = touch(&dir, "img1.jpg");
        let img2 = touch(&dir, "img2.jpg");
        touch(&dir, "img3.jpg"); // not selected: blocks img2 -> img3, so img1 -> img2 too
        let s = rename(&[img1, img2], &Pattern::parse("img#", 2, 1));
        assert_eq!(
            (s.done, s.failed, s.skipped_blocked),
            (0, 0, 2),
            "{:?}",
            s.first_error
        );
        assert_eq!(names(&dir), vec!["img1.jpg", "img2.jpg", "img3.jpg"]);
    }

    #[test]
    fn a_blocked_file_does_not_stop_the_independent_ones() {
        let dir = test_dir("rename-independent");
        let a = touch(&dir, "a.jpg");
        let b = touch(&dir, "b.jpg");
        touch(&dir, "n2.jpg"); // blocks b -> n2 only
        let s = rename(&[a, b], &Pattern::parse("n#", 1, 1));
        assert_eq!((s.done, s.failed, s.skipped_blocked), (1, 0, 1));
        assert_eq!(names(&dir), vec!["b.jpg", "n1.jpg", "n2.jpg"]);
    }

    #[test]
    fn swapped_names_work_and_undo() {
        let dir = test_dir("rename-swap");
        let a = touch(&dir, "kep1.jpg");
        let b = touch(&dir, "kep2.jpg");
        // Reverse order with a counter: kep1 -> kep2 and kep2 -> kep1.
        let s = rename(&[b.clone(), a.clone()], &Pattern::parse("kep#", 1, 1));
        assert_eq!((s.done, s.failed), (2, 0), "{:?}", s.first_error);
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "kep2.jpg");
        assert_eq!(std::fs::read_to_string(&b).unwrap(), "kep1.jpg");
        assert_eq!(names(&dir), vec!["kep1.jpg", "kep2.jpg"]);
        s.undo().unwrap().undo().unwrap();
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "kep1.jpg");
        assert_eq!(std::fs::read_to_string(&b).unwrap(), "kep2.jpg");
        assert!(names(&dir).iter().all(|n| !n.starts_with('.')));
    }

    #[test]
    fn a_clash_in_the_batch_renames_nothing_of_it() {
        let dir = test_dir("rename-clash");
        let a = touch(&dir, "a.jpg");
        let b = touch(&dir, "b.jpg");
        let s = rename(&[a, b], &Pattern::parse("same", 1, 1));
        assert_eq!((s.done, s.failed), (0, 2));
        assert_eq!(names(&dir), vec!["a.jpg", "b.jpg"]);
    }

    #[test]
    fn phase_two_failure_rolls_back() {
        let dir = test_dir("rename-rollback");
        let paths: Vec<PathBuf> = ["a.jpg", "b.jpg", "c.jpg"]
            .iter()
            .map(|n| touch(&dir, n))
            .collect();
        let (done, cancel) = progress();
        let p = Progress {
            done: &done,
            cancel: &cancel,
        };
        // The third final name cannot be given.
        let fail_third = |from: &Path, to: &Path| {
            if to.file_name().is_some_and(|n| n == "n3.jpg") {
                Err(std::io::Error::other("disk says no"))
            } else {
                files::rename_no_replace(from, to)
            }
        };
        let s = rename_all_with(&paths, &Pattern::parse("n#", 1, 1), &p, &fail_third);
        assert_eq!((s.done, s.failed), (0, 3));
        assert!(s.first_error.unwrap().contains("disk says no"));
        assert!(s.renamed.is_empty());
        assert_eq!(names(&dir), vec!["a.jpg", "b.jpg", "c.jpg"]);
        assert_eq!(std::fs::read_to_string(&paths[2]).unwrap(), "c.jpg");
    }

    #[test]
    fn failed_rollback_is_reported_and_undoable() {
        let dir = test_dir("rename-stuck");
        let paths: Vec<PathBuf> = ["a.jpg", "b.jpg"].iter().map(|n| touch(&dir, n)).collect();
        let (done, cancel) = progress();
        let p = Progress {
            done: &done,
            cancel: &cancel,
        };
        // The second rename fails, and so does putting n1 back.
        let broken = |from: &Path, to: &Path| {
            let name = |p: &Path| p.file_name().unwrap().to_string_lossy().into_owned();
            if name(to) == "n2.jpg" || (name(from) == "n1.jpg" && name(to) == "a.jpg") {
                Err(std::io::Error::other("no"))
            } else {
                files::rename_no_replace(from, to)
            }
        };
        let s = rename_all_with(&paths, &Pattern::parse("n#", 1, 1), &p, &broken);
        assert_eq!((s.done, s.failed), (1, 1));
        assert_eq!(s.renamed, vec![(dir.join("a.jpg"), dir.join("n1.jpg"))]);
        s.undo().unwrap().undo().unwrap();
        assert_eq!(names(&dir), vec!["a.jpg", "b.jpg"]);
    }

    #[test]
    fn cancel_before_the_rename_changes_nothing() {
        let dir = test_dir("rename-cancel");
        let paths = vec![touch(&dir, "a.jpg"), touch(&dir, "b.jpg")];
        let (done, cancel) = progress();
        cancel.store(true, Ordering::Relaxed);
        let s = rename_all(
            &paths,
            &Pattern::parse("n#", 1, 1),
            &Progress {
                done: &done,
                cancel: &cancel,
            },
        );
        assert!(s.cancelled);
        assert_eq!(s.done, 0);
        assert_eq!(names(&dir), vec!["a.jpg", "b.jpg"]);
    }

    #[test]
    fn pattern_names_the_converted_files() {
        let dir = test_dir("pattern-convert");
        let a = dir.join("a.png");
        let b = dir.join("b.png");
        write_png(&a, 20, 10);
        write_png(&b, 20, 10);
        let pat = Pattern::parse("pic_{w}x{h}_##", 3, 1);
        let job = convert::ConvertJob {
            resize: convert::ResizeMode::LongSide(10),
            naming: pat.naming(),
            ..Default::default()
        };
        let (done, cancel) = progress();
        let s = convert::convert_all(
            &[a, b],
            &job,
            &Progress {
                done: &done,
                cancel: &cancel,
            },
        );
        assert_eq!(s.done, 2, "{:?}", s.first_error);
        assert_eq!(
            s.outputs,
            vec![
                dir.join("converted/pic_10x5_03.png"),
                dir.join("converted/pic_10x5_04.png")
            ]
        );
    }
}
