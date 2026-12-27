use std::cell::Cell;
use std::io::Cursor;
use std::sync::atomic::{AtomicBool, AtomicUsize};
use std::time::Duration;

use super::*;
use crate::batch::convert::{self, ConvertJob, OutDir, OutFormat};
use crate::batch::pattern::{self, Pattern};
use crate::editor::save::{Format, Lossless, Request, Source};
use crate::files::batch::Progress;
use crate::files::tests::test_dir;
use crate::files::{self, Undo};

const FAV: Option<Mark> = Some(Mark::Favourite);
const REJ: Option<Mark> = Some(Mark::Rejected);

fn jpeg_bytes() -> Vec<u8> {
    crate::files::lossless::tests::quadrants(16, 16, None)
}

fn segment(marker: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = vec![0xFF, marker];
    out.extend_from_slice(&((payload.len() + 2) as u16).to_be_bytes());
    out.extend_from_slice(payload);
    out
}

fn with_segments(segments: &[Vec<u8>]) -> Vec<u8> {
    let mut out = jpeg_bytes();
    out.splice(2..2, segments.concat());
    out
}

/// A JPEG whose XMP holds `rating`.
fn rated_jpeg(rating: &str) -> Vec<u8> {
    let marked = xmp::write_jpeg(&jpeg_bytes(), FAV).unwrap();
    let Written::Changed { bytes, .. } = marked else {
        panic!()
    };
    let at = bytes
        .windows(10)
        .position(|w| w == b"Rating=\"5\"")
        .unwrap();
    let mut out = bytes;
    out.splice(at + 8..at + 9, rating.bytes());
    // The segment length follows the change.
    let start = out.windows(4).position(|w| w == b"http").unwrap() - 4;
    let len = u16::from_be_bytes([out[start + 2], out[start + 3]]) + rating.len() as u16 - 1;
    out[start + 2..start + 4].copy_from_slice(&len.to_be_bytes());
    out
}

/// XMP we refuse to edit (UTF-16).
fn uneditable_jpeg() -> Vec<u8> {
    let mut payload = b"http://ns.adobe.com/xap/1.0/\0\xFF\xFE".to_vec();
    payload.extend_from_slice(b"<\0a\0/\0>\0");
    with_segments(&[segment(0xE1, &payload)])
}

fn put(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, bytes).unwrap();
    path
}

fn sidecar_with(picture: &Path, mark: Option<Mark>) -> Vec<u8> {
    let Ok(Sidecar::Write(bytes)) = (match mark {
        Some(mark) => xmp::write_sidecar(None, Some(mark)),
        None => xmp::write_sidecar_zero(None),
    }) else {
        panic!()
    };
    fs::write(sidecar_path(picture), &bytes).unwrap();
    bytes
}

fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

fn old_date(path: &Path) -> SystemTime {
    let time = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
    fs::OpenOptions::new()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(time)
        .unwrap();
    time
}

fn mtime(path: &Path) -> SystemTime {
    fs::metadata(path).unwrap().modified().unwrap()
}

fn changed(result: Result<MarkChange, String>) -> MarkRestore {
    match result.unwrap() {
        MarkChange::Changed(r) => r,
        MarkChange::Unchanged => panic!("expected a change"),
    }
}

/// The file without its XMP segment.
fn without_xmp(jpeg: &[u8]) -> Vec<u8> {
    let mut out = jpeg.to_vec();
    while let Some(at) = out
        .windows(28)
        .position(|w| w == b"http://ns.adobe.com/xap/1.0/")
    {
        let start = at - 4;
        let len = usize::from(u16::from_be_bytes([out[start + 2], out[start + 3]]));
        out.drain(start..start + 2 + len);
    }
    out
}

fn has_xmp(path: &Path) -> bool {
    without_xmp(&fs::read(path).unwrap()).len() != fs::read(path).unwrap().len()
}

fn zero(path: &Path) -> bool {
    xmp::read_sidecar(&fs::read(sidecar_path(path)).unwrap()) == Found::Rating(None)
}

#[test]
fn the_sidecar_name_is_the_full_name() {
    assert_eq!(
        sidecar_path(Path::new("/p/IMG_1.heic")),
        Path::new("/p/IMG_1.heic.xmp")
    );
    let dir = test_dir("marks-name");
    let picture = put(&dir, "IMG_1.png", b"png");
    let other = put(&dir, "IMG_1.xmp", b"raw converter's own");
    set_mark(&picture, FAV, true).unwrap();
    assert_eq!(fs::read(other).unwrap(), b"raw converter's own");
    assert_eq!(names(&dir), ["IMG_1.png", "IMG_1.png.xmp", "IMG_1.xmp"]);
}

#[test]
fn reading_lets_the_sidecar_win() {
    let dir = test_dir("marks-read");
    let jpeg = put(&dir, "a.jpg", &rated_jpeg("3"));
    assert_eq!(read_mark(&jpeg), FAV);
    for mark in [REJ, None] {
        sidecar_with(&jpeg, mark);
        assert_eq!(read_mark(&jpeg), mark);
        // A caller that saw no sidecar does not look for one.
        assert_eq!(read_mark_with(&jpeg, false), FAV);
    }
    // An unreadable sidecar, or one without a rating, counts as no rating.
    for text in [&b"<broken"[..], b"<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"/>"] {
        fs::write(sidecar_path(&jpeg), text).unwrap();
        assert_eq!(read_mark(&jpeg), FAV);
    }
    // JPEG by content, not by name.
    let named_png = put(&dir, "b.png", &rated_jpeg("-1"));
    assert_eq!(read_mark(&named_png), REJ);
    assert_eq!(read_mark(&put(&dir, "c.jpg", b"not a jpeg")), None);
    assert_eq!(read_mark(&dir.join("missing.jpg")), None);
}

#[test]
fn only_the_head_of_a_long_file_is_kept() {
    let mut segments = vec![segment(0xE2, &vec![7; 65_000]); 80];
    let marked = rated_jpeg("5");
    let at = marked.windows(4).position(|w| w == b"http").unwrap() - 4;
    let len = usize::from(u16::from_be_bytes([marked[at + 2], marked[at + 3]]));
    segments.push(marked[at..at + 2 + len].to_vec());
    let mut long = with_segments(&segments);
    long.extend(vec![0; 100_000]);
    let dir = test_dir("marks-long");
    let path = put(&dir, "long.jpg", &long);
    assert_eq!(read_mark(&path), FAV, "XMP after 5 MB of other segments");
    let head = jpeg_head(Cursor::new(&long)).unwrap();
    assert!(head.len() < len + 2_000, "{}", head.len());
    // Cut off anywhere: no panic.
    let short = rated_jpeg("5");
    for n in 0..short.len() {
        let head = jpeg_head(Cursor::new(&short[..n])).unwrap();
        xmp::read_jpeg(&head);
    }
}

#[test]
fn files_only_in_the_cloud_are_not_read() {
    let dir = test_dir("marks-cloud");
    let jpeg = put(&dir, "a.jpg", &rated_jpeg("5"));
    let all = |_: &Path| true;
    let picture = |p: &Path| p.extension().is_some_and(|e| e == "jpg");
    let sidecar = |p: &Path| p.extension().is_some_and(|e| e == "xmp");
    assert_eq!(read_mark_using(&jpeg, false, &all), None);
    sidecar_with(&jpeg, REJ);
    assert_eq!(read_mark_using(&jpeg, true, &all), None);
    assert_eq!(read_mark_using(&jpeg, true, &sidecar), None);
    // A local sidecar of a picture in the cloud is fine to read.
    assert_eq!(read_mark_using(&jpeg, true, &picture), REJ);
    assert!(!crate::platform::is_dataless(&jpeg));

    // Writing goes to the sidecar, and unmarking says so there.
    let before = fs::read(&jpeg).unwrap();
    changed(set_mark_using(&jpeg, None, true, &picture, &|_| {}));
    assert!(zero(&jpeg));
    fs::remove_file(sidecar_path(&jpeg)).unwrap();
    let unmarked = set_mark_using(&jpeg, None, true, &picture, &|_| {});
    assert_eq!(unmarked, Ok(MarkChange::Unchanged));
    changed(set_mark_using(&jpeg, REJ, true, &picture, &|_| {}));
    assert_eq!(fs::read(&jpeg).unwrap(), before);
    assert_eq!(read_mark(&jpeg), REJ);
}

#[test]
fn marks_go_into_a_jpeg_and_undo_restores_it() {
    let dir = test_dir("marks-jpeg");
    let original = with_segments(&[segment(0xFE, b"a comment")]);
    let path = put(&dir, "a.jpg", &original);
    let date = old_date(&path);
    for mark in [FAV, REJ] {
        let restore = changed(set_mark(&path, mark, true));
        assert_eq!(read_mark(&path), mark);
        assert_eq!(mtime(&path), date);
        assert_eq!(without_xmp(&fs::read(&path).unwrap()), original);
        assert_eq!(names(&dir), ["a.jpg"]);
        restore.undo().unwrap();
        assert_eq!(fs::read(&path).unwrap(), original);
        assert_eq!(mtime(&path), date);
    }
    assert_eq!(set_mark(&path, None, true), Ok(MarkChange::Unchanged));
    // Other software's stars are a favourite already.
    let stars = put(&dir, "s.jpg", &rated_jpeg("3"));
    for in_file in [true, false] {
        assert_eq!(set_mark(&stars, FAV, in_file), Ok(MarkChange::Unchanged));
    }
    assert_eq!(names(&dir), ["a.jpg", "s.jpg"]);
}

#[cfg(unix)]
#[test]
fn permissions_tags_and_symlinks_survive() {
    use std::os::unix::fs::PermissionsExt;
    let dir = test_dir("marks-link");
    let real = put(&dir, "real.jpg", &jpeg_bytes());
    fs::set_permissions(&real, fs::Permissions::from_mode(0o640)).unwrap();
    let link = dir.join("link.jpg");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    changed(set_mark(&link, FAV, true));
    assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
    assert!(has_xmp(&real));
    assert_eq!(
        fs::metadata(&real).unwrap().permissions().mode() & 0o777,
        0o640
    );
}

#[test]
fn the_sidecar_is_used_when_the_jpeg_cannot_or_should_not_take_the_mark() {
    let dir = test_dir("marks-sidecar");
    // Refused XMP.
    let odd = put(&dir, "odd.jpg", &uneditable_jpeg());
    let restore = changed(set_mark(&odd, REJ, true));
    assert_eq!(read_mark(&odd), REJ);
    assert_eq!(fs::read(&odd).unwrap(), uneditable_jpeg());
    restore.undo().unwrap();
    assert!(!sidecar_path(&odd).exists());

    // Setting off.
    let plain = put(&dir, "plain.jpg", &jpeg_bytes());
    changed(set_mark(&plain, FAV, false));
    assert_eq!(fs::read(&plain).unwrap(), jpeg_bytes());
    // A sidecar with a rating stays in charge, whatever the setting.
    changed(set_mark(&plain, REJ, true));
    assert_eq!(fs::read(&plain).unwrap(), jpeg_bytes());
    assert_eq!(read_mark(&plain), REJ);
    // Our own sidecar with nothing left goes.
    changed(set_mark(&plain, None, true));
    assert!(!sidecar_path(&plain).exists());

    // A sidecar without a rating does not keep the mark out of the JPEG.
    let body = b"<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\
                 <rdf:Description/></rdf:RDF>";
    fs::write(sidecar_path(&plain), body).unwrap();
    changed(set_mark(&plain, FAV, true));
    assert!(has_xmp(&plain));
    assert_eq!(fs::read(sidecar_path(&plain)).unwrap(), body);
}

#[test]
fn unmarking_hides_the_mark_inside_with_an_explicit_zero() {
    let dir = test_dir("marks-zero");
    let path = put(&dir, "a.jpg", &rated_jpeg("4"));
    // Setting off: the JPEG stays.
    let restore = changed(set_mark(&path, None, false));
    assert_eq!(read_mark(&path), None);
    assert!(zero(&path));
    assert_eq!(fs::read(&path).unwrap(), rated_jpeg("4"));
    assert_eq!(set_mark(&path, None, false), Ok(MarkChange::Unchanged));
    changed(set_mark(&path, REJ, false));
    changed(set_mark(&path, None, true));
    assert!(zero(&path));
    // The first undo no longer matches what is there; a later one does.
    fs::remove_file(sidecar_path(&path)).unwrap();
    assert!(restore.undo().is_err());
    sidecar_with(&path, None);
    restore.undo().unwrap();
    assert!(!sidecar_path(&path).exists());
    assert_eq!(read_mark(&path), FAV);
    // Own sidecar over a marked JPEG: removing it would show the mark, so 0 it is.
    sidecar_with(&path, REJ);
    changed(set_mark(&path, None, true));
    assert!(zero(&path));
    assert_eq!(read_mark(&path), None);
}

#[test]
fn sidecar_undo_restores_bytes_and_date() {
    let dir = test_dir("marks-sidecar-undo");
    let path = put(&dir, "a.png", b"png");
    let old = sidecar_with(&path, FAV);
    let date = old_date(&sidecar_path(&path));
    let restore = changed(set_mark(&path, REJ, true));
    restore.undo().unwrap();
    assert_eq!(fs::read(sidecar_path(&path)).unwrap(), old);
    assert_eq!(mtime(&sidecar_path(&path)), date);
    // Removed, then undone.
    let restore = changed(set_mark(&path, None, true));
    assert!(!sidecar_path(&path).exists());
    restore.undo().unwrap();
    assert_eq!(fs::read(sidecar_path(&path)).unwrap(), old);
}

#[test]
fn undo_leaves_foreign_changes_alone() {
    let dir = test_dir("marks-foreign");
    let jpeg = put(&dir, "a.jpg", &jpeg_bytes());
    let in_file = changed(set_mark(&jpeg, FAV, true));
    fs::write(&jpeg, rated_jpeg("2")).unwrap();
    assert!(in_file.undo().is_err());
    assert_eq!(fs::read(&jpeg).unwrap(), rated_jpeg("2"));

    let png = put(&dir, "b.png", b"png");
    let sidecar = changed(set_mark(&png, FAV, true));
    let other = sidecar_with(&png, REJ);
    assert!(sidecar.undo().is_err());
    assert_eq!(fs::read(sidecar_path(&png)).unwrap(), other);
}

#[test]
fn errors_never_create_or_change_anything() {
    let dir = test_dir("marks-errors");
    let missing = dir.join("no.jpg");
    for in_file in [true, false] {
        assert!(set_mark(&missing, FAV, in_file).is_err());
    }
    assert!(names(&dir).is_empty());

    let path = put(&dir, "a.jpg", &jpeg_bytes());
    let mut readonly = fs::metadata(&path).unwrap().permissions();
    readonly.set_readonly(true);
    fs::set_permissions(&path, readonly.clone()).unwrap();
    for in_file in [true, false] {
        assert!(set_mark(&path, FAV, in_file).is_err());
        // Nothing to write is not an error.
        assert_eq!(set_mark(&path, None, in_file), Ok(MarkChange::Unchanged));
    }
    assert_eq!(fs::read(&path).unwrap(), jpeg_bytes());
    assert_eq!(names(&dir), ["a.jpg"]);

    // A read-only sidecar is not replaced either.
    let png = put(&dir, "b.png", b"png");
    let old = sidecar_with(&png, FAV);
    fs::set_permissions(sidecar_path(&png), readonly).unwrap();
    for mark in [REJ, None] {
        assert!(set_mark(&png, mark, true).is_err());
    }
    assert_eq!(fs::read(sidecar_path(&png)).unwrap(), old);
}

#[cfg(unix)]
#[test]
fn a_read_only_folder_is_an_error_not_a_fallback() {
    use std::os::unix::fs::PermissionsExt;
    let dir = test_dir("marks-ro-folder");
    let path = put(&dir, "a.jpg", &jpeg_bytes());
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o555)).unwrap();
    let results = [set_mark(&path, FAV, true), set_mark(&path, FAV, false)];
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(results.iter().all(Result::is_err), "{results:?}");
    assert_eq!(fs::read(&path).unwrap(), jpeg_bytes());
    assert_eq!(names(&dir), ["a.jpg"]);
}

#[test]
fn a_file_changed_between_read_and_write_is_read_again() {
    let dir = test_dir("marks-race");
    let path = put(&dir, "a.jpg", &jpeg_bytes());
    let newer = with_segments(&[segment(0xFE, b"written by another program")]);
    let calls = Cell::new(0);
    let once = |p: &Path| {
        if calls.replace(calls.get() + 1) == 0 {
            fs::write(p, &newer).unwrap();
        }
    };
    let local = |_: &Path| false;
    changed(set_mark_using(&path, FAV, true, &local, &once));
    assert_eq!(calls.get(), 2);
    assert_eq!(without_xmp(&fs::read(&path).unwrap()), newer);
    assert_eq!(read_mark(&path), FAV);

    let always = |p: &Path| {
        let mut bytes = fs::read(p).unwrap();
        bytes.push(0);
        fs::write(p, bytes).unwrap();
    };
    let before = read_mark(&path);
    assert!(set_mark_using(&path, REJ, true, &local, &always).is_err());
    assert_eq!(read_mark(&path), before);
    assert_eq!(names(&dir), ["a.jpg"]);
}

fn progress() -> (AtomicUsize, AtomicBool) {
    (AtomicUsize::new(0), AtomicBool::new(false))
}

/// A fake Trash folder that gives files new names.
fn fake_trash(bin: PathBuf) -> impl Fn(&Path) -> io::Result<Option<PathBuf>> {
    fs::create_dir_all(&bin).unwrap();
    let n = Cell::new(0);
    move |p: &Path| {
        n.set(n.get() + 1);
        let to = bin.join(format!("trashed-{}", n.get()));
        fs::rename(p, &to)?;
        Ok(Some(to))
    }
}

/// A picture "a.png" with a sidecar, in its own folder.
fn pair(name: &str) -> (PathBuf, PathBuf, Vec<u8>) {
    let dir = test_dir(name);
    let path = put(&dir, "a.png", b"png");
    let sidecar = sidecar_with(&path, FAV);
    (dir, path, sidecar)
}

#[test]
fn rename_takes_the_sidecar_along() {
    let (dir, path, sidecar) = pair("pair-rename");
    let undo = files::rename(&path, "b.png").unwrap();
    assert_eq!(names(&dir), ["b.png", "b.png.xmp"]);
    assert_eq!(undo.undo().unwrap(), path);
    assert_eq!(names(&dir), ["a.png", "a.png.xmp"]);
    assert_eq!(fs::read(sidecar_path(&path)).unwrap(), sidecar);
    // Case only.
    let undo = files::rename(&path, "A.PNG").unwrap();
    assert_eq!(names(&dir), ["A.PNG", "A.PNG.xmp"]);
    undo.undo().unwrap();
    assert_eq!(names(&dir), ["a.png", "a.png.xmp"]);
    // Case only inside a set: the sidecar at the "new" name is its own.
    let pairs = [(path.clone(), dir.join("A.PNG"))];
    assert_eq!(files::with_sidecar_pairs(&pairs).unwrap().len(), 2);
    // A sidecar that appeared after the rename goes back too.
    fs::remove_file(sidecar_path(&path)).unwrap();
    let undo = files::rename(&path, "b.png").unwrap();
    sidecar_with(&dir.join("b.png"), REJ);
    undo.undo().unwrap();
    assert_eq!(names(&dir), ["a.png", "a.png.xmp"]);
}

#[test]
fn a_lone_sidecar_takes_the_name() {
    let dir = test_dir("pair-taken");
    let path = put(&dir, "a.png", b"png");
    put(&dir, "b.png.xmp", b"foreign");
    assert_eq!(
        files::check_new_name(&path, "b.png"),
        Err(files::NameError::Exists)
    );
    assert!(files::rename(&path, "b.png").is_err());
    assert_eq!(files::check_new_name(&path, "a.png"), Ok(path.clone()));

    let to = test_dir("pair-taken-to");
    put(&to, "a.png.xmp", b"foreign");
    put(&to, "a (2).png", b"other");
    let copy = files::copy_to(&path, &to).unwrap();
    assert_eq!(copy, to.join("a (3).png"));
    let undo = files::move_to(&path, &to).unwrap();
    assert!(to.join("a (4).png").exists());
    // Back: a sidecar now sits at the old name.
    put(&dir, "a.png.xmp", b"foreign");
    assert!(undo.undo().is_err());
    assert!(to.join("a (4).png").exists() && !path.exists());
    assert_eq!(fs::read(to.join("a.png.xmp")).unwrap(), b"foreign");
}

#[test]
fn copy_move_and_trash_take_the_sidecar_along() {
    let (dir, path, sidecar) = pair("pair-copy");
    let to = dir.join("to");
    fs::create_dir(&to).unwrap();
    let copy = files::copy_to(&path, &to).unwrap();
    assert_eq!(fs::read(sidecar_path(&copy)).unwrap(), sidecar);
    let undo = files::move_to(&path, &to).unwrap();
    assert_eq!(
        names(&to),
        ["a (2).png", "a (2).png.xmp", "a.png", "a.png.xmp"]
    );
    undo.undo().unwrap();
    assert_eq!(names(&dir), ["a.png", "a.png.xmp", "to"]);

    let bin = dir.join("bin");
    let undo = files::trash(&path, fake_trash(bin.clone()))
        .unwrap()
        .unwrap();
    assert_eq!(names(&dir), ["bin", "to"]);
    assert_eq!(names(&bin), ["trashed-1", "trashed-2"]);
    assert_eq!(undo.paths(), std::slice::from_ref(&path));
    undo.undo().unwrap();
    assert_eq!(names(&dir), ["a.png", "a.png.xmp", "bin", "to"]);
    assert_eq!(fs::read(&path).unwrap(), b"png");
    assert_eq!(fs::read(sidecar_path(&path)).unwrap(), sidecar);
}

/// Moves like a rename, but not the sidecar.
fn no_sidecars(from: &Path, to: &Path) -> io::Result<()> {
    if from.extension().is_some_and(|e| e == "xmp") {
        return Err(io::Error::other("injected"));
    }
    files::rename_no_replace(from, to)
}

#[test]
fn a_failing_second_step_rolls_the_first_back() {
    let (dir, path, _) = pair("pair-fail");
    let sidecar = sidecar_path(&path);
    let target = dir.join("b.png");
    assert!(files::move_pair(&path, &target, Some(&sidecar), &no_sidecars).is_err());
    assert_eq!(names(&dir), ["a.png", "a.png.xmp"]);

    let copier = |from: &Path, to: &Path| -> io::Result<()> {
        if from.extension().is_some_and(|e| e == "xmp") {
            return Err(io::Error::other("injected"));
        }
        fs::copy(from, to).map(drop)
    };
    assert!(files::copy_pair(&path, &target, Some(&sidecar), &copier).is_err());
    assert_eq!(names(&dir), ["a.png", "a.png.xmp"]);

    let bin = dir.join("bin");
    let trash = fake_trash(bin.clone());
    let failing = |p: &Path| {
        if p.extension().is_some_and(|e| e == "xmp") {
            return Err(io::Error::other("injected"));
        }
        trash(p)
    };
    assert!(files::trash(&path, failing).is_err());
    assert_eq!(names(&dir), ["a.png", "a.png.xmp", "bin"]);
    assert!(names(&bin).is_empty());
}

fn rename_pattern(
    paths: &[PathBuf],
    rename: &dyn Fn(&Path, &Path) -> io::Result<()>,
) -> pattern::RenameSummary {
    let (done, cancel) = progress();
    let p = Progress {
        done: &done,
        cancel: &cancel,
    };
    pattern::rename_all_with(paths, &Pattern::parse("#", 1, 1), &p, rename)
}

/// "1.png" (favourite), "2.png" (no sidecar), "3.png" (rejected).
fn numbered_pairs(name: &str) -> (PathBuf, Vec<PathBuf>) {
    let dir = test_dir(name);
    let paths: Vec<PathBuf> = ["1", "2", "3"]
        .iter()
        .map(|n| put(&dir, &format!("{n}.png"), n.as_bytes()))
        .collect();
    sidecar_with(&paths[0], FAV);
    sidecar_with(&paths[2], REJ);
    (dir, paths)
}

fn state(dir: &Path) -> Vec<(u8, Option<Mark>)> {
    (1..=3)
        .map(|n| {
            let path = dir.join(format!("{n}.png"));
            (fs::read(&path).unwrap()[0], read_mark(&path))
        })
        .collect()
}

#[test]
fn renaming_a_set_swaps_sidecars_too() {
    let (dir, paths) = numbered_pairs("pair-swap");
    let before = state(&dir);
    // 3 -> 1, 1 -> 2, 2 -> 3.
    let order = [paths[2].clone(), paths[0].clone(), paths[1].clone()];
    let s = rename_pattern(&order, &files::rename_no_replace);
    assert_eq!((s.done, s.failed), (3, 0), "{:?}", s.first_error);
    assert!(
        s.renamed
            .iter()
            .all(|(f, _)| f.extension().unwrap() == "png")
    );
    assert_eq!(state(&dir), [(b'3', REJ), (b'1', FAV), (b'2', None)]);
    assert_eq!(names(&dir).len(), 5);
    s.undo().unwrap().undo().unwrap();
    assert_eq!(state(&dir), before);
    assert_eq!(names(&dir).len(), 5);
}

#[test]
fn a_failing_sidecar_rolls_the_whole_set_back() {
    let (dir, paths) = numbered_pairs("pair-set-fail");
    let before = state(&dir);
    let order = [paths[2].clone(), paths[0].clone(), paths[1].clone()];
    // The very last step fails: the second sidecar getting its new name.
    let sidecars = Cell::new(0);
    let failing = |from: &Path, to: &Path| {
        if to.extension().is_some_and(|e| e == "xmp") && !to.to_string_lossy().contains("tmp") {
            sidecars.set(sidecars.get() + 1);
            if sidecars.get() == 2 {
                return Err(io::Error::other("injected"));
            }
        }
        files::rename_no_replace(from, to)
    };
    let s = rename_pattern(&order, &failing);
    assert_eq!((s.done, s.failed), (0, 3), "{:?}", s.first_error);
    assert!(s.renamed.is_empty());
    assert_eq!(state(&dir), before);
    assert_eq!(names(&dir).len(), 5);
}

#[test]
fn a_foreign_sidecar_blocks_the_set_rename() {
    let dir = test_dir("pair-blocked");
    let a = put(&dir, "a.png", b"a");
    put(&dir, "1.png.xmp", b"foreign");
    let s = rename_pattern(std::slice::from_ref(&a), &files::rename_no_replace);
    assert_eq!((s.done, s.skipped_blocked), (0, 1));
    assert!(a.exists());
    // The same for its undo.
    fs::remove_file(dir.join("1.png.xmp")).unwrap();
    let s = rename_pattern(std::slice::from_ref(&a), &files::rename_no_replace);
    put(&dir, "a.png.xmp", b"foreign");
    assert!(s.undo().unwrap().undo().is_err());
    assert_eq!(names(&dir), ["1.png", "a.png.xmp"]);
}

fn save_request(source: Option<&Path>, target: &Path, keep_exif: bool) -> Request {
    let original = source
        .map(|p| fs::read(p).unwrap())
        .filter(|b| b.starts_with(&[0xFF, 0xD8]));
    Request {
        target: target.to_path_buf(),
        source_path: source.map(Path::to_path_buf),
        new_file: !target.exists(),
        format: Format::from_path(target).unwrap(),
        quality: 90,
        keep_exif,
        backup: false,
        keep_date: false,
        lossless: Lossless::Off,
        source: Source::File {
            path: source.unwrap().to_path_buf(),
            turn: crate::decode::Orientation::Normal,
        },
        original: original.map(std::sync::Arc::new),
        plan: None,
    }
}

#[test]
fn saving_onto_the_same_file_keeps_its_mark() {
    let dir = test_dir("save-same");
    for keep_exif in [true, false] {
        for rating in ["3", "-1"] {
            let path = put(&dir, "a.jpg", &rated_jpeg(rating));
            let mark = read_mark(&path);
            save_request(Some(&path), &path, keep_exif).run().unwrap();
            assert_eq!(read_mark(&path), mark, "{keep_exif} {rating}");
            assert!(!sidecar_path(&path).exists());
            let kept_stars = fs::read(&path)
                .unwrap()
                .windows(10)
                .any(|w| w == b"Rating=\"3\"");
            assert_eq!(kept_stars, keep_exif && rating == "3");
        }
    }
    // Through a symlink, and with a rejected mark in a sidecar.
    let path = put(&dir, "b.jpg", &jpeg_bytes());
    let old = sidecar_with(&path, REJ);
    save_request(Some(&path), &path, false).run().unwrap();
    assert_eq!(fs::read(sidecar_path(&path)).unwrap(), old);
    assert!(!has_xmp(&path));
    #[cfg(unix)]
    {
        let real = put(&dir, "c.jpg", &rated_jpeg("-1"));
        let link = dir.join("d.jpg");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        save_request(Some(&real), &link, false).run().unwrap();
        assert_eq!(read_mark(&real), REJ);
    }
}

#[test]
fn another_file_takes_a_favourite_but_never_a_rejected_mark() {
    let dir = test_dir("save-as");
    for (rating, sidecar, keep_exif, expected) in [
        ("3", None, true, FAV),
        ("3", None, false, None),
        ("-1", None, true, None),
        ("-1", None, false, None),
        ("5", Some(REJ), true, None),
        ("5", Some(None), true, None),
        ("-1", Some(FAV), true, FAV),
        ("-1", Some(FAV), false, None),
    ] {
        let source = put(&dir, "source.jpg", &rated_jpeg(rating));
        let _ = fs::remove_file(sidecar_path(&source));
        if let Some(mark) = sidecar {
            sidecar_with(&source, mark);
        }
        let target = dir.join("target.jpg");
        let _ = fs::remove_file(&target);
        save_request(Some(&source), &target, keep_exif)
            .run()
            .unwrap();
        let case = format!("{rating} {sidecar:?} {keep_exif}");
        assert_eq!(read_mark(&target), expected, "{case}");
        assert!(!sidecar_path(&target).exists(), "{case}");
    }
}

#[test]
fn overwriting_a_rejected_picture_clears_the_mark() {
    let dir = test_dir("save-over");
    let source = put(&dir, "source.jpg", &rated_jpeg("5"));
    for name in ["target.jpg", "target.png"] {
        let target = put(&dir, name, b"old");
        sidecar_with(&target, REJ);
        save_request(Some(&source), &target, true).run().unwrap();
        let expected = if name.ends_with("jpg") { FAV } else { None };
        assert_eq!(read_mark(&target), expected, "{name}");
        assert!(!sidecar_path(&target).exists());
    }
    // A lone rejected sidecar at a new name goes too.
    let target = dir.join("new.png");
    sidecar_with(&target, REJ);
    save_request(Some(&source), &target, true).run().unwrap();
    assert_eq!(read_mark(&target), None);
    // If the sidecar cannot be removed, the save still succeeds.
    let target = dir.join("stuck.png");
    sidecar_with(&target, REJ);
    let mut readonly = fs::metadata(sidecar_path(&target)).unwrap().permissions();
    readonly.set_readonly(true);
    fs::set_permissions(sidecar_path(&target), readonly).unwrap();
    save_request(Some(&source), &target, true).run().unwrap();
    assert!(target.exists());
}

#[test]
fn converting_follows_the_same_rules() {
    let dir = test_dir("convert-marks");
    let fav = put(&dir, "fav.jpg", &jpeg_bytes());
    sidecar_with(&fav, FAV);
    let rej = put(&dir, "rej.jpg", &rated_jpeg("-1"));
    let out = dir.join("out");
    fs::create_dir(&out).unwrap();
    // A lone sidecar takes a name for the numbering.
    put(&out, "rej.jpg.xmp", b"foreign");
    let job = |format| ConvertJob {
        format,
        out_dir: OutDir::Folder(out.clone()),
        ..Default::default()
    };
    let run = |job: &ConvertJob| {
        let (done, cancel) = progress();
        let p = Progress {
            done: &done,
            cancel: &cancel,
        };
        let s = convert::convert_all(&[fav.clone(), rej.clone()], job, &p);
        assert_eq!(s.failed, 0, "{:?}", s.first_error);
        s.outputs
    };
    let written = run(&job(OutFormat::Keep));
    assert_eq!(written, [out.join("fav.jpg"), out.join("rej (2).jpg")]);
    assert_eq!(read_mark(&written[0]), FAV);
    assert!(has_xmp(&written[0]));
    assert_eq!(read_mark(&written[1]), None);
    assert_eq!(names(&out), ["fav.jpg", "rej (2).jpg", "rej.jpg.xmp"]);
    let png = run(&job(OutFormat::To(Format::Png)));
    assert!(png.iter().all(|p| !sidecar_path(p).exists()));
    let without = ConvertJob {
        keep_exif: false,
        ..job(OutFormat::Keep)
    };
    let written = run(&without);
    assert!(written.iter().all(|p| read_mark(p).is_none()));
}

#[test]
fn undo_of_marks_reports_partial_failure() {
    let dir = test_dir("marks-partial");
    let a = put(&dir, "a.png", b"a");
    let b = put(&dir, "b.png", b"b");
    let restores = vec![
        changed(set_mark(&a, FAV, true)),
        changed(set_mark(&b, FAV, true)),
    ];
    fs::remove_file(&a).unwrap();
    assert_eq!(Undo::Marks(restores).undo_counted().unwrap().failed, 1);
}
