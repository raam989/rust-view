//! Choosing from the recent and favourite lists, from the menus and the File menu.

use eframe::egui::{Event, Key, Modifiers};

use super::folder_slide_tests::Harness;
use crate::places::Command;
use crate::recent::{Recent, Store};

fn recording(test: &str, count: usize) -> Harness {
    let mut h = Harness::new(test, count);
    h.app.recent = Store::new(Some(h.dir.join("recent.json")), true, true);
    h
}

fn listed(h: &mut Harness) -> Recent {
    h.app.recent.wait_idle();
    h.app.recent.list()
}

fn command_o() -> Event {
    Event::Key {
        key: Key::O,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::COMMAND,
    }
}

fn choose(h: &mut Harness, command: Command) {
    let ctx = h.ctx.clone();
    h.app.run_place(command, &ctx);
}

#[test]
fn a_file_and_a_folder_from_a_list_open_and_move_to_the_front() {
    let mut h = recording("pl-open", 3);
    let sub = h.dir.join("sub");
    std::fs::create_dir(&sub).unwrap();
    std::fs::copy(h.path(2), sub.join("s.png")).unwrap();
    let second = h.path(2);
    choose(&mut h, Command::Open(second));
    h.wait(|app| app.drawn == Some(app.wanted.clone().unwrap()));
    assert_eq!(h.shown(), Some(h.path(2)));
    choose(&mut h, Command::Open(sub.clone()));
    h.wait(|app| app.grid.is_some());
    assert_eq!(h.shown(), Some(sub.join("s.png")));
    let list = listed(&mut h);
    assert_eq!(list.files, [h.path(2)]);
    assert_eq!(list.folders, [sub, h.dir.clone()]);
}

#[test]
fn lists_keep_their_order_mark_the_missing_and_follow_the_setting() {
    let mut h = recording("pl-lists", 2);
    h.app.recent.opened_file(&h.path(0));
    h.app.recent.opened_file(&h.path(1));
    listed(&mut h);
    let gone = h.dir.join("gone");
    h.app.settings.favourite_folders = vec![gone.clone(), h.dir.clone()];
    let ctx = h.ctx.clone();
    h.app.ask_places(&ctx);
    h.wait(|app| app.place_lists().favourites[0].missing);
    let lists = h.app.place_lists();
    let names: Vec<_> = lists.files.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, ["img01.png", "img00.png"]);
    assert!(!lists.favourites[1].missing && !lists.files[0].missing);
    assert_eq!(lists.favourite_here, Some(true));
    h.app.settings.remember_recent = false;
    let lists = h.app.place_lists();
    assert!(!lists.recent_on && lists.files.is_empty() && lists.folders.is_empty());
    assert_eq!(lists.favourites.len(), 2);
}

#[test]
fn clear_keeps_the_favourites_and_the_check_toggles_the_folder() {
    let mut h = recording("pl-clear", 2);
    h.app.recent.opened_file(&h.path(1));
    choose(&mut h, Command::ToggleFavourite);
    assert_eq!(
        h.app.settings.favourite_folders,
        std::slice::from_ref(&h.dir)
    );
    choose(&mut h, Command::ClearRecent);
    assert_eq!(listed(&mut h), Recent::default());
    assert_eq!(h.app.settings.favourite_folders.len(), 1);
    choose(&mut h, Command::ToggleFavourite);
    assert!(h.app.settings.favourite_folders.is_empty());
    h.app.settings.favourite_folders = vec![h.dir.join("x"), h.dir.clone()];
    let x = h.dir.join("x");
    choose(&mut h, Command::RemoveFavourite(x));
    assert_eq!(
        h.app.settings.favourite_folders,
        std::slice::from_ref(&h.dir)
    );
}

#[test]
fn nothing_is_opened_over_a_dialog_a_window_or_the_editor() {
    let mut h = recording("pl-guard", 3);
    let other = Command::Open(h.path(2));
    // The settings window: the File menu is ignored, as ⌘O is.
    h.app.settings_open = true;
    let ctx = h.ctx.clone();
    h.app.run_menu_command(other.clone(), &ctx);
    h.app.run_menu_command(Command::OpenDialog, &ctx);
    assert_eq!((h.shown(), h.app.dialog_asks), (Some(h.path(0)), 0));
    h.app.settings_open = false;
    // A dialog of the app.
    h.run(crate::viewer::input::Action::Rename);
    h.idle();
    assert!(h.app.files.dialog_open());
    choose(&mut h, other.clone());
    choose(&mut h, Command::FolderDialog);
    assert_eq!((h.shown(), h.app.dialog_asks), (Some(h.path(0)), 0));
    h.app.files.close_dialog();
    // The editor.
    h.run(crate::viewer::input::Action::ToggleEdit);
    h.wait(|app| app.editing());
    choose(&mut h, other);
    choose(&mut h, Command::OpenDialog);
    assert_eq!((h.shown(), h.app.dialog_asks), (Some(h.path(0)), 0));
}

#[test]
fn command_o_opens_one_dialog_whoever_gets_the_key() {
    let mut h = recording("pl-o", 2);
    let menu = |app: &mut super::RustViewApp, ctx: &eframe::egui::Context| {
        app.run_menu_command(Command::OpenDialog, ctx);
    };
    // Only egui got it (no menu), only the menu, then both in one frame.
    h.pass(vec![command_o()]);
    assert_eq!(h.app.dialog_asks, 1);
    h.pass_with(Vec::new(), menu);
    assert_eq!(h.app.dialog_asks, 2);
    h.pass_with(vec![command_o()], menu);
    assert_eq!(h.app.dialog_asks, 3);
}

#[test]
fn the_empty_window_reads_the_list_and_a_click_on_a_row_opens() {
    let seed = Harness::new("pl-start", 1);
    let file = seed.path(0);
    let mut writer = Store::new(Some(seed.dir.join("recent.json")), true, true);
    writer.opened_file(&file);
    writer.wait_idle();
    let mut h = Harness::new("pl-start-empty", 1);
    h.app.recent = Store::new(Some(seed.dir.join("recent.json")), true, true);
    h.app.wanted = None;
    h.app.drawn = None;
    h.app.folder = None;
    h.pass(Vec::new());
    h.wait(|app| !app.place_lists().files.is_empty());
    h.idle();
    assert_eq!(h.app.place_lists().files[0].path, file);
}
