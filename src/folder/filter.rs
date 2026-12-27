//! Filtering the folder by mark: a view over the full list. Pure logic, the marks come in as
//! a function.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use super::{Folder, next_revision};
use crate::marks::Mark;

/// Which pictures are shown, by their mark.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Filter {
    #[default]
    All,
    Favourites,
    Rejected,
    Unmarked,
}

impl Filter {
    fn matches(self, mark: Option<Mark>) -> bool {
        match self {
            Filter::All => true,
            Filter::Favourites => mark == Some(Mark::Favourite),
            Filter::Rejected => mark == Some(Mark::Rejected),
            Filter::Unmarked => mark.is_none(),
        }
    }

    /// The translation key of its name; `None` when nothing is filtered.
    pub fn label_key(self) -> Option<&'static str> {
        match self {
            Filter::All => None,
            Filter::Favourites => Some("filter.favourites"),
            Filter::Rejected => Some("filter.rejected"),
            Filter::Unmarked => Some("filter.unmarked"),
        }
    }
}

/// The mark of a file; `None`: not read yet. A file not read is shown by no filter.
pub type Status<'a> = dyn Fn(&Path) -> Option<Option<Mark>> + 'a;

/// The filtered list.
pub(super) struct View {
    pub(super) filter: Filter,
    pub(super) paths: Vec<PathBuf>,
    /// Shown although they may not match: the picture on screen, the ones marked anew.
    pub(super) pins: HashSet<PathBuf>,
}

/// What the viewer does so that it shows a picture of the view.
#[derive(Debug, PartialEq)]
pub enum Follow {
    /// Stay; this is the position of the picture on screen (`None`: not in the view yet).
    At(Option<usize>),
    Show(PathBuf),
    /// Nothing may stay on screen.
    Hide,
}

/// The picture to go to when the one on screen is not in the view.
#[derive(Debug, PartialEq)]
pub enum Choice {
    Show(PathBuf),
    /// The marks that decide are still being read.
    Wait,
    /// No file of the folder matches.
    Empty,
}

impl Folder {
    /// The filter in effect.
    pub fn filter(&self) -> Filter {
        self.view.as_ref().map_or(Filter::All, |v| v.filter)
    }

    /// Turns a filter on, or (`All`) off. What was kept before is given up.
    pub fn set_filter(&mut self, filter: Filter, status: &Status) {
        self.view = (filter != Filter::All).then(|| View {
            filter,
            paths: Vec::new(),
            pins: HashSet::new(),
        });
        self.view_revision = next_revision();
        self.refilter(status);
    }

    /// Applies the filter again after marks changed. A file whose mark is being read again
    /// stays where it was. Returns true if the view changed. Costs nothing with no filter.
    pub fn refilter(&mut self, status: &Status) -> bool {
        let Some(view) = self.view.as_mut() else {
            return false;
        };
        let before: HashSet<&PathBuf> = view.paths.iter().collect();
        let paths: Vec<PathBuf> = self
            .entries
            .iter()
            .filter(|p| {
                view.pins.contains(*p)
                    || match status(p) {
                        Some(mark) => view.filter.matches(mark),
                        None => before.contains(p),
                    }
            })
            .cloned()
            .collect();
        if paths == view.paths {
            return false;
        }
        view.paths = paths;
        self.view_revision = next_revision();
        true
    }

    /// Keeps these files in the view even when they stop matching (only those in it now).
    pub fn pin<'a>(&mut self, paths: impl IntoIterator<Item = &'a PathBuf>) {
        let Some(view) = self.view.as_mut() else {
            return;
        };
        let wanted: HashSet<&PathBuf> = paths.into_iter().collect();
        view.pins.extend(
            view.paths
                .iter()
                .filter(|p| wanted.contains(p))
                .cloned()
                .collect::<Vec<_>>(),
        );
    }

    /// Gives up what was kept, except `keep` (the picture on screen).
    pub fn release(&mut self, keep: Option<&Path>, status: &Status) {
        if let Some(view) = self.view.as_mut() {
            view.pins.retain(|p| Some(p.as_path()) == keep);
            self.refilter(status);
        }
    }

    /// Takes the filter over from the listing before this one. Only `keep` stays kept.
    pub fn carry_filter(&mut self, old: &Folder, keep: Option<&Path>, status: &Status) {
        let Some(old) = &old.view else {
            return;
        };
        let keep = keep.and_then(|k| self.entries.iter().find(|p| p.as_path() == k));
        self.view = Some(View {
            filter: old.filter,
            paths: old.paths.clone(),
            pins: keep.into_iter().cloned().collect(),
        });
        self.view_revision = next_revision();
        self.refilter(status);
    }

    /// Where to go from `anchor`: the first match from it on, else the nearest one before.
    /// Without an anchor (or one that is gone) the search starts at the beginning.
    pub fn choose(&self, anchor: Option<&Path>, status: &Status) -> Choice {
        let start = anchor
            .and_then(|a| self.entries.iter().position(|p| p == a))
            .unwrap_or(0);
        let filter = self.filter();
        for i in (start..self.entries.len()).chain((0..start).rev()) {
            let path = &self.entries[i];
            match status(path) {
                _ if filter == Filter::All => return Choice::Show(path.clone()),
                Some(mark) if filter.matches(mark) => return Choice::Show(path.clone()),
                Some(_) => {}
                None => return Choice::Wait,
            }
        }
        Choice::Empty
    }

    /// Whether a file opened from outside may be shown with the filter as it is: a file of
    /// this folder that is in the view.
    pub fn keeps_filter_for(&self, path: &Path) -> bool {
        self.filter() != Filter::All
            && self.entries.first().and_then(|p| p.parent()) == path.parent()
            && self.index_of(path).is_some()
    }

    /// Whether the picture on screen stays kept when the folder is listed again: it is in
    /// the view, or new to the folder (e.g. it came back). Not one the filter is leaving.
    pub fn keeps_on_relist(&self, shown: &Path) -> bool {
        self.index_of(shown).is_some() || !self.entries.iter().any(|p| p == shown)
    }

    /// `wanted`: the picture on screen; `hidden`: the one taken off it by the filter.
    pub fn follow(&self, wanted: Option<&Path>, hidden: Option<&Path>, status: &Status) -> Follow {
        if let Some(wanted) = wanted {
            if let Some(i) = self.index_of(wanted) {
                return Follow::At(Some(i));
            }
            // Not a file of this folder (yet): leave it.
            if self.position(&self.entries, wanted).is_none() {
                return Follow::At(None);
            }
        } else if hidden.is_none() && self.filter() == Filter::All {
            return Follow::At(None);
        }
        match self.choose(wanted.or(hidden), status) {
            Choice::Show(path) => Follow::Show(path),
            // Matches further on are known, a nearer one may still come.
            Choice::Wait if wanted.is_some() && self.len() > 0 => Follow::At(None),
            Choice::Wait | Choice::Empty => Follow::Hide,
        }
    }

    /// Pages to position `target`: what was kept is given up, except the target. Returns
    /// its position afterwards.
    pub fn page_to(&mut self, target: usize, status: &Status) -> Option<(usize, PathBuf)> {
        let path = self.get(target)?.clone();
        let Some(view) = self.view.as_mut() else {
            return Some((target, path));
        };
        view.pins.retain(|p| *p == path);
        view.pins.insert(path.clone());
        self.refilter(status);
        Some((self.index_of(&path)?, path))
    }

    /// The next file of the view after (or before) `from`, which is not in it.
    pub fn next_from(&self, from: &Path, forward: bool) -> Option<PathBuf> {
        let at = self.entries.iter().position(|p| p == from)?;
        let shown: HashSet<&PathBuf> = self.paths().iter().collect();
        let mut range: Box<dyn Iterator<Item = &PathBuf>> = if forward {
            Box::new(self.entries[at + 1..].iter())
        } else {
            Box::new(self.entries[..at].iter().rev())
        };
        range.find(|p| shown.contains(p)).cloned()
    }
}

#[cfg(test)]
mod tests;
