//! The thumbnail grid in the app: opening and closing (T), the grid frame, developer actions.

use std::cell::Cell;
use std::path::PathBuf;

use eframe::egui;

use super::RustViewApp;
use super::recent::lists_of;
use crate::grid::{Exit, GridState, Pool};
use crate::ui::places_menu::PlacesSource;

impl RustViewApp {
    /// The thumbnail pool exists (false: no cache folder, no grid).
    pub(super) fn ensure_thumbs(&mut self) -> bool {
        if self.thumbs.is_none() {
            self.thumbs = Pool::new(self.settings.thumb_cache_mb);
        }
        if self.thumbs.is_none() {
            log::warn!("thumbnail grid unavailable: no cache folder");
            return false;
        }
        true
    }

    /// T: viewer <-> grid.
    pub(super) fn toggle_grid(&mut self) {
        if self.grid.is_some() {
            self.close_grid(None);
            return;
        }
        if (self.wanted.is_none() && !self.filtered_away()) || self.editing() {
            return;
        }
        if !self.ensure_thumbs() {
            return;
        }
        // A video does not keep playing behind the grid.
        if self.drawn_is_media() {
            self.video.stop();
        }
        log::info!("grid: opening");
        self.release_kept(self.wanted.clone());
        self.grid_seek = None;
        self.grid_came_from = self.drawn.clone();
        let focus = self.wanted.clone().or_else(|| self.hidden.clone());
        self.grid = Some(GridState::new(focus, self.settings.grid_tile));
    }

    /// Back to the viewer, on `open` or else on the focused file.
    pub(super) fn close_grid(&mut self, open: Option<PathBuf>) {
        let Some(grid) = self.grid.take() else {
            return;
        };
        if let Some(pool) = &self.thumbs {
            pool.set_wanted(Vec::new());
        }
        let target = open.or_else(|| grid.focused_path(self.folder.as_ref()));
        self.grid_seek = None;
        self.release_kept(target.clone());
        let came_from = self.grid_came_from.take();
        let Some(path) = target else {
            self.sync_filter();
            return;
        };
        self.keep_zoom_after_grid(came_from, &path);
        self.hidden = None;
        if let Some(i) = self.folder.as_ref().and_then(|f| f.index_of(&path)) {
            self.index = Some(i);
        }
        let still_shown = self.wanted.as_ref() == Some(&path)
            && !self.drawn_is_media()
            && self.cache.contains(&path);
        if !still_shown {
            self.show(path);
        }
    }

    /// The grid is opened or closed: what was marked anew under a filter leaves the view,
    /// except `keep`.
    pub(super) fn release_kept(&mut self, keep: Option<PathBuf>) {
        if let Some(folder) = self.folder.as_mut() {
            let marks = &self.marks;
            folder.release(keep.as_deref(), &|p| marks.known(p));
        }
    }

    /// One frame while the grid is open (instead of the viewer).
    pub(super) fn grid_frame(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        self.info_panel_ui(ui);
        let keyboard = !self.settings_open
            && !self.help_open
            && !self.about_open
            && !self.files.dialog_open()
            && !ctx.egui_wants_keyboard_input()
            && self.bench.is_none();
        let palette = self.theme.palette;
        let always_on_top = self.always_on_top;
        let can_trash_rejected = self.can_trash_rejected();
        let current = self.current_folder();
        let seen = Cell::new(false);
        #[cfg(feature = "dev-tools")]
        self.demo_places_menu(ctx);
        let (Some(grid), Some(pool)) = (self.grid.as_mut(), self.thumbs.as_ref()) else {
            return;
        };
        grid.always_on_top = always_on_top;
        grid.can_trash_rejected = can_trash_rejected;
        grid.reading_marks = self
            .folder
            .as_ref()
            .is_some_and(|f| !self.marks.all_known(f));
        let (recent, settings, reach) = (&self.recent, &self.settings, &self.reach);
        let lists = || lists_of(recent, settings, reach, current.as_deref());
        let places = PlacesSource {
            recent_on: settings.remember_recent,
            lists: &lists,
            seen: &seen,
        };
        let exit = grid.ui(
            ui,
            self.folder.as_ref(),
            pool,
            &palette,
            &self.checkerboard,
            keyboard,
            &|path| self.marks.mark_of(path),
            &places,
        );
        let tile = grid.tile;
        #[cfg(feature = "dev-tools")]
        let settled = grid.settled;
        if seen.get() {
            self.ask_places(ctx);
        }
        match exit {
            Some(Exit::Open(path)) => self.close_grid(Some(path)),
            Some(Exit::Place(command)) => self.run_place(command, ctx),
            Some(Exit::Do(action)) => self.grid_act(action, None, ctx),
            Some(Exit::ToggleInfo) => self.toggle_info(),
            Some(Exit::Close) => {
                if self.files.close_dialog() {
                    // a dialog was open: only that closes
                } else if self.close_settings_window() {
                    // a settings window was open: only that closes
                } else if self.cancel_grid_op() {
                    // a batch was running: only that is cancelled
                } else {
                    self.close_grid(None);
                }
            }
            Some(Exit::Escape) => {
                if self.files.close_dialog() {
                    // a dialog was open: only that closes
                } else if self.close_settings_window() {
                    // a settings window was open: only that closes
                } else if self.cancel_opening() {
                    // a folder was being listed: only that is given up
                } else if self.cancel_grid_op() {
                    // a batch was running: only that is cancelled
                } else if self.search.is_some() {
                    self.leave_search();
                } else {
                    self.close_grid(None);
                }
            }
            None => {}
        }
        // The tile size is saved when the slider is let go (not on every frame).
        if tile != self.settings.grid_tile && !ctx.input(|i| i.pointer.any_down()) {
            self.settings.grid_tile = tile;
            self.settings.save();
        }
        self.search_grid_sync();
        #[cfg(feature = "dev-tools")]
        self.dev_pump(ctx);
        self.settings_ui(ctx);
        self.files_ui(ctx);
        self.poll_background(ctx);
        self.update_title(ctx);
        #[cfg(feature = "dev-tools")]
        self.screenshot_step(ctx, settled && self.grid_op.is_none());
        self.run_pending_print();
        self.opening_message(ctx);
        self.sync_file_menu();
        self.recent.start();
    }

    /// Developer actions of the grid (see `GridState::dev_command`).
    #[cfg(feature = "dev-tools")]
    pub(super) fn dev_grid_action(&mut self, name: &str, ctx: &egui::Context) -> bool {
        if self.dev_grid_op(name, ctx) {
            return true;
        }
        // `grid-open`: Enter on the focused tile.
        if name == "grid-open" && self.grid.is_some() {
            let path = self
                .grid
                .as_ref()
                .and_then(|g| g.focused_path(self.folder.as_ref()));
            self.close_grid(path);
            return true;
        }
        let paths: Vec<PathBuf> = self
            .folder
            .as_ref()
            .map(|f| f.paths().to_vec())
            .unwrap_or_default();
        self.grid
            .as_mut()
            .is_some_and(|g| g.dev_command(name, &paths))
    }
}
