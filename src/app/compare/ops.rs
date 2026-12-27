//! What happens to a comparison when files change: trashed, moved, renamed, edited by
//! another program or brought back by Undo. The operations themselves are the viewer's and
//! act on the active picture; here the two sides are kept in step with the disk.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use super::{Compare, Origin, view_position};
use crate::app::RustViewApp;
use crate::files::Undo;
use crate::marks::{Stamp, stamp};

impl Compare {
    /// The filter was changed: its rules hold for the active picture again.
    pub(in crate::app) fn filter_changed(&mut self) {
        self.outside = None;
    }

    /// Our own mark write changed the standing file: its new state is not a change.
    pub(in crate::app) fn adopt_stamp(
        &mut self,
        path: &Path,
        carried: impl Fn(Stamp) -> Option<Stamp>,
    ) {
        if self.other == path
            && let Some(new) = self.other_stamp.and_then(carried)
        {
            self.other_stamp = Some(new);
        }
    }

    /// The standing file is `path` and is not as it was decoded.
    pub(in crate::app) fn changed_under_us(&self, path: &Path, now: Stamp) -> bool {
        self.other == path && self.other_stamp.is_some_and(|old| old != now)
    }

    /// The cached picture of `path` was dropped: it may be requested once more.
    pub(in crate::app) fn ask_again(&mut self, path: &Path) {
        self.asked.remove(path);
    }
}

impl RustViewApp {
    /// How many pictures of the view come before `path`.
    pub(in crate::app) fn view_position(&self, path: &Path) -> usize {
        self.folder.as_ref().map_or(0, |f| view_position(f, path))
    }

    /// The first picture for the active side at or after position `gap` of the view, else
    /// the nearest before it. False if the view has none.
    pub(in crate::app) fn compare_page_from(&mut self, gap: usize) -> bool {
        let target = {
            let (Some(compare), Some(folder)) = (self.compare.as_ref(), self.folder.as_ref())
            else {
                return false;
            };
            let usable = |i: usize| {
                folder.get(i).is_some_and(|p| {
                    *p != compare.other && !compare.failed.contains(p) && self.can_compare(p)
                })
            };
            let gap = gap.min(folder.len());
            (gap..folder.len())
                .find(|&i| usable(i))
                .or_else(|| (0..gap).rev().find(|&i| usable(i)))
        };
        let marks = &self.marks;
        let Some((index, path)) =
            target.and_then(|t| self.folder.as_mut()?.page_to(t, &|p| marks.known(p)))
        else {
            return false;
        };
        self.compare_show(Some(index), path, 1);
        true
    }

    /// The active picture left the folder (the list does not have it any more): the next
    /// one takes its place. Without one, the standing picture is what remains.
    pub(in crate::app) fn compare_replace_active(&mut self, gap: usize) {
        let gone = self.wanted.clone();
        if !self.compare_page_from(gap) {
            self.compare_keep_other();
        }
        // Nothing of the file that left may stay on screen.
        if self.drawn == gone {
            self.drawn = None;
        }
    }

    /// Ends the comparison with the standing picture in the single viewer, as it stood.
    fn compare_keep_other(&mut self) {
        let Some(compare) = self.compare.as_ref() else {
            return;
        };
        let other = compare.other.clone();
        self.view = compare.other_view;
        self.files.stamp = compare.other_stamp.map(|s| (other.clone(), s));
        self.index = self.folder.as_ref().and_then(|f| f.index_of(&other));
        self.hidden = None;
        self.drawn = self.cache.contains(&other).then(|| other.clone());
        if self.drawn.is_none() {
            self.loader.request(other.clone());
        }
        self.wanted = Some(other);
        self.leave_compare();
    }

    /// The folder was listed again. A standing picture that is gone ends the comparison.
    pub(in crate::app) fn compare_folder_changed(&mut self) {
        let (Some(compare), Some(folder)) = (self.compare.as_ref(), self.folder.as_ref()) else {
            return;
        };
        if !folder.all().contains(&compare.other) && !compare.other.exists() {
            let gone = compare.other.clone();
            self.cache.remove(&gone);
            self.leave_compare();
        }
    }

    /// Files got new names (`old -> new`, names may swap): the standing side follows. The
    /// wanted and drawn paths were already renamed by the caller.
    pub(in crate::app) fn compare_renamed(&mut self, map: &HashMap<PathBuf, PathBuf>) {
        let Some(compare) = self.compare.as_mut() else {
            return;
        };
        let go = |p: &mut PathBuf| {
            if let Some(new) = map.get(p) {
                p.clone_from(new);
            }
        };
        go(&mut compare.other);
        go(&mut compare.last_good);
        compare.outside.iter_mut().for_each(go);
        compare.failed = compare
            .failed
            .iter()
            .map(|p| map.get(p).unwrap_or(p).clone())
            .collect();
        if let Origin::Grid(selection) = &mut compare.origin {
            selection.anchor.iter_mut().for_each(go);
            selection.items = selection
                .items
                .iter()
                .map(|p| map.get(p).unwrap_or(p).clone())
                .collect();
        }
        compare.asked.clear();
        self.pair_loader(self.wanted.clone());
    }

    /// True while the active picture is one that was switched to although the filter does
    /// not show it.
    pub(in crate::app) fn compare_stays_outside(&mut self) -> bool {
        let Some(compare) = self.compare.as_ref() else {
            return false;
        };
        let Some(wanted) = self.wanted.as_deref() else {
            return false;
        };
        if compare.outside.as_deref() != Some(wanted) {
            return false;
        }
        self.index = self.folder.as_ref().and_then(|f| f.index_of(wanted));
        true
    }

    /// The watched folder changed: decodes the standing picture again if its file did.
    pub(in crate::app) fn reload_companion_if_changed(&mut self) {
        let Some(other) = self.companion().cloned() else {
            return;
        };
        // Our own mark write may still be on its way, or just done.
        self.adopt_own_write(&other);
        if self.marks.writing(&other) {
            return;
        }
        let Some(new) = stamp(&other) else {
            return;
        };
        let Some(compare) = self.compare.as_mut() else {
            return;
        };
        if compare.other_stamp.is_some_and(|old| old != new) {
            log::info!("changed on disk, reloading: {}", other.display());
            compare.other_stamp = Some(new);
            self.files.forget_turn_if_changed(&other);
            self.loader.request(other);
        }
    }

    /// Undo while comparing: a renamed picture of the pair gets its name back where it is;
    /// a file that comes back is shown on the active side, as the single viewer opens it.
    pub(in crate::app) fn compare_after_undo(&mut self, undo: &Undo, path: PathBuf) {
        let visible =
            |app: &Self, p: &PathBuf| app.wanted.as_ref() == Some(p) || app.companion() == Some(p);
        if let Undo::Moved { from, to } = undo
            && visible(self, to)
        {
            self.renamed_many(&[(to.clone(), from.clone())]);
            return;
        }
        // Files of the pair changed in place: decoded again, the old pixels stay meanwhile.
        for changed in undo.paths().iter().filter(|p| visible(self, p)) {
            self.loader.request(changed.clone());
        }
        let folder = self.wanted.as_deref().and_then(Path::parent);
        if visible(self, &path) || self.search.is_some() {
            self.rescan();
        } else if folder == path.parent() && self.can_compare(&path) && path.exists() {
            let index = self.folder.as_ref().and_then(|f| f.index_of(&path));
            self.compare_show(index, path, 1);
            self.rescan();
        } else {
            self.open(path);
        }
    }
}
