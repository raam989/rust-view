use std::cell::Cell;
use std::fs;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use super::*;
use crate::files::marks::{read_mark, set_mark, sidecar_path};
use crate::files::tests::test_dir;
use crate::folder::{Filter, Folder, Order};

const FAV: Option<Mark> = Some(Mark::Favourite);
const REJ: Option<Mark> = Some(Mark::Rejected);

/// A file of its own content with a rejected mark in a sidecar.
fn put(dir: &Path, name: &str, mark: Option<Mark>) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, format!("content of {name}")).unwrap();
    set_mark(&path, mark, false).unwrap();
    path
}

fn count(paths: &[PathBuf]) -> Vec<Counted> {
    rejected(paths, |p| Some(read_mark(p)))
}

fn run_with(files: &[Counted], trash_fn: impl Fn(&Path) -> io::Result<Option<PathBuf>>) -> Summary {
    let (done, cancel) = (AtomicUsize::new(0), AtomicBool::new(false));
    run(
        files,
        trash_fn,
        &Progress {
            done: &done,
            cancel: &cancel,
        },
    )
}

fn fake(dir: &Path) -> TrashFn {
    let bin = dir.join("bin");
    fs::create_dir_all(&bin).unwrap();
    Bin::Folder(bin).trash_fn()
}

#[test]
fn only_rejected_files_of_the_whole_list_are_counted() {
    let dir = test_dir("purge-count");
    let all = vec![
        put(&dir, "a.png", REJ),
        put(&dir, "b.png", FAV),
        put(&dir, "c.png", None),
        put(&dir, "clip.mp4", REJ),
    ];
    let counted: Vec<_> = count(&all).into_iter().map(|c| c.path).collect();
    assert_eq!(counted, [all[0].clone(), all[3].clone()]);
    // An unread mark does not count.
    assert!(rejected(&all, |_| None).is_empty());
}

#[test]
fn picture_and_sidecar_go_together_and_undo_brings_them_back_marked() {
    let dir = test_dir("purge-undo");
    let all = vec![
        put(&dir, "a.png", REJ),
        put(&dir, "b.png", FAV),
        put(&dir, "clip.mp4", REJ),
    ];
    // Marked inside the JPEG, without a sidecar.
    let jpeg = dir.join("in.jpg");
    fs::write(
        &jpeg,
        crate::files::lossless::tests::quadrants(16, 16, None),
    )
    .unwrap();
    set_mark(&jpeg, REJ, true).unwrap();
    assert!(!sidecar_path(&jpeg).exists());
    let all = [all, vec![jpeg.clone()]].concat();

    let mut s = run_with(&count(&all), fake(&dir));
    assert_eq!((s.done, s.skipped, s.failed), (3, 0, 0));
    for p in [&all[0], &all[2], &jpeg] {
        assert!(!p.exists() && !sidecar_path(p).exists());
    }
    assert!(all[1].exists() && sidecar_path(&all[1]).exists());

    s.undo().unwrap().undo_counted().unwrap();
    for p in [&all[0], &all[2], &jpeg] {
        assert_eq!(read_mark(p), REJ, "{}", p.display());
    }
    assert!(sidecar_path(&all[0]).exists());
}

#[test]
fn a_file_that_changed_since_the_count_is_left_alone() {
    let dir = test_dir("purge-recheck");
    let all: Vec<_> = ["unmarked", "favourite", "gone", "replaced", "stays"]
        .iter()
        .map(|n| put(&dir, &format!("{n}.png"), REJ))
        .collect();
    let counted = count(&all);
    set_mark(&all[0], None, false).unwrap();
    set_mark(&all[1], FAV, false).unwrap();
    fs::remove_file(&all[2]).unwrap();
    // Another picture under the same name: the old sidecar still says rejected.
    fs::write(&all[3], "a different and longer picture").unwrap();
    assert_eq!(read_mark(&all[3]), REJ);

    let s = run_with(&counted, fake(&dir));
    assert_eq!((s.done, s.skipped, s.failed), (1, 4, 0));
    assert_eq!(s.removed, [all[4].clone()]);
    assert!(all[0].exists() && all[1].exists() && all[3].exists());
}

#[test]
fn marks_set_after_the_count_are_not_included() {
    let dir = test_dir("purge-later");
    let all = vec![put(&dir, "a.png", REJ), put(&dir, "b.png", None)];
    let counted = count(&all);
    set_mark(&all[1], REJ, false).unwrap();
    assert_eq!(run_with(&counted, fake(&dir)).done, 1);
    assert!(all[1].exists());
}

#[test]
fn a_failure_does_not_stop_the_others() {
    let dir = test_dir("purge-fail");
    let all: Vec<_> = ["a", "b", "c"]
        .iter()
        .map(|n| put(&dir, &format!("{n}.png"), REJ))
        .collect();
    let trash = fake(&dir);
    let s = run_with(&count(&all), |p| {
        if p.ends_with("b.png") {
            return Err(io::Error::other("no Trash on this disk"));
        }
        trash(p)
    });
    assert_eq!((s.done, s.failed), (2, 1));
    assert_eq!(s.first_error.as_deref(), Some("no Trash on this disk"));
    assert!(all[1].exists() && sidecar_path(&all[1]).exists());
}

#[test]
fn cancel_stops_after_the_current_file() {
    let dir = test_dir("purge-cancel");
    let all: Vec<_> = ["a", "b", "c"]
        .iter()
        .map(|n| put(&dir, &format!("{n}.png"), REJ))
        .collect();
    let (done, cancel) = (AtomicUsize::new(0), AtomicBool::new(false));
    let trash = fake(&dir);
    let pictures = Cell::new(0);
    let s = run(
        &count(&all),
        |p| {
            if p.extension().is_some_and(|e| e == "png") {
                pictures.set(pictures.get() + 1);
                cancel.store(true, Ordering::Relaxed);
            }
            trash(p)
        },
        &Progress {
            done: &done,
            cancel: &cancel,
        },
    );
    assert!(s.cancelled);
    assert_eq!((s.done, pictures.get()), (1, 1));
    assert!(!sidecar_path(&all[0]).exists());
    assert!(all[1].exists() && all[2].exists());
}

#[test]
fn filter_and_selection_do_not_narrow_the_count() {
    let dir = test_dir("purge-filter");
    let all = vec![
        put(&dir, "a.png", REJ),
        put(&dir, "b.png", FAV),
        put(&dir, "c.png", REJ),
    ];
    let mut folder = Folder::from_list(all.clone(), Order::default());
    folder.set_filter(Filter::Favourites, &|p| Some(read_mark(p)));
    assert_eq!(folder.paths(), [all[1].clone()]);
    assert_eq!(count(folder.all()).len(), 2);
}

#[test]
fn waits_for_the_marks_and_gives_up_on_another_list() {
    let dir = test_dir("purge-step");
    let list = |name: &str| Folder::from_list(vec![put(&dir, name, None)], Order::default());
    let (one, two) = (list("a.png"), list("b.png"));
    let asked = ListId::of(&one);
    assert_eq!(step(&asked, Some(&one), false), Step::Wait);
    assert_eq!(step(&asked, Some(&one), true), Step::Count);
    assert_eq!(step(&asked, Some(&two), false), Step::GiveUp);
    assert_eq!(step(&asked, Some(&two), true), Step::GiveUp);
    assert_eq!(step(&asked, None, true), Step::GiveUp);
}
