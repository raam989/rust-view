//! Thumbnails on the GPU: one entry per file, up to two tiers, least recently used first out.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use eframe::egui::{self, TextureHandle, TextureOptions};

use super::generate::Thumb;
use super::layout::{TIERS, tier_index};

/// Memory the thumbnail textures may use (bytes). Visible ones are never evicted.
pub const BUDGET: usize = 256 * 1024 * 1024;

/// Smooth when shrunk (mipmaps), like the viewer's images.
const OPTIONS: TextureOptions = TextureOptions {
    magnification: egui::TextureFilter::Linear,
    minification: egui::TextureFilter::Linear,
    mipmap_mode: Some(egui::TextureFilter::Linear),
    ..TextureOptions::LINEAR
};

pub struct Tex {
    pub handle: TextureHandle,
    pub size: [usize; 2],
    pub has_alpha: bool,
}

#[derive(Default)]
struct Entry {
    tiers: [Option<Tex>; TIERS.len()],
    failed: bool,
    last_used: u64,
}

impl Entry {
    fn bytes(&self) -> usize {
        self.tiers
            .iter()
            .flatten()
            .map(|t| t.size[0] * t.size[1] * 4)
            .sum()
    }
}

/// What the grid can draw for a file right now.
pub enum Lookup<'a> {
    /// The thumbnail at the wanted tier (or, while it loads, at the other one).
    Ready(&'a Tex),
    Failed,
    Missing,
}

pub struct Textures {
    entries: HashMap<PathBuf, Entry>,
    used: usize,
    clock: u64,
    budget: usize,
}

impl Textures {
    pub fn new(budget: usize) -> Self {
        Self {
            entries: HashMap::new(),
            used: 0,
            clock: 1,
            budget,
        }
    }

    /// Starts a new frame (the "recently used" time).
    pub fn next_frame(&mut self) {
        self.clock += 1;
    }

    /// Marks `path` as shown or about to be shown in this frame.
    pub fn touch(&mut self, path: &Path) {
        if let Some(e) = self.entries.get_mut(path) {
            e.last_used = self.clock;
        }
    }

    pub fn lookup(&self, path: &Path, tier: u32) -> Lookup<'_> {
        let Some(e) = self.entries.get(path) else {
            return Lookup::Missing;
        };
        let want = tier_index(tier);
        if let Some(tex) = &e.tiers[want] {
            return Lookup::Ready(tex);
        }
        if e.failed {
            return Lookup::Failed;
        }
        match e.tiers.iter().flatten().next() {
            Some(tex) => Lookup::Ready(tex),
            None => Lookup::Missing,
        }
    }

    /// True if nothing more has to be produced for `path` at `tier`.
    pub fn satisfied(&self, path: &Path, tier: u32) -> bool {
        self.entries
            .get(path)
            .is_some_and(|e| e.failed || e.tiers[tier_index(tier)].is_some())
    }

    /// Uploads a finished thumbnail.
    pub fn insert(&mut self, ctx: &egui::Context, path: &Path, tier: u32, thumb: Thumb) {
        let size = thumb.image.resolution();
        let handle = ctx.load_texture(format!("thumb:{}", path.display()), thumb.image, OPTIONS);
        let tex = Tex {
            handle,
            size,
            has_alpha: thumb.has_alpha,
        };
        let clock = self.clock;
        let e = self.entries.entry(path.to_path_buf()).or_default();
        self.used -= e.bytes();
        e.tiers[tier_index(tier)] = Some(tex);
        e.failed = false;
        e.last_used = clock;
        self.used += e.bytes();
    }

    pub fn insert_failed(&mut self, path: &Path) {
        let clock = self.clock;
        let e = self.entries.entry(path.to_path_buf()).or_default();
        e.failed = true;
        e.last_used = clock;
    }

    /// Forgets `path` (the file changed): it is produced again when shown.
    pub fn remove(&mut self, path: &Path) {
        if let Some(e) = self.entries.remove(path) {
            self.used -= e.bytes();
        }
    }

    /// Frees the least recently used entries while over the budget. What was touched in
    /// this frame stays.
    pub fn evict(&mut self) {
        if self.used <= self.budget {
            return;
        }
        let clock = self.clock;
        let mut old: Vec<(u64, PathBuf)> = self
            .entries
            .iter()
            .filter(|(_, e)| e.last_used != clock)
            .map(|(p, e)| (e.last_used, p.clone()))
            .collect();
        old.sort();
        for (_, path) in old {
            if self.used <= self.budget {
                break;
            }
            self.remove(&path);
        }
    }

    pub fn memory_bytes(&self) -> usize {
        self.used
    }
}
