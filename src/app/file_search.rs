//! File search (⌘F): the window, and the result list shown as a "virtual folder" in the grid.

use std::path::{Path, PathBuf};

use eframe::egui;

use super::RustViewApp;
use crate::folder::Folder;
use crate::i18n::{t, t_count};
use crate::search::options::SearchSettings;
use crate::ui::search_dialog::SearchDialog;

/// What to go back to when the search view is left.
pub(super) struct SearchView {
    prev_folder: Option<Folder>,
    prev_wanted: Option<PathBuf>,
    pub limit_reached: bool,
    root: PathBuf,
}

impl RustViewApp {
    /// ⌘F: opens the search window (root: the folder of the file we came from).
    pub(super) fn search_action(&mut self) {
        if self.files.search.is_some() || self.grid_op.is_some() || self.editing() {
            return;
        }
        let from = self
            .search
            .as_ref()
            .and_then(|s| s.prev_wanted.clone())
            .or_else(|| self.wanted.clone());
        let Some(root) = from
            .as_deref()
            .and_then(Path::parent)
            .map(Path::to_path_buf)
        else {
            return;
        };
        self.files.search = Some(SearchDialog::new(root, self.settings.search.clone()));
    }

    /// The window closed (or searched): the choices are remembered.
    pub(super) fn remember_search(&mut self, s: SearchSettings) {
        self.settings.search = s;
        self.settings.save();
    }

    /// Shows `results` as a folder in the grid.
    pub(super) fn show_results(
        &mut self,
        results: Vec<PathBuf>,
        limit_reached: bool,
        root: PathBuf,
    ) {
        let folder = Folder::from_list(results, self.order());
        let Some(first) = folder.get(0).cloned() else {
            return;
        };
        if !self.ensure_thumbs() {
            return;
        }
        self.opening = None;
        // A filter may have left nothing on screen: then back to what it took away.
        let came_from = self.wanted.clone().or(self.hidden.take());
        self.grid_seek = None;
        match self.search.as_mut() {
            Some(view) => {
                view.limit_reached = limit_reached;
                view.root = root.clone();
            }
            None => {
                self.search = Some(SearchView {
                    prev_folder: self.folder.take(),
                    prev_wanted: came_from,
                    limit_reached,
                    root: root.clone(),
                });
            }
        }
        self.folder = Some(folder);
        self.index = None;
        self.folder_rx = None;
        self.files.watch = None;
        if self.drawn_is_media() {
            self.video.stop();
        }
        let mut grid = crate::grid::GridState::new(Some(first), self.settings.grid_tile);
        grid.search_root = Some(root);
        self.grid = Some(grid);
    }

    /// Back to the folder and file the search started from.
    pub(super) fn leave_search(&mut self) {
        let Some(view) = self.search.take() else {
            return;
        };
        self.folder = view.prev_folder;
        if let Some(folder) = self.folder.as_mut() {
            folder.forget_sidecars();
            folder.set_filter(crate::folder::Filter::All, &|_| None);
        }
        self.hidden = None;
        self.grid_seek = None;
        self.folder_rx = None;
        self.index = None;
        if let Some(prev) = view.prev_wanted {
            self.index = self.folder.as_ref().and_then(|f| f.index_of(&prev));
            self.folder_rx = Some(Folder::scan_in_background(&prev, self.order()));
            let tile = self.settings.grid_tile;
            if self.grid.is_some() {
                self.grid = Some(crate::grid::GridState::new(Some(prev.clone()), tile));
            }
            let still_shown = self.wanted.as_ref() == Some(&prev)
                && !self.drawn_is_media()
                && self.cache.contains(&prev);
            if !still_shown {
                self.show(prev);
            }
        }
        self.ensure_watch();
    }

    /// Per frame while the grid is open: the header text, and the Back button.
    pub(super) fn search_grid_sync(&mut self) {
        let label = self.search.as_ref().map(|view| {
            let n = self.folder.as_ref().map_or(0, |f| f.all().len());
            let mut text = t_count("search.results", n, &[]);
            if view.limit_reached {
                text.push_str(" · ");
                text.push_str(&t("search.limit"));
            }
            text
        });
        let root = self.search.as_ref().map(|v| v.root.clone());
        let mut back = false;
        if let Some(grid) = self.grid.as_mut() {
            grid.search_label = label;
            grid.search_root = root;
            back = std::mem::take(&mut grid.back_requested);
        }
        if back {
            self.leave_search();
        }
    }

    /// Developer actions: `search-dialog`, `search:PATTERN`, `search-back`.
    #[cfg(feature = "dev-tools")]
    pub(super) fn dev_search(&mut self, name: &str) -> bool {
        if name == "search-dialog" {
            self.search_action();
            return true;
        }
        if name == "search-back" {
            self.leave_search();
            return true;
        }
        let Some(pattern) = name.strip_prefix("search:") else {
            return false;
        };
        let from = self
            .search
            .as_ref()
            .and_then(|s| s.prev_wanted.clone())
            .or_else(|| self.wanted.clone());
        let Some(root) = from.as_deref().and_then(Path::parent) else {
            return true;
        };
        let mut query = crate::search::Query::new(root.to_path_buf());
        query.subfolders = true;
        query.name_pattern = pattern.to_owned();
        let mut found = Vec::new();
        let mut limit_reached = false;
        crate::search::run(
            &query,
            &std::sync::atomic::AtomicBool::new(false),
            |m| match m {
                crate::search::Msg::Found(v) => found.extend(v),
                crate::search::Msg::Done(f) => limit_reached = f.limit_reached,
            },
        );
        self.show_results(found, limit_reached, query.root.clone());
        true
    }

    /// The window's frame (called from `files_ui`).
    pub(super) fn search_dialog_ui(&mut self, ctx: &egui::Context) {
        use crate::ui::dialogs::Answer;
        let palette = self.theme.palette;
        let Some(dialog) = self.files.search.as_mut() else {
            return;
        };
        match dialog.show(ctx, &palette) {
            Answer::Open => {}
            Answer::Cancel => {
                if let Some(d) = self.files.search.take().filter(|d| d.started) {
                    self.remember_search(d.s);
                }
            }
            Answer::Done(outcome) => {
                if let Some(d) = self.files.search.take() {
                    self.remember_search(d.s);
                }
                self.show_results(outcome.results, outcome.limit_reached, outcome.root);
            }
        }
    }
}
