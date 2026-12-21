//! The right-click menu of the viewer: file operations, rotation, order and filter.

use eframe::egui::{self, Button};

use crate::decode::Orientation;
use crate::i18n::t;
use crate::settings::{Show, SortBy};
use crate::viewer::input::Action;

/// What the menu needs to know about the current state.
pub struct MenuState {
    /// A file is shown (not the empty window).
    pub has_file: bool,
    /// The file is a video or audio file (no rotation, no image copy).
    pub is_media: bool,
    /// The file is an EXE / DLL / ICL shown for its icons.
    pub is_exe: bool,
    pub can_undo: bool,
    /// The image is turned on screen (⌘S saves the turn).
    pub turned: bool,
    pub sort_by: SortBy,
    pub descending: bool,
    pub show: Show,
}

/// "⌘C" on macOS, "Ctrl+C" elsewhere.
fn shortcut(ctx: &egui::Context, key: egui::Key, shift: bool) -> String {
    let mods = if shift {
        egui::Modifiers::COMMAND | egui::Modifiers::SHIFT
    } else {
        egui::Modifiers::COMMAND
    };
    ctx.format_shortcut(&egui::KeyboardShortcut::new(mods, key))
}

/// A menu line; closes the menu when clicked.
fn item(ui: &mut egui::Ui, enabled: bool, key: &str, keys: &str) -> bool {
    let clicked = ui
        .add_enabled(enabled, Button::new(t(key)).shortcut_text(keys))
        .clicked();
    if clicked {
        ui.close();
    }
    clicked
}

/// Shows the menu on right click (without dragging) on `response`. Returns the chosen action.
pub fn show(response: &egui::Response, s: &MenuState) -> Option<Action> {
    let mut chosen = None;
    response.context_menu(|ui| {
        let ctx = ui.ctx().clone();
        ui.set_min_width(240.0);
        let file = s.has_file;
        let image = file && !s.is_media;
        if item(
            ui,
            file,
            crate::platform::reveal_key(),
            &shortcut(&ctx, egui::Key::R, false),
        ) {
            chosen = Some(Action::Reveal);
        }
        if item(
            ui,
            image,
            "files.copy_image",
            &shortcut(&ctx, egui::Key::C, false),
        ) {
            chosen = Some(Action::CopyImage);
        }
        if item(
            ui,
            file,
            "files.copy_path",
            &shortcut(&ctx, egui::Key::C, true),
        ) {
            chosen = Some(Action::CopyPath);
        }
        ui.separator();
        if item(ui, file, "files.rename", "F2") {
            chosen = Some(Action::Rename);
        }
        if item(ui, file, "files.copy_to", "F8") {
            chosen = Some(Action::CopyToFolder);
        }
        if item(ui, file, "files.move_to", "F7") {
            chosen = Some(Action::MoveToFolder);
        }
        let trash_keys = if ctx.os() == egui::os::OperatingSystem::Mac {
            shortcut(&ctx, egui::Key::Backspace, false)
        } else {
            "Del".to_owned()
        };
        if item(ui, file, "files.trash", &trash_keys) {
            chosen = Some(Action::Trash);
        }
        ui.separator();
        if item(ui, image, "files.rotate_right", "R") {
            chosen = Some(Action::Turn(Orientation::Rotate90));
        }
        if item(ui, image, "files.rotate_left", "L") {
            chosen = Some(Action::Turn(Orientation::Rotate270));
        }
        if item(ui, image, "files.flip_h", "H") {
            chosen = Some(Action::Turn(Orientation::FlipH));
        }
        if item(ui, image, "files.flip_v", "V") {
            chosen = Some(Action::Turn(Orientation::FlipV));
        }
        if item(ui, image, "grid.auto_rotate", "") {
            chosen = Some(Action::AutoRotate);
        }
        ui.separator();
        if item(ui, file, "grid.open", "T") {
            chosen = Some(Action::ToggleGrid);
        }
        if item(ui, file, "info.title", "I") {
            chosen = Some(Action::ToggleInfo);
        }
        if item(ui, image, "exifdate.menu", "") {
            chosen = Some(Action::ExifDate);
        }
        if item(ui, image, "iptc.menu", "") {
            chosen = Some(Action::Iptc);
        }
        if item(
            ui,
            file,
            "search.menu",
            &shortcut(&ctx, egui::Key::F, false),
        ) {
            chosen = Some(Action::Search);
        }
        if item(
            ui,
            true,
            "open_file.menu",
            &shortcut(&ctx, egui::Key::O, false),
        ) {
            chosen = Some(Action::OpenFile);
        }
        if s.is_exe && item(ui, true, "exe_icons.menu", "") {
            chosen = Some(Action::ExtractIcons);
        }
        if crate::platform::print_available()
            && item(ui, file, "print.menu", &shortcut(&ctx, egui::Key::P, false))
        {
            chosen = Some(Action::Print);
        }
        if crate::platform::capture_available() && item(ui, true, "screenshot.menu", "C") {
            chosen = Some(Action::Screenshot);
        }
        if item(ui, file, "slideshow.menu", "W") {
            chosen = Some(Action::Slideshow);
        }
        if item(ui, file, "batch.menu", "B") {
            chosen = Some(Action::Batch);
        }
        if item(ui, image, "edit.open", "E") {
            chosen = Some(Action::ToggleEdit);
        }
        if s.turned && item(ui, image, "edit.save", &shortcut(&ctx, egui::Key::S, false)) {
            chosen = Some(Action::Save);
        }
        if item(
            ui,
            image,
            "edit.save_as",
            &shortcut(&ctx, egui::Key::S, true),
        ) {
            chosen = Some(Action::SaveAs);
        }
        ui.separator();
        ui.menu_button(t("files.sort"), |ui| {
            for (by, key) in [
                (SortBy::Name, "files.sort_name"),
                (SortBy::Date, "files.sort_date"),
                (SortBy::Size, "files.sort_size"),
                (SortBy::Type, "files.sort_type"),
            ] {
                if ui.radio(s.sort_by == by, t(key)).clicked() {
                    chosen = Some(Action::SortBy(by));
                    ui.close();
                }
            }
            ui.separator();
            if ui
                .checkbox(&mut s.descending.clone(), t("files.sort_descending"))
                .clicked()
            {
                chosen = Some(Action::ToggleDescending);
                ui.close();
            }
        });
        ui.menu_button(t("files.show"), |ui| {
            for (show, key) in [
                (Show::All, "files.show_all"),
                (Show::ImagesOnly, "files.show_images"),
            ] {
                if ui.radio(s.show == show, t(key)).clicked() {
                    chosen = Some(Action::Show(show));
                    ui.close();
                }
            }
        });
        if s.can_undo {
            ui.separator();
            if item(ui, true, "files.undo", &shortcut(&ctx, egui::Key::Z, false)) {
                chosen = Some(Action::Undo);
            }
        }
    });
    chosen
}
