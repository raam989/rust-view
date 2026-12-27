//! The recent list and the favourite folders, as the app uses them: the start screen, the
//! context menu's lists, the Mac File menu and what is chosen there.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::time::Duration;

use eframe::egui;

use super::RustViewApp;
use crate::files::Undo;
use crate::places::{Command, Lists};
use crate::reach::{FRESH, Reach, State};
use crate::recent::Store;
use crate::settings::Settings;
use crate::ui::places_menu::PlacesSource;
use crate::viewer::input::Action;

/// The lists with what is known about reachability now; nothing is asked. A function of
/// the fields, so a menu can use it while the grid is borrowed.
pub(super) fn lists_of(
    recent: &Store,
    settings: &Settings,
    reach: &Reach,
    current: Option<&Path>,
) -> Lists {
    crate::places::lists(
        &recent.list(),
        settings.remember_recent,
        &settings.favourite_folders,
        current,
        &|p| reach.known(p) == State::Missing,
    )
}

impl RustViewApp {
    /// The folder on screen. None for a search result, or when there is none.
    pub(super) fn current_folder(&self) -> Option<PathBuf> {
        if self.search.is_some() {
            return None;
        }
        let file = self
            .wanted
            .as_ref()
            .or(self.hidden.as_ref())
            .or_else(|| self.folder.as_ref()?.all().first())?;
        let file = std::path::absolute(file).ok()?;
        file.parent().map(Path::to_path_buf)
    }

    pub(super) fn is_favourite(&self) -> bool {
        self.current_folder()
            .is_some_and(|d| self.settings.favourite_folders.contains(&d))
    }

    /// Adds the folder on screen to the favourites (once).
    pub(super) fn add_favourite(&mut self) {
        let Some(dir) = self.current_folder().filter(|d| d.to_str().is_some()) else {
            return;
        };
        if !self.settings.favourite_folders.contains(&dir) {
            self.settings.favourite_folders.push(dir);
            self.settings.save();
        }
    }

    pub(super) fn remove_favourite(&mut self, dir: &Path) {
        let before = self.settings.favourite_folders.len();
        self.settings.favourite_folders.retain(|d| d != dir);
        if self.settings.favourite_folders.len() != before {
            self.settings.save();
        }
    }

    pub(super) fn place_lists(&self) -> Lists {
        let current = self.current_folder();
        lists_of(
            &self.recent,
            &self.settings,
            &self.reach,
            current.as_deref(),
        )
    }

    /// A list is on screen: asks what of it is there, and draws again when the answers
    /// are old.
    pub(super) fn ask_places(&mut self, ctx: &egui::Context) {
        let paths = self.place_lists().paths();
        self.reach.states(&paths);
        if !paths.is_empty() {
            ctx.request_repaint_after(FRESH + Duration::from_millis(100));
        }
    }

    /// What was chosen in a list, with the guards of ⌘O.
    pub(super) fn run_place(&mut self, command: Command, ctx: &egui::Context) {
        if self.editing() || self.modal_busy() {
            return;
        }
        match command {
            Command::OpenDialog => self.run(Action::OpenFile, ctx),
            Command::FolderDialog => self.run(Action::OpenFolder, ctx),
            Command::Open(path) => {
                let folder = self.settings.favourite_folders.contains(&path)
                    || self.recent.list().folders.contains(&path);
                if folder {
                    self.open_new_folder(path);
                } else {
                    self.open_external(path, ctx);
                }
            }
            Command::ClearRecent => self.recent.clear(),
            Command::ToggleFavourite => match self.current_folder() {
                Some(dir) if self.is_favourite() => self.remove_favourite(&dir),
                _ => self.add_favourite(),
            },
            Command::RemoveFavourite(dir) => self.remove_favourite(&dir),
        }
        ctx.request_repaint();
    }

    /// A line of the Mac File menu (or its ⌘O, which the menu takes before egui sees it).
    /// Ignored whenever the key would be: under a window, a dialog or a text field.
    pub(super) fn run_menu_command(&mut self, command: Command, ctx: &egui::Context) {
        if command == Command::OpenDialog {
            // Should the key reach egui as well, it must not open a second dialog.
            ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::O));
        }
        if self.keyboard_free(ctx) {
            self.run_place(command, ctx);
        }
    }

    /// The right-click menu of the viewer.
    pub(super) fn context_menu(
        &mut self,
        ctx: &egui::Context,
        response: &egui::Response,
        menu: &crate::ui::context_menu::MenuState,
    ) {
        use crate::ui::context_menu::Picked;
        let seen = Cell::new(false);
        let picked = {
            let lists = || self.place_lists();
            let source = PlacesSource {
                recent_on: self.settings.remember_recent,
                lists: &lists,
                seen: &seen,
            };
            crate::ui::context_menu::show(response, menu, &source)
        };
        if seen.get() {
            self.ask_places(ctx);
        }
        match picked {
            Some(Picked::Action(action)) => self.run(action, ctx),
            Some(Picked::Place(command)) => self.run_place(command, ctx),
            None => {}
        }
    }

    /// The empty window.
    pub(super) fn start_screen(&mut self, ui: &mut egui::Ui, area: egui::Rect) {
        let ctx = ui.ctx().clone();
        // While a folder is being listed there is nothing to choose from yet.
        if self.opening.is_some() {
            return;
        }
        self.ask_places(&ctx);
        let lists = self.place_lists();
        // The new version button, if the check found one, at the bottom.
        let height = crate::ui::credit::block_height();
        let footer = if height > 0.0 { height + 14.0 } else { 0.0 };
        let mut above = area;
        above.max.y -= footer;
        let drawn = crate::ui::start_screen::show(ui, above, &self.theme.palette, &lists);
        if height > 0.0 {
            let rect = egui::Rect::from_min_max(
                egui::pos2(area.center().x - 130.0, area.max.y - 14.0 - height),
                egui::pos2(area.center().x + 130.0, area.max.y - 14.0),
            );
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(rect)
                    .layout(egui::Layout::top_down(egui::Align::Center)),
            );
            crate::ui::credit::start_screen(&mut child, &self.theme.palette);
        }
        if let Some(command) = drawn.command {
            self.run_place(command, &ctx);
        }
    }

    /// Keeps the Mac File menu in step; it is only rebuilt when something in it changed.
    pub(super) fn sync_file_menu(&mut self) {
        if !crate::platform::has_file_menu() || self.frames < 2 {
            return;
        }
        // Compared before the lines are made: shortening the paths is too much per frame.
        let source = (self.place_lists(), crate::places::texts());
        if self.file_menu.as_ref() != Some(&source) {
            let items = crate::places::file_menu(&source.0, &source.1);
            crate::platform::set_file_menu(&crate::i18n::t("places.file_menu"), &items);
            self.file_menu = Some(source);
        }
    }

    #[cfg(feature = "dev-tools")]
    pub(super) fn demo_context_menu(
        &self,
        ctx: &egui::Context,
        menu: &crate::ui::context_menu::MenuState,
    ) {
        let lists = || self.place_lists();
        let source = PlacesSource {
            recent_on: self.settings.remember_recent,
            lists: &lists,
            seen: &Cell::new(false),
        };
        crate::ui::context_menu::demo(ctx, egui::pos2(12.0, 12.0), menu, &source);
    }

    /// Developer view of one of the submenus (`places-menu:recent` / `:favourites`).
    #[cfg(feature = "dev-tools")]
    pub(super) fn demo_places_menu(&mut self, ctx: &egui::Context) {
        let Some(which) = self.dev.places_demo.as_deref() else {
            return;
        };
        let texts = crate::places::texts();
        let lists = self.place_lists();
        let items = if which == "recent" {
            crate::places::recent_items(&lists, &texts)
        } else {
            crate::places::favourite_items(&lists, &texts)
        };
        self.ask_places(ctx);
        crate::ui::places_menu::demo(ctx, egui::pos2(12.0, 12.0), &items);
    }

    /// Recent entries go where an undone step took the files back.
    pub(super) fn recent_undone(&mut self, undo: &Undo) {
        match undo {
            Undo::Moved { from, to } => self.recent.renamed(&[(to.clone(), from.clone())]),
            Undo::Group(steps) => {
                for step in steps {
                    self.recent_undone(step);
                }
            }
            _ => {}
        }
    }

    /// Developer actions: `open-folder:DIR`, `favourite-add`, `favourite-remove`,
    /// `recent-clear`, `recent-log` (the lists, and which places are there),
    /// `places-menu:recent|favourites` (draws the submenu), `file-menu-log` (the Mac File
    /// menu as the system has it), `file-menu-open` (as if it were opened), `file-menu-pick:I.J` (chooses that line of it).
    #[cfg(feature = "dev-tools")]
    pub(super) fn dev_recent(&mut self, name: &str) -> bool {
        if let Some(dir) = name.strip_prefix("open-folder:") {
            self.open_new(PathBuf::from(dir));
            return true;
        }
        if let Some(which) = name.strip_prefix("places-menu:") {
            self.dev.places_demo = Some(which.to_owned());
            return true;
        }
        if let Some(line) = name.strip_prefix("file-menu-pick:") {
            let line: Vec<usize> = line.split('.').filter_map(|n| n.parse().ok()).collect();
            crate::platform::pick_file_menu(&line);
            return true;
        }
        match name {
            "file-menu-open" => crate::platform::open_file_menu_check(),
            "file-menu-log" => log::info!("File menu:\n{}", crate::platform::dump_file_menu()),
            "favourite-add" => self.add_favourite(),
            "favourite-remove" => {
                if let Some(dir) = self.current_folder().filter(|_| self.is_favourite()) {
                    self.remove_favourite(&dir);
                }
            }
            "recent-clear" => self.recent.clear(),
            "recent-log" => {
                let list = self.recent.list();
                let places: Vec<PathBuf> = [
                    &list.files[..],
                    &list.folders[..],
                    &self.settings.favourite_folders[..],
                ]
                .concat();
                let states = self.reach.states(&places);
                log::info!(
                    "recent files {:?}, folders {:?}, favourites {:?}",
                    list.files,
                    list.folders,
                    self.settings.favourite_folders
                );
                for (place, state) in places.iter().zip(states) {
                    log::info!("  {state:?} {}", place.display());
                }
            }
            _ => return false,
        }
        true
    }
}
