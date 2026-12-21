//! The right-click menu of the grid: acts on the selected files.

use std::path::PathBuf;

use eframe::egui::{self, Button};

use super::input::GridAction;
use crate::decode::Orientation;
use crate::i18n::t;

/// What the user picked.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Choice {
    /// Show the (single) selected file in the viewer.
    Open,
    Do(GridAction),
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

/// The menu items. `targets`: the selected files (the menu is disabled without any).
pub fn show(ui: &mut egui::Ui, targets: &[PathBuf]) -> Option<Choice> {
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
    chosen
}

/// Developer view: the menu drawn at a fixed place (a screenshot cannot right-click).
pub fn demo(ctx: &egui::Context, pos: egui::Pos2, targets: &[PathBuf]) {
    egui::Area::new(egui::Id::NULL.with("grid_menu_demo"))
        .fixed_pos(pos)
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                show(ui, targets);
            });
        });
}
