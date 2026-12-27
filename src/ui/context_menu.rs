//! The right-click menu of the viewer: file operations, rotation, order and filter.

use eframe::egui::{self, Button, Checkbox, RichText};

use crate::decode::Orientation;
use crate::folder::Filter;
use crate::i18n::t;
use crate::marks::Mark;
use crate::places::Command;
use crate::settings::{Show, SortBy};
use crate::ui::places_menu::PlacesSource;
use crate::viewer::input::Action;

/// What the menu needs to know about the current state.
pub struct MenuState {
    /// A file is shown (not the empty window).
    pub has_file: bool,
    /// The file is a video or audio file (no rotation, no image copy).
    pub is_media: bool,
    /// The file is an EXE / DLL / ICL shown for its icons.
    pub is_exe: bool,
    /// An animation is playing: one of its frames can be saved.
    pub is_animation: bool,
    pub can_undo: bool,
    /// The image is turned on screen (⌘S saves the turn).
    pub turned: bool,
    pub sort_by: SortBy,
    pub descending: bool,
    pub show: Show,
    pub filter: Filter,
    /// "Move pictures marked for the Trash" is possible.
    pub can_trash_rejected: bool,
    pub always_on_top: bool,
    /// The zoom is kept while paging.
    pub keep_zoom: bool,
    /// Two pictures are side by side.
    pub comparing: bool,
    /// The file takes a mark, and the one it has.
    pub markable: bool,
    pub mark: Option<Mark>,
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

/// A menu line with a check box and its key; closes the menu when clicked.
pub(crate) fn check_item(
    ui: &mut egui::Ui,
    enabled: bool,
    mut checked: bool,
    key: &str,
    keys: &str,
) -> bool {
    let text = (t(key), egui::Atom::grow(), RichText::new(keys).weak());
    let width = ui.available_width() - ui.spacing().button_padding.x;
    let clicked = ui
        .scope(|ui| {
            ui.set_max_width(width);
            ui.add_enabled(enabled, Checkbox::new(&mut checked, text))
        })
        .inner
        .clicked();
    if clicked {
        ui.close();
    }
    clicked
}

/// The radio buttons of the mark filter; returns the one clicked.
pub(crate) fn filter_items(ui: &mut egui::Ui, current: Filter) -> Option<Filter> {
    let mut chosen = None;
    for (filter, key) in [
        (Filter::All, "filter.all"),
        (Filter::Favourites, "filter.favourites"),
        (Filter::Rejected, "filter.rejected"),
        (Filter::Unmarked, "filter.unmarked"),
    ] {
        if ui.radio(current == filter, t(key)).clicked() {
            chosen = Some(filter);
            ui.close();
        }
    }
    chosen
}

/// What stays free of a menu's height in the window.
const MENU_MARGIN: f32 = 28.0;

/// Menu content that scrolls when the window is too low for all of it; else it looks as
/// without this.
pub(crate) fn scrolling<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let height = (ui.ctx().content_rect().height() - MENU_MARGIN).max(60.0);
    // A bar that is there without hovering, so that it shows there is more below.
    let mut bar = egui::style::ScrollStyle::solid();
    // The theme's widget fill is the same as the bar's track.
    bar.foreground_color = true;
    ui.spacing_mut().scroll = bar;
    egui::ScrollArea::vertical()
        .max_height(height)
        .min_scrolled_height(height)
        .show(ui, add)
        .inner
}

/// What was picked in the menu.
pub enum Picked {
    Action(Action),
    /// Something from the recent or favourite lists.
    Place(Command),
}

/// Shows the menu on right click (without dragging) on `response`. Returns what was chosen.
pub fn show(response: &egui::Response, s: &MenuState, places: &PlacesSource<'_>) -> Option<Picked> {
    let mut chosen = None;
    response.context_menu(|ui| chosen = scrolling(ui, |ui| contents(ui, s, places)));
    chosen
}

/// Developer view: the menu drawn at a fixed place (a screenshot cannot right-click).
#[cfg(feature = "dev-tools")]
pub fn demo(ctx: &egui::Context, pos: egui::Pos2, s: &MenuState, places: &PlacesSource<'_>) {
    egui::Area::new(egui::Id::NULL.with("viewer_menu_demo"))
        .fixed_pos(pos)
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                // As the real menu lays it out: frameless lines of one width.
                egui::containers::menu::menu_style(ui.style_mut());
                ui.set_max_width(300.0);
                let layout = egui::Layout::top_down_justified(egui::Align::Min);
                ui.with_layout(layout, |ui| scrolling(ui, |ui| contents(ui, s, places)));
            });
        });
}

fn contents(ui: &mut egui::Ui, s: &MenuState, places: &PlacesSource<'_>) -> Option<Picked> {
    let mut chosen = None;
    let place;
    {
        let ctx = ui.ctx().clone();
        ui.set_min_width(240.0);
        if item(
            ui,
            true,
            "open_file.menu",
            &shortcut(&ctx, egui::Key::O, false),
        ) {
            chosen = Some(Action::OpenFile);
        }
        if item(ui, true, "open_folder.menu", "") {
            chosen = Some(Action::OpenFolder);
        }
        place = crate::ui::places_menu::show(ui, places);
        if crate::platform::clipboard_available()
            && item(
                ui,
                true,
                "clipboard.menu",
                &shortcut(&ctx, egui::Key::V, false),
            )
        {
            chosen = Some(Action::PasteClipboard);
        }
        ui.separator();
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
        if s.is_animation && item(ui, true, "files.save_frame", "") {
            chosen = Some(Action::SaveFrame);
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
        for (mark, key, keys) in [
            (Mark::Favourite, "marks.menu_favourite", "K"),
            (Mark::Rejected, "marks.menu_rejected", "X"),
        ] {
            if check_item(ui, s.markable, s.mark == Some(mark), key, keys) {
                chosen = Some(Action::Mark(mark));
            }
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
        if item(ui, s.can_trash_rejected, "marks.trash_rejected", "") {
            chosen = Some(Action::TrashRejected);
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
        let compare = if s.comparing {
            "compare.leave_menu"
        } else {
            "compare.menu"
        };
        if item(ui, image, compare, "D") {
            chosen = Some(Action::ToggleCompare);
        }
        let keep_zoom = file && !s.comparing;
        if check_item(ui, keep_zoom, s.keep_zoom, "viewer.keep_zoom_menu", "Z") {
            chosen = Some(Action::ToggleKeepZoom);
        }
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
            scrolling(ui, |ui| {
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
        });
        ui.menu_button(t("files.show"), |ui| {
            scrolling(ui, |ui| {
                for (show, key) in [
                    (Show::All, "files.show_all"),
                    (Show::ImagesOnly, "files.show_images"),
                ] {
                    if ui.radio(s.show == show, t(key)).clicked() {
                        chosen = Some(Action::Show(show));
                        ui.close();
                    }
                }
                ui.separator();
                if let Some(filter) = filter_items(ui, s.filter) {
                    chosen = Some(Action::Filter(filter));
                }
            });
        });
        ui.separator();
        if ui
            .checkbox(&mut { s.always_on_top }, t("window.always_on_top"))
            .clicked()
        {
            chosen = Some(Action::ToggleAlwaysOnTop);
            ui.close();
        }
        if s.can_undo {
            ui.separator();
            if item(ui, true, "files.undo", &shortcut(&ctx, egui::Key::Z, false)) {
                chosen = Some(Action::Undo);
            }
        }
    }
    place.map(Picked::Place).or(chosen.map(Picked::Action))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grid::menu::Flags;
    use eframe::egui::{Event, PointerButton, Pos2, RawInput, Rect, Sense, pos2, vec2};

    /// Right-clicks in a window of `height` and returns where the menu ended up.
    fn menu_rect(height: f32, mut add: impl FnMut(&mut egui::Ui)) -> Rect {
        let ctx = egui::Context::default();
        let at = pos2(200.0, height / 2.0);
        let button = |pressed| Event::PointerButton {
            pos: at,
            button: PointerButton::Secondary,
            pressed,
            modifiers: Default::default(),
        };
        let frames = [
            vec![],
            vec![Event::PointerMoved(at), button(true)],
            vec![button(false)],
            vec![],
            vec![],
            vec![],
        ];
        let mut popup = None;
        for events in frames {
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, height))),
                events,
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                let response = ui.allocate_response(ui.available_size(), Sense::click());
                popup = Some(egui::Popup::default_response_id(&response));
                response.context_menu(&mut add);
            });
            output.textures_delta.clear();
        }
        ctx.memory(|m| m.area_rect(popup.unwrap()))
            .expect("the menu is open")
    }

    fn with_places(add: impl FnOnce(&PlacesSource<'_>)) {
        add(&PlacesSource {
            recent_on: true,
            lists: &Default::default,
            seen: &Default::default(),
        });
    }

    fn viewer_menu(height: f32) -> Rect {
        let state = MenuState {
            has_file: true,
            is_media: false,
            is_exe: true,
            is_animation: true,
            can_undo: true,
            turned: true,
            sort_by: SortBy::Name,
            descending: false,
            show: Show::All,
            filter: Filter::All,
            can_trash_rejected: true,
            always_on_top: false,
            keep_zoom: true,
            comparing: false,
            markable: true,
            mark: None,
        };
        menu_rect(height, |ui| {
            with_places(|places| {
                scrolling(ui, |ui| contents(ui, &state, places));
            });
        })
    }

    fn grid_menu(height: f32) -> Rect {
        let targets = vec![std::path::PathBuf::from("a.png")];
        let flags = Flags {
            always_on_top: false,
            can_trash_rejected: true,
        };
        menu_rect(height, |ui| {
            with_places(|places| {
                crate::grid::menu::show(ui, &targets, flags, &|_| None, Filter::All, places);
            });
        })
    }

    #[test]
    fn menus_stay_inside_a_low_window_and_are_not_cut_in_a_high_one() {
        for menu in [viewer_menu, grid_menu] {
            let full = menu(2000.0);
            assert!(full.height() > 400.0, "{full}");
            let low = menu(300.0);
            assert!(low.top() >= 0.0 && low.bottom() <= 300.0, "{low}");
            // Only the scroll bar is added.
            let wider = low.width() - full.width();
            assert!((0.0..=12.0).contains(&wider), "{wider}");
        }
    }
}
