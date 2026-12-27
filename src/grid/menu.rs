//! The right-click menu of the grid: acts on the selected files.

use std::path::PathBuf;

use eframe::egui::{self, Button};

use super::MarkOf;
use super::input::GridAction;
use crate::decode::Orientation;
use crate::folder::Filter;
use crate::i18n::t;
use crate::marks::{Mark, markable};
use crate::places::Command;
use crate::ui::context_menu::{check_item, filter_items, scrolling};
use crate::ui::places_menu::PlacesSource;

/// What the user picked.
#[derive(Debug, Clone, PartialEq)]
pub enum Choice {
    /// Show the (single) selected file in the viewer.
    Open,
    Do(GridAction),
    /// Something from the recent or favourite lists.
    Place(Command),
}

fn item(ui: &mut egui::Ui, enabled: bool, text: String, keys: &str) -> bool {
    let clicked = ui
        .add_enabled(enabled, Button::new(text).shortcut_text(keys))
        .clicked();
    if clicked {
        ui.close();
    }
    clicked
}

/// Menu state that does not come from the selection.
#[derive(Debug, Clone, Copy)]
pub struct Flags {
    /// "Always on top" is checked.
    pub always_on_top: bool,
    /// "Move pictures marked for the Trash" is possible.
    pub can_trash_rejected: bool,
}

/// The menu items. `targets`: the selected files (the file operations are disabled without
/// any). `mark_of`: for the check marks.
pub fn show(
    ui: &mut egui::Ui,
    targets: &[PathBuf],
    flags: Flags,
    mark_of: &MarkOf,
    filter: Filter,
    places: &PlacesSource<'_>,
) -> Option<Choice> {
    scrolling(ui, |ui| items(ui, targets, flags, mark_of, filter, places))
}

fn items(
    ui: &mut egui::Ui,
    targets: &[PathBuf],
    flags: Flags,
    mark_of: &MarkOf,
    filter: Filter,
    places: &PlacesSource<'_>,
) -> Option<Choice> {
    let always_on_top = flags.always_on_top;
    let ctx = ui.ctx().clone();
    let cmd =
        |key| ctx.format_shortcut(&egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, key));
    ui.set_min_width(230.0);
    let any = !targets.is_empty();
    let one = targets.len() == 1;
    let mut chosen = None;
    if item(ui, one, t("grid.menu_open"), "Enter") {
        chosen = Some(Choice::Open);
    }
    if item(ui, true, t("open_file.menu"), &cmd(egui::Key::O)) {
        chosen = Some(Choice::Do(GridAction::OpenFile));
    }
    if item(ui, true, t("open_folder.menu"), "") {
        chosen = Some(Choice::Do(GridAction::OpenFolder));
    }
    let place = crate::ui::places_menu::show(ui, places);
    if crate::platform::clipboard_available()
        && item(ui, true, t("clipboard.menu"), &cmd(egui::Key::V))
    {
        chosen = Some(Choice::Do(GridAction::PasteClipboard));
    }
    if item(ui, true, t("compare.menu_grid"), "D") {
        chosen = Some(Choice::Do(GridAction::Compare));
    }
    ui.separator();
    // The check is on when all of them have the mark: then choosing it takes it off.
    let marked: Vec<_> = targets.iter().filter(|p| markable(p)).collect();
    for (mark, key, keys) in [
        (Mark::Favourite, "marks.menu_favourite", "K"),
        (Mark::Rejected, "marks.menu_rejected", "X"),
    ] {
        let all = !marked.is_empty() && marked.iter().all(|p| mark_of(p) == Some(mark));
        if check_item(ui, !marked.is_empty(), all, key, keys) {
            chosen = Some(Choice::Do(GridAction::Mark(mark)));
        }
    }
    ui.separator();
    let mut act = |ui: &mut egui::Ui, on: bool, key: &str, keys: &str, action: GridAction| {
        if item(ui, on, t(key), keys) {
            chosen = Some(Choice::Do(action));
        }
    };
    act(
        ui,
        any,
        "files.trash",
        &format!("{}⌫", cmd(egui::Key::A).trim_end_matches('A')),
        GridAction::Trash,
    );
    act(
        ui,
        flags.can_trash_rejected,
        "marks.trash_rejected",
        "",
        GridAction::TrashRejected,
    );
    act(ui, any, "files.copy_to", "F8", GridAction::CopyTo);
    act(ui, any, "files.move_to", "F7", GridAction::MoveTo);
    ui.separator();
    act(
        ui,
        any,
        "files.rotate_right",
        "R",
        GridAction::Turn(Orientation::Rotate90),
    );
    act(
        ui,
        any,
        "files.rotate_left",
        "L",
        GridAction::Turn(Orientation::Rotate270),
    );
    act(
        ui,
        any,
        "files.flip_h",
        "H",
        GridAction::Turn(Orientation::FlipH),
    );
    act(
        ui,
        any,
        "files.flip_v",
        "V",
        GridAction::Turn(Orientation::FlipV),
    );
    act(ui, any, "grid.auto_rotate", "", GridAction::AutoRotate);
    ui.separator();
    act(ui, any, "exifdate.menu", "", GridAction::ExifDate);
    act(ui, any, "iptc.menu", "", GridAction::Iptc);
    act(ui, true, "batch.menu", "B", GridAction::Batch);
    act(
        ui,
        true,
        "search.menu",
        &cmd(egui::Key::F),
        GridAction::Search,
    );
    act(ui, true, "slideshow.menu", "W", GridAction::Slideshow);
    if crate::platform::print_available() {
        act(ui, one, "print.menu", &cmd(egui::Key::P), GridAction::Print);
    }
    if crate::platform::capture_available() {
        act(ui, true, "screenshot.menu", "C", GridAction::Screenshot);
    }
    ui.separator();
    act(
        ui,
        one,
        crate::platform::reveal_key(),
        &cmd(egui::Key::R),
        GridAction::Reveal,
    );
    let copy_key = if one {
        "files.copy_path"
    } else {
        "grid.copy_paths"
    };
    act(
        ui,
        any,
        copy_key,
        &ctx.format_shortcut(&egui::KeyboardShortcut::new(
            egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
            egui::Key::C,
        )),
        GridAction::CopyPaths,
    );
    ui.separator();
    ui.menu_button(t("files.show"), |ui| {
        scrolling(ui, |ui| {
            if let Some(filter) = filter_items(ui, filter) {
                chosen = Some(Choice::Do(GridAction::Filter(filter)));
            }
        });
    });
    if ui
        .checkbox(&mut { always_on_top }, t("window.always_on_top"))
        .clicked()
    {
        chosen = Some(Choice::Do(GridAction::AlwaysOnTop));
        ui.close();
    }
    place.map(Choice::Place).or(chosen)
}

/// Developer view: the menu drawn at a fixed place (a screenshot cannot right-click).
pub fn demo(
    ctx: &egui::Context,
    pos: egui::Pos2,
    targets: &[PathBuf],
    flags: Flags,
    mark_of: &MarkOf,
    filter: Filter,
    places: &PlacesSource<'_>,
) {
    egui::Area::new(egui::Id::NULL.with("grid_menu_demo"))
        .fixed_pos(pos)
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            egui::containers::menu::menu_style(ui.style_mut());
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_max_width(300.0);
                ui.with_layout(egui::Layout::top_down_justified(egui::Align::Min), |ui| {
                    show(ui, targets, flags, mark_of, filter, places);
                });
            });
        });
}
