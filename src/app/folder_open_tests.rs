//! Opening folders and the recent list in the running app.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use eframe::egui::{Event, Key, Modifiers};

use super::folder_slide_tests::Harness;
use crate::files::purge::Bin;
use crate::folder::Filter;
use crate::recent::{Recent, Store};
use crate::viewer::input::Action;

/// A folder of small pictures beside the harness's own.
fn pictures(h: &Harness, folder: &str, names: &[&str]) -> PathBuf {
    let dir = h.dir.join(folder);
    std::fs::create_dir_all(&dir).unwrap();
    for n in names {
        image::RgbaImage::new(32, 24).save(dir.join(n)).unwrap();
    }
    dir
}

/// The harness with a list of its own, written beside the pictures.
fn recording(test: &str, count: usize) -> Harness {
    let mut h = Harness::new(test, count);
    h.app.recent = Store::new(Some(h.dir.join("recent.json")), true, true);
    h
}

fn listed(h: &mut Harness) -> Recent {
    h.app.recent.wait_idle();
    h.app.recent.list()
}

fn open_folder(h: &mut Harness, dir: &Path) {
    h.app.open_new(dir.to_path_buf());
    h.wait(|app| app.opening.is_none());
}

fn escape(pressed: bool) -> Event {
    Event::Key {
        key: Key::Escape,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers: Modifiers::NONE,
    }
}

#[test]
fn a_folder_opens_in_the_grid_with_its_first_file() {
    let mut h = recording("fo-open", 3);
    let dir = pictures(&h, "more", &["b.png", "a.png"]);
    open_folder(&mut h, &dir);
    assert_eq!(h.shown(), Some(dir.join("a.png")));
    assert_eq!(h.app.index, Some(0));
    let grid = h.app.grid.as_ref().expect("the grid");
    assert_eq!(
        grid.focused_path(h.app.folder.as_ref()),
        Some(dir.join("a.png"))
    );
    let list = listed(&mut h);
    assert_eq!(list.folders, std::slice::from_ref(&dir));
    assert!(list.files.is_empty());
    // Leaving the grid works as usual.
    h.run(Action::ToggleGrid);
    assert!(h.app.grid.is_none());
    h.wait(|app| app.drawn == Some(dir.join("a.png")));
    h.run(Action::Next);
    assert_eq!(h.shown(), Some(dir.join("b.png")));
}

#[test]
fn a_folder_as_the_start_argument_opens_from_an_empty_window() {
    let h = Harness::new("fo-start", 1);
    let dir = pictures(&h, "album", &["x.png", "y.png"]);
    let mut start = Harness::starting_with("fo-start-app", dir.clone());
    start.wait(|app| app.grid.is_some());
    assert_eq!(start.shown(), Some(dir.join("x.png")));
    start.pass(vec![escape(true)]);
    start.pass(vec![escape(false)]);
    assert!(start.app.grid.is_none());
    start.wait(|app| app.drawn == Some(dir.join("x.png")));
}

#[test]
fn an_empty_or_missing_folder_leaves_everything_as_it_was() {
    let mut h = recording("fo-empty", 3);
    h.run(Action::Next);
    h.app.set_filter(Filter::Unmarked);
    h.idle();
    let before = (h.shown(), h.app.index, h.app.filter());
    let empty = h.dir.join("empty");
    std::fs::create_dir(&empty).unwrap();
    std::fs::write(empty.join("notes.txt"), b"x").unwrap();
    for dir in [empty, h.dir.join("not-there")] {
        open_folder(&mut h, &dir);
        h.idle();
        assert_eq!((h.shown(), h.app.index, h.app.filter()), before);
        assert!(h.app.grid.is_none());
    }
    assert_eq!(listed(&mut h), Recent::default());
}

#[test]
fn a_package_is_not_opened_as_a_folder() {
    if !cfg!(target_os = "macos") {
        return;
    }
    let mut h = recording("fo-package", 2);
    let app = pictures(&h, "Thing.app", &["a.png"]);
    open_folder(&mut h, &app);
    assert_eq!(h.shown(), Some(h.path(0)));
    assert!(h.app.grid.is_none());
}

#[test]
fn a_listing_given_up_is_ignored() {
    let mut h = recording("fo-abandon", 3);
    let dir = pictures(&h, "other", &["o.png"]);
    // Something else is opened before the answer is taken.
    h.app.open_new(dir.clone());
    h.app.open_new(h.path(2));
    assert!(h.app.opening.is_none());
    h.idle();
    assert_eq!(h.shown(), Some(h.path(2)));
    assert!(h.app.grid.is_none());
    // Esc gives it up too, and does nothing else.
    h.app.open_new(dir);
    h.run(Action::Escape);
    assert!(h.app.opening.is_none());
    h.idle();
    assert_eq!(h.shown(), Some(h.path(2)));
}

#[test]
fn a_file_without_a_known_name_is_still_opened_as_a_file() {
    let mut h = recording("fo-noext", 2);
    let odd = h.dir.join("picture");
    std::fs::copy(h.path(1), &odd).unwrap();
    h.app.open_new(odd.clone());
    h.wait(|app| app.opening.is_none());
    assert_eq!(h.shown(), Some(odd.clone()));
    assert_eq!(listed(&mut h).files, [odd]);
}

#[test]
fn opened_files_are_remembered_paging_is_not_and_rename_and_trash_follow() {
    let mut h = recording("fo-follow", 4);
    h.app.open_new(h.path(1));
    h.wait(|app| app.drawn == app.wanted && app.folder.is_some());
    h.run(Action::Next);
    h.run(Action::Next);
    assert_eq!(listed(&mut h).files, [h.path(1)]);
    assert_eq!(listed(&mut h).folders, std::slice::from_ref(&h.dir));

    let new = h.dir.join("renamed.png");
    std::fs::rename(h.path(1), &new).unwrap();
    h.app.renamed_many(&[(h.path(1), new.clone())]);
    assert_eq!(listed(&mut h).files, std::slice::from_ref(&new));

    // A batch of the grid moves it, and undo brings the entry back.
    let target = h.dir.join("target");
    std::fs::create_dir(&target).unwrap();
    h.app.open_new(new.clone());
    h.wait(|app| app.folder.is_some() && app.drawn == app.wanted);
    h.app.copy_or_move_now(new.clone(), target.clone(), true);
    assert_eq!(listed(&mut h).files, [target.join("renamed.png")]);
    h.run(Action::Undo);
    h.idle();
    assert_eq!(listed(&mut h).files, std::slice::from_ref(&new));

    h.app.open_new(new.clone());
    h.wait(|app| app.folder.is_some() && app.drawn == app.wanted);
    h.app.files.bin = Bin::Folder(h.dir.join("bin"));
    h.run(Action::Trash);
    h.wait(|_| !new.exists());
    assert!(listed(&mut h).files.is_empty());
}

#[test]
fn switching_the_list_off_in_the_settings_empties_it() {
    let mut h = recording("fo-setting", 2);
    h.app.open_new(h.path(1));
    assert_eq!(listed(&mut h).files, [h.path(1)]);
    h.app.settings.remember_recent = false;
    let ctx = h.ctx.clone();
    h.app.settings_changed(&ctx);
    h.app.open_new(h.path(0));
    assert_eq!(listed(&mut h), Recent::default());
    assert!(!h.dir.join("recent.json").exists());
}

#[test]
fn the_list_waits_for_the_first_picture() {
    let mut h = Harness::new("fo-wait", 1);
    h.app.recent = Store::new(Some(h.dir.join("recent.json")), true, true);
    h.app.recent.opened_file(&h.path(0));
    std::thread::sleep(Duration::from_millis(30));
    assert!(!h.dir.join("recent.json").exists());
    h.pass(Vec::new());
    h.wait(|app| !app.recent.list().files.is_empty());
}

#[test]
fn favourites_keep_their_order_and_survive_a_clear() {
    let mut h = recording("fo-fav", 2);
    let dir = pictures(&h, "b", &["b.png"]);
    assert!(!h.app.is_favourite());
    h.app.add_favourite();
    h.app.add_favourite();
    open_folder(&mut h, &dir);
    h.app.add_favourite();
    assert_eq!(
        h.app.settings.favourite_folders,
        [h.dir.clone(), dir.clone()]
    );
    assert!(h.app.is_favourite());
    h.app.recent.clear();
    assert_eq!(listed(&mut h), Recent::default());
    assert_eq!(h.app.settings.favourite_folders.len(), 2);
    h.app.remove_favourite(&h.dir.clone());
    assert_eq!(h.app.settings.favourite_folders, [dir]);
}

#[test]
fn a_place_that_does_not_answer_holds_up_no_frame() {
    let mut h = Harness::new("fo-reach", 2);
    let release = Arc::new(Mutex::new(()));
    let held = release.lock().unwrap();
    let gate = Arc::clone(&release);
    h.app.reach = crate::reach::Reach::with_probe(Arc::new(move |_| {
        drop(gate.lock());
        crate::reach::State::There
    }));
    let places = [h.dir.clone()];
    let start = Instant::now();
    assert_eq!(h.app.reach.states(&places), [crate::reach::State::Unknown]);
    h.pass(Vec::new());
    h.wake_bar();
    assert!(start.elapsed() < Duration::from_secs(5));
    drop(held);
}

#[test]
fn editing_or_a_slideshow_started_meanwhile_gives_the_listing_up() {
    let mut h = recording("fo-moved-on", 3);
    let dir = pictures(&h, "other", &["o.png"]);
    h.app.open_new(dir.clone());
    h.app.enter_editor();
    assert!(h.app.editing());
    h.idle();
    assert!(h.app.editing() && h.app.grid.is_none());
    assert_eq!(h.shown(), Some(h.path(0)));
    h.app.edit.editor = None;
    h.app.edit.sticky = false;

    h.app.open_new(dir);
    h.run(Action::SlideshowNow);
    assert!(h.app.slideshow.is_some());
    h.idle();
    assert!(h.app.grid.is_none(), "the grid under a running slideshow");
    assert!(h.app.slideshow.is_some());
}

#[test]
fn a_folder_named_like_a_picture_opens_from_the_lists() {
    let mut h = recording("fo-named", 2);
    let dir = pictures(&h, "trip.jpg", &["a.png"]);
    h.app.recent.opened_folder(&dir);
    assert_eq!(listed(&mut h).folders, std::slice::from_ref(&dir));
    let ctx = h.ctx.clone();
    h.app
        .run_place(crate::places::Command::Open(dir.clone()), &ctx);
    h.idle();
    assert_eq!(h.shown(), Some(dir.join("a.png")));
    assert!(h.app.grid.is_some());
}

#[test]
fn an_order_changed_during_the_listing_is_used() {
    let mut h = recording("fo-order", 2);
    let dir = pictures(&h, "sorted", &["a.png", "b.png"]);
    h.app.open_new(dir.clone());
    h.app.settings.sort_descending = !h.app.settings.sort_descending;
    h.wait(|app| app.opening.is_none());
    h.idle();
    let first = h.app.folder.as_ref().and_then(|f| f.get(0)).cloned();
    assert_eq!(first, Some(dir.join("b.png")));
}

#[test]
fn a_file_gone_before_its_mark_was_read_does_not_hold_up_the_rest() {
    let mut h = recording("marks-gone", 3);
    h.wait(|app| app.folder.as_ref().is_some_and(|f| app.marks.all_known(f)));
    // Asked for, never answered, and no longer in the next listing.
    h.app.marks.ask_for_test(&h.dir.join("gone.png"));
    h.app.rescan();
    h.idle();
    let folder = h.app.folder.as_ref().unwrap();
    assert!(h.app.marks.all_known(folder));
}

#[test]
fn back_from_a_search_started_on_an_empty_filter() {
    let mut h = recording("search-back", 2);
    let other = pictures(&h, "sub", &["s1.png", "s2.png"]);
    h.app.set_filter(Filter::Favourites);
    h.wait(|app| app.wanted.is_none());
    let found = vec![other.join("s1.png"), other.join("s2.png")];
    h.app.show_results(found, false, h.dir.clone());
    h.idle();
    h.app.close_grid(Some(other.join("s2.png")));
    h.idle();
    h.app.toggle_grid();
    h.app.leave_search();
    h.app.rescan();
    h.idle();
    assert_eq!(h.shown(), Some(h.path(0)));
    let first = h.app.folder.as_ref().and_then(|f| f.get(0)).cloned();
    assert_eq!(first, Some(h.path(0)));
}
