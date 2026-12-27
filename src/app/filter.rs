//! Filtering by mark in the app: turning a filter on and off, and keeping the viewer and the
//! grid on pictures of the view. The rules themselves are in `folder::filter`.

use std::path::PathBuf;

use super::RustViewApp;
use crate::folder::{Choice, Filter, Follow};

impl RustViewApp {
    /// The filter in effect.
    pub(super) fn filter(&self) -> Filter {
        self.folder.as_ref().map_or(Filter::All, |f| f.filter())
    }

    /// The name of the filter in effect, to show; `None`: nothing is filtered.
    pub(super) fn filter_label(&self) -> Option<String> {
        self.filter().label_key().map(crate::i18n::t)
    }

    /// Some marks of the folder are still being read.
    pub(super) fn reading_marks(&self) -> bool {
        self.folder
            .as_ref()
            .is_some_and(|f| !self.marks.all_known(f))
    }

    /// The viewer has nothing to show because of the filter.
    pub(super) fn filtered_away(&self) -> bool {
        self.wanted.is_none()
            && self.filter() != Filter::All
            && self.folder.as_ref().is_some_and(|f| !f.all().is_empty())
    }

    pub(super) fn set_filter(&mut self, filter: Filter) {
        if self.slideshow.is_some() || self.editing() {
            return;
        }
        let Some(folder) = self.folder.as_mut() else {
            return;
        };
        let focus = self.grid.as_ref().and_then(|g| {
            g.focused_path(Some(folder))
                .or_else(|| g.focus_path.clone())
        });
        let marks = &self.marks;
        folder.set_filter(filter, &|p| marks.known(p));
        if let Some(compare) = self.compare.as_mut() {
            compare.filter_changed();
        }
        log::info!(
            "filter: {filter:?}, {} of {}",
            folder.len(),
            folder.all().len()
        );
        if let Some(grid) = self.grid.as_mut() {
            grid.scroll_to_focus();
            self.grid_seek = focus;
        }
        self.sync_filter();
        self.prefetch_neighbours();
    }

    /// Marks changed: the view follows. `keep`: files marked by the user, which stay in the
    /// view until they are paged away from (viewer) or the grid is left.
    pub(super) fn refilter(&mut self, keep: &[PathBuf]) {
        let shown = self.wanted.as_ref().filter(|_| self.grid.is_none());
        let beside = self.companion().cloned();
        let Some(folder) = self.folder.as_mut() else {
            return;
        };
        if folder.filter() == Filter::All {
            return;
        }
        let shown = shown.and_then(|w| folder.get(folder.index_of(w)?).cloned());
        folder.pin(keep.iter().chain(&shown).chain(&beside));
        let marks = &self.marks;
        if folder.refilter(&|p| marks.known(p)) {
            log::debug!("filter: {} of {}", folder.len(), folder.all().len());
        }
        self.sync_filter();
    }

    /// Keeps the position, and what is on screen, in step with the view.
    pub(super) fn sync_filter(&mut self) {
        // Switched to a picture the filter does not show: it stays until paged away from.
        if self.compare_stays_outside() {
            return;
        }
        let Some(folder) = self.folder.as_ref() else {
            return;
        };
        let marks = &self.marks;
        let status = |p: &std::path::Path| marks.known(p);
        if let Some(grid) = self.grid.as_mut()
            && let Some(anchor) = &self.grid_seek
            && let Choice::Show(path) = folder.choose(Some(anchor), &status)
        {
            grid.focus_on(path);
            self.grid_seek = None;
        }
        // Behind the grid, in the editor and in a slideshow the picture stays as it is.
        if self.grid.is_some() || self.slideshow.is_some() || self.editing() {
            self.index = self.wanted.as_deref().and_then(|w| folder.index_of(w));
            return;
        }
        let follow = folder.follow(self.wanted.as_deref(), self.hidden.as_deref(), &status);
        if self.compare.is_some() && !matches!(follow, Follow::At(_)) {
            // The filter takes the active picture: the next one of the view takes its
            // place, and without one the comparison ends and the viewer goes on as usual.
            let gap = self.wanted.as_deref().map_or(0, |w| self.view_position(w));
            if matches!(follow, Follow::Show(_)) && self.compare_page_from(gap) {
                return;
            }
            self.leave_compare();
        }
        let Some(folder) = self.folder.as_ref() else {
            return;
        };
        match follow {
            Follow::At(index) => {
                self.index = index;
                if self.wanted.is_some() {
                    self.hidden = None;
                }
            }
            Follow::Show(path) => {
                self.hidden = None;
                self.index = folder.index_of(&path);
                self.direction = 1;
                self.show(path);
            }
            Follow::Hide => {
                self.index = None;
                if let Some(wanted) = self.wanted.take() {
                    self.video.stop();
                    self.hidden = Some(wanted);
                    self.drawn = None;
                }
            }
        }
    }

    /// Developer action `filter:all|favourites|rejected|unmarked`.
    #[cfg(feature = "dev-tools")]
    pub(super) fn dev_filter(&mut self, name: &str) -> bool {
        let filter = match name.strip_prefix("filter:") {
            Some("all") => Filter::All,
            Some("favourites") => Filter::Favourites,
            Some("rejected") => Filter::Rejected,
            Some("unmarked") => Filter::Unmarked,
            _ => return false,
        };
        self.set_filter(filter);
        true
    }
}
