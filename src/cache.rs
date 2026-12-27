//! Images already on the GPU, by path, with a memory budget (least recently used goes first).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::viewer::ShownImage;

/// A cached result: the uploaded image or the error code of a file that failed.
pub enum Entry {
    Image(ShownImage),
    Failed(&'static str),
}

impl Entry {
    fn bytes(&self) -> usize {
        match self {
            Entry::Image(img) => img.memory_bytes(),
            Entry::Failed(_) => 0,
        }
    }
}

pub struct Cache {
    entries: HashMap<PathBuf, (Entry, u64)>,
    budget: usize,
    used: usize,
    clock: u64,
}

impl Cache {
    pub fn new(budget_bytes: usize) -> Self {
        Self {
            entries: HashMap::new(),
            budget: budget_bytes,
            used: 0,
            clock: 0,
        }
    }

    pub fn get(&mut self, path: &Path) -> Option<&Entry> {
        self.clock += 1;
        let clock = self.clock;
        self.entries.get_mut(path).map(|(entry, used)| {
            *used = clock;
            &*entry
        })
    }

    /// Looks up without changing the "recently used" order.
    pub fn peek(&self, path: &Path) -> Option<&Entry> {
        self.entries.get(path).map(|(e, _)| e)
    }

    pub fn get_mut(&mut self, path: &Path) -> Option<&mut Entry> {
        self.entries.get_mut(path).map(|(e, _)| e)
    }

    /// Takes `path` out of the cache (to change it and insert it again).
    pub fn remove(&mut self, path: &Path) -> Option<Entry> {
        let (entry, _) = self.entries.remove(path)?;
        self.used -= entry.bytes();
        Some(entry)
    }

    pub fn contains(&self, path: &Path) -> bool {
        self.entries.contains_key(path)
    }

    /// Adds or replaces `path`, then frees the least recently used entries over the budget.
    /// `keep` is never evicted (the image on screen and its neighbours).
    pub fn insert(&mut self, path: PathBuf, entry: Entry, keep: &[PathBuf]) {
        self.clock += 1;
        if let Some((old, _)) = self.entries.remove(&path) {
            self.used -= old.bytes();
        }
        self.used += entry.bytes();
        self.entries.insert(path, (entry, self.clock));
        while self.used > self.budget {
            let victim = self
                .entries
                .iter()
                .filter(|(p, _)| !keep.contains(p))
                .min_by_key(|(_, (_, used))| *used)
                .map(|(p, _)| p.clone());
            let Some(victim) = victim else { break };
            if let Some((old, _)) = self.entries.remove(&victim) {
                self.used -= old.bytes();
                log::debug!("cache evict {}", victim.display());
            }
        }
    }

    /// The texture memory of everything cached.
    pub fn used_bytes(&self) -> usize {
        self.used
    }

    /// Changes the memory budget (takes effect at the next insert).
    pub fn set_budget(&mut self, bytes: usize) {
        self.budget = bytes;
    }
}

#[cfg(test)]
mod tests {
    use eframe::egui::{self, Color32, ColorImage};

    use super::*;
    use crate::decode::Orientation;
    use crate::loader::Prepared;
    use crate::viewer::tiles;

    fn image(ctx: &egui::Context, side: usize) -> Entry {
        let size = [side, side];
        let pixels = ColorImage::filled(size, Color32::BLACK);
        Entry::Image(ShownImage::upload(
            ctx,
            Path::new("a.png"),
            Prepared {
                tiles: tiles::split(pixels, tiles::MAX_TILE_SIDE),
                original_size: size,
                texture_width: side,
                orientation: Orientation::Normal,
                format: "PNG",
                has_alpha: false,
                file_size: 1,
                refinable: false,
                may_animate: false,
            },
        ))
    }

    #[test]
    fn protecting_only_the_shown_picture_lets_the_neighbours_go() {
        let ctx = egui::Context::default();
        let [shown, before, after] = ["shown", "before", "after"].map(PathBuf::from);
        let all = [shown.clone(), before.clone(), after.clone()];
        let small = image(&ctx, 16).bytes();
        let mut cache = Cache::new(small * 3);
        for path in &all {
            cache.insert(path.clone(), image(&ctx, 16), &all);
        }
        // A larger picture replaces the shown one: with the neighbours kept, nothing goes.
        cache.insert(shown.clone(), image(&ctx, 24), &all);
        assert!(all.iter().all(|p| cache.contains(p)));
        cache.insert(shown.clone(), image(&ctx, 24), std::slice::from_ref(&shown));
        assert!(cache.contains(&shown));
        assert!(!cache.contains(&before));
    }
}
