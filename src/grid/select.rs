//! Selection logic of the grid, as pure functions over the folder's path list.
//!
//! The selection holds paths (not positions), so it survives the folder being listed again.
//! The anchor is the fixed end of a range (⇧-click, ⇧+arrows); the focus is the moving end.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use super::layout::{self, GAP};

/// Modifier keys of a click.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Mods {
    /// ⌘ (Ctrl): toggle / add.
    pub command: bool,
    /// ⇧: range.
    pub shift: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Selection {
    pub items: HashSet<PathBuf>,
    /// Where a range starts.
    pub anchor: Option<PathBuf>,
}

fn anchor_index(anchor: &Option<PathBuf>, paths: &[PathBuf]) -> Option<usize> {
    let a = anchor.as_deref()?;
    paths.iter().position(|p| p == a)
}

fn range(a: usize, b: usize, paths: &[PathBuf]) -> impl Iterator<Item = &PathBuf> {
    paths[a.min(b)..=a.max(b)].iter()
}

impl Selection {
    #[allow(dead_code)]
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn contains(&self, path: &Path) -> bool {
        self.items.contains(path)
    }

    pub fn clear(&mut self) {
        self.items.clear();
    }

    /// A click on tile `i` (the focus before the click is `focus`).
    pub fn click(&mut self, paths: &[PathBuf], i: usize, focus: usize, mods: Mods) {
        let Some(path) = paths.get(i) else { return };
        if mods.shift {
            let from = anchor_index(&self.anchor, paths)
                .or_else(|| (focus < paths.len()).then_some(focus))
                .unwrap_or(i);
            if self.anchor.is_none() {
                self.anchor = paths.get(from).cloned();
            }
            if !mods.command {
                self.items.clear();
            }
            self.items.extend(range(from, i, paths).cloned());
        } else if mods.command {
            if !self.items.remove(path) {
                self.items.insert(path.clone());
            }
            self.anchor = Some(path.clone());
        } else {
            self.items.clear();
            self.items.insert(path.clone());
            self.anchor = Some(path.clone());
        }
    }

    /// ⇧+arrow: the focus moved from `from` to `to`; the selection is the range from the
    /// anchor (the old focus if there is none) to the new focus.
    pub fn extend(&mut self, paths: &[PathBuf], from: usize, to: usize) {
        let a = anchor_index(&self.anchor, paths).unwrap_or(from);
        if a >= paths.len() || to >= paths.len() {
            return;
        }
        self.anchor = paths.get(a).cloned();
        self.items.clear();
        self.items.extend(range(a, to, paths).cloned());
    }

    pub fn select_all(&mut self, paths: &[PathBuf]) {
        self.items = paths.iter().cloned().collect();
    }

    /// Rubber band: the tiles at `hits` (positions) are selected; with `base` (the selection
    /// when the drag started, ⌘ held) they are added to it.
    pub fn rubber(&mut self, paths: &[PathBuf], hits: &[usize], base: Option<&HashSet<PathBuf>>) {
        self.items = base.cloned().unwrap_or_default();
        self.items
            .extend(hits.iter().filter_map(|&i| paths.get(i).cloned()));
    }

    /// Drops what is not in `paths` any more (after the folder was listed again).
    pub fn retain_listed(&mut self, paths: &[PathBuf]) {
        let listed: HashSet<&PathBuf> = paths.iter().collect();
        self.items.retain(|p| listed.contains(p));
        if self.anchor.as_ref().is_some_and(|a| !listed.contains(a)) {
            self.anchor = None;
        }
    }

    /// The selected files in folder order.
    pub fn in_order(&self, paths: &[PathBuf]) -> Vec<PathBuf> {
        paths
            .iter()
            .filter(|p| self.items.contains(*p))
            .cloned()
            .collect()
    }
}

/// The tile (position) under `pos` (relative to the content), if the point is on a tile or
/// its name; None on the gaps and past the last item.
pub fn tile_at(pos: [f32; 2], cols: usize, cell: [f32; 2], len: usize) -> Option<usize> {
    if pos[0] < 0.0 || pos[1] < 0.0 {
        return None;
    }
    let (col, row) = ((pos[0] / cell[0]) as usize, (pos[1] / cell[1]) as usize);
    if col >= cols {
        return None;
    }
    let i = row * cols + col;
    if i >= len {
        return None;
    }
    // inside the cell, but not in the outer gap
    let (x, y) = (pos[0] - col as f32 * cell[0], pos[1] - row as f32 * cell[1]);
    let pad = GAP / 2.0;
    (x >= pad && x <= cell[0] - pad && y >= pad && y <= cell[1] - pad).then_some(i)
}

/// The tiles touched by the rubber band `a`..`b` (two corners, relative to the content).
/// A tile counts when the band overlaps its picture and name area.
pub fn rubber_hits(
    a: [f32; 2],
    b: [f32; 2],
    cols: usize,
    cell: [f32; 2],
    len: usize,
) -> Vec<usize> {
    let (x0, x1) = (a[0].min(b[0]), a[0].max(b[0]));
    let (y0, y1) = (a[1].min(b[1]), a[1].max(b[1]));
    let pad = GAP / 2.0;
    let rows = layout::rows(len, cols);
    let first_row = (y0.max(0.0) / cell[1]) as usize;
    let last_row = ((y1.max(0.0) / cell[1]) as usize).min(rows.saturating_sub(1));
    let first_col = (x0.max(0.0) / cell[0]) as usize;
    let last_col = ((x1.max(0.0) / cell[0]) as usize).min(cols - 1);
    let mut hits = Vec::new();
    for row in first_row..=last_row {
        for col in first_col..=last_col {
            let i = row * cols + col;
            if i >= len {
                continue;
            }
            let (cx0, cy0) = (col as f32 * cell[0] + pad, row as f32 * cell[1] + pad);
            let (cx1, cy1) = (cx0 + cell[0] - 2.0 * pad, cy0 + cell[1] - 2.0 * pad);
            if x1 >= cx0 && x0 <= cx1 && y1 >= cy0 && y0 <= cy1 {
                hits.push(i);
            }
        }
    }
    hits
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(n: usize) -> Vec<PathBuf> {
        (0..n).map(|i| PathBuf::from(format!("f{i}"))).collect()
    }

    fn names(s: &Selection, p: &[PathBuf]) -> Vec<usize> {
        let mut v: Vec<usize> = p
            .iter()
            .enumerate()
            .filter(|(_, x)| s.contains(x))
            .map(|(i, _)| i)
            .collect();
        v.sort();
        v
    }

    const PLAIN: Mods = Mods {
        command: false,
        shift: false,
    };
    const CMD: Mods = Mods {
        command: true,
        shift: false,
    };
    const SHIFT: Mods = Mods {
        command: false,
        shift: true,
    };

    #[test]
    fn click_selects_only_that_tile_command_toggles_shift_makes_a_range() {
        let p = paths(10);
        let mut s = Selection::default();
        s.click(&p, 3, 0, PLAIN);
        assert_eq!(names(&s, &p), vec![3]);
        s.click(&p, 5, 3, CMD);
        assert_eq!(names(&s, &p), vec![3, 5]);
        s.click(&p, 3, 5, CMD);
        assert_eq!(names(&s, &p), vec![5], "toggled off");
        s.click(&p, 8, 5, SHIFT);
        assert_eq!(
            names(&s, &p),
            vec![3, 4, 5, 6, 7, 8],
            "anchor = last click (3)"
        );
        s.click(&p, 1, 8, SHIFT);
        assert_eq!(names(&s, &p), vec![1, 2, 3], "anchor stays, range turns");
        s.click(&p, 9, 2, PLAIN);
        assert_eq!(names(&s, &p), vec![9]);
    }

    #[test]
    fn shift_click_without_anchor_starts_at_the_focus() {
        let p = paths(6);
        let mut s = Selection::default();
        s.click(&p, 4, 1, SHIFT);
        assert_eq!(names(&s, &p), vec![1, 2, 3, 4]);
    }

    #[test]
    fn shift_arrows_extend_and_shrink_from_the_anchor() {
        let p = paths(10);
        let mut s = Selection::default();
        s.extend(&p, 4, 5);
        assert_eq!(names(&s, &p), vec![4, 5]);
        s.extend(&p, 5, 6);
        assert_eq!(names(&s, &p), vec![4, 5, 6]);
        s.extend(&p, 6, 5);
        assert_eq!(names(&s, &p), vec![4, 5]);
        s.extend(&p, 5, 2);
        assert_eq!(names(&s, &p), vec![2, 3, 4]);
    }

    #[test]
    fn select_all_and_survive_relisting() {
        let p = paths(5);
        let mut s = Selection::default();
        s.select_all(&p);
        assert_eq!(s.len(), 5);
        s.clear();
        s.click(&p, 1, 0, PLAIN);
        s.click(&p, 3, 1, CMD);
        // the folder is listed again: f1 is gone, a new file appeared, order changed
        let mut again = paths(5);
        again.remove(1);
        again.insert(0, PathBuf::from("new"));
        assert!(s.contains(Path::new("f3")), "paths, not positions");
        s.retain_listed(&again);
        assert_eq!(s.in_order(&again), vec![PathBuf::from("f3")]);
        assert_eq!(s.anchor.as_deref(), Some(Path::new("f3")));
        again.retain(|x| x != Path::new("f3"));
        s.retain_listed(&again);
        assert!(s.is_empty() && s.anchor.is_none());
    }

    #[test]
    fn rubber_band_hits_and_additive_base() {
        // 4 columns, cells 100 x 100, 10 items (rows: 0-3, 4-7, 8-9)
        let cell = [100.0, 100.0];
        // a band over the middle of tiles 1, 2, 5, 6
        let hits = rubber_hits([120.0, 20.0], [280.0, 150.0], 4, cell, 10);
        assert_eq!(hits, vec![1, 2, 5, 6]);
        // a tiny band exactly in the gap between two cells touches nothing
        assert!(rubber_hits([98.0, 50.0], [102.0, 52.0], 4, cell, 10).is_empty());
        // past the last item: no phantom tiles
        assert_eq!(
            rubber_hits([0.0, 210.0], [399.0, 290.0], 4, cell, 10),
            vec![8, 9]
        );
        let p = paths(10);
        let mut s = Selection::default();
        s.click(&p, 0, 0, PLAIN);
        let base = s.items.clone();
        s.rubber(&p, &hits, Some(&base));
        assert_eq!(names(&s, &p), vec![0, 1, 2, 5, 6]);
        s.rubber(&p, &hits, None);
        assert_eq!(names(&s, &p), vec![1, 2, 5, 6]);
    }

    #[test]
    fn tile_at_finds_tiles_not_gaps() {
        let cell = [100.0, 100.0];
        assert_eq!(tile_at([50.0, 50.0], 4, cell, 10), Some(0));
        assert_eq!(tile_at([250.0, 150.0], 4, cell, 10), Some(6));
        assert_eq!(
            tile_at([101.0, 50.0], 4, cell, 10),
            None,
            "gap between cells"
        );
        assert_eq!(
            tile_at([250.0, 250.0], 4, cell, 10),
            None,
            "past the last item"
        );
        assert_eq!(tile_at([450.0, 50.0], 4, cell, 10), None);
        assert_eq!(tile_at([-5.0, 50.0], 4, cell, 10), None);
    }
}
