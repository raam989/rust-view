//! The info panel (I) in the app: the right side panel, and the background reading of the
//! metadata of the file that is shown (viewer) or focused (grid).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::SystemTime;

use eframe::egui;

use super::RustViewApp;
use crate::meta::{self, Info};
use crate::ui::info_panel::{self, Event};

/// A file and its modification time: a changed file gets a new key and is read again.
type Key = (PathBuf, Option<SystemTime>);

/// Cached infos kept at most (a small number, they are tiny).
const CACHE_MAX: usize = 200;

pub struct InfoPanel {
    /// Requests to the reading thread (started when the panel is first shown).
    worker: Option<Sender<Key>>,
    reply_tx: Sender<(Key, Info)>,
    reply_rx: Receiver<(Key, Info)>,
    cache: HashMap<Key, Arc<Info>>,
    /// The file we want the info of.
    requested: Option<Key>,
    /// What the panel shows. While a new file is being read, the old info stays.
    shown: Option<Arc<Info>>,
    target: Option<PathBuf>,
    /// Look at the file again (it may have changed on disk).
    recheck: bool,
}

impl Default for InfoPanel {
    fn default() -> Self {
        let (reply_tx, reply_rx) = channel();
        Self {
            worker: None,
            reply_tx,
            reply_rx,
            cache: HashMap::new(),
            requested: None,
            shown: None,
            target: None,
            recheck: false,
        }
    }
}

impl InfoPanel {
    /// The file may have changed: read its info again when it is next shown.
    pub fn recheck(&mut self) {
        self.recheck = true;
    }

    /// `path` was rewritten with its date kept: what is cached about it is old.
    pub fn forget(&mut self, path: &Path) {
        self.cache.retain(|(p, _), _| p != path);
        if self.requested.as_ref().is_some_and(|(p, _)| p == path) {
            self.requested = None;
            self.recheck = true;
        }
    }

    /// Takes finished readings and asks for `target`. Cheap when nothing changed.
    fn update(&mut self, target: Option<&Path>) {
        while let Ok((key, info)) = self.reply_rx.try_recv() {
            if self.cache.len() >= CACHE_MAX {
                self.cache.clear();
            }
            let info = Arc::new(info);
            if self.requested.as_ref() == Some(&key) {
                self.shown = Some(Arc::clone(&info));
            }
            self.cache.insert(key, info);
        }
        if self.target.as_deref() == target && !self.recheck {
            return;
        }
        self.target = target.map(Path::to_path_buf);
        self.recheck = false;
        let Some(path) = target else {
            self.requested = None;
            self.shown = None;
            return;
        };
        let mtime = std::fs::metadata(path).and_then(|m| m.modified()).ok();
        let key = (path.to_path_buf(), mtime);
        if self.requested.as_ref() == Some(&key) {
            return;
        }
        self.requested = Some(key.clone());
        if let Some(info) = self.cache.get(&key) {
            self.shown = Some(Arc::clone(info));
            return;
        }
        self.ask(key);
    }

    fn ask(&mut self, key: Key) {
        let tx = self.worker.get_or_insert_with(|| {
            let (tx, rx) = channel::<Key>();
            let back = self.reply_tx.clone();
            std::thread::spawn(move || {
                while let Ok(mut key) = rx.recv() {
                    while let Ok(newer) = rx.try_recv() {
                        key = newer;
                    }
                    let info = meta::read(&key.0);
                    if back.send((key, info)).is_err() {
                        break;
                    }
                    crate::wake::wake();
                }
            });
            tx
        });
        let _ = tx.send(key);
    }
}

impl RustViewApp {
    /// I: the panel on / off (saved).
    pub(super) fn toggle_info(&mut self) {
        self.settings.info_panel = !self.settings.info_panel;
        self.settings.save();
    }

    /// True if the panel is on screen (not in the editor).
    pub(super) fn info_visible(&self) -> bool {
        self.settings.info_panel && !self.editing()
    }

    /// Shows the panel at the right edge. Call before laying out the rest of the window.
    pub(super) fn info_panel_ui(&mut self, ui: &mut egui::Ui) {
        if !self.info_visible() {
            return;
        }
        let target = match &self.grid {
            Some(g) => g.focused_path(self.folder.as_ref()),
            None => self.wanted.clone(),
        };
        self.meta_panel.update(target.as_deref());
        let palette = self.theme.palette;
        let frame = egui::Frame::new()
            .fill(palette.panel)
            .inner_margin(egui::Margin::same(12));
        let shown = self.meta_panel.shown.clone();
        // The panel may still show the file before: its mark only with its own data.
        let mark = target
            .as_deref()
            .filter(|p| {
                shown
                    .as_ref()
                    .is_some_and(|i| i.file.name == crate::files::name_of(p))
            })
            .and_then(|p| self.marks.mark_of(p));
        let out = egui::Panel::right("info_panel")
            .resizable(true)
            .default_size(self.settings.info_width)
            .size_range(220.0..=600.0)
            .frame(frame)
            .show(ui, |ui| {
                info_panel::show(ui, shown.as_deref(), mark, &palette)
            });
        if let Some(Event::OpenUrl(url)) = out.inner {
            crate::platform::open_external(&url);
        }
        // The width is saved when the border is let go.
        let width = out.response.rect.width();
        if (width - self.settings.info_width).abs() > 0.5 && !ui.input(|i| i.pointer.any_down()) {
            self.settings.info_width = width.clamp(220.0, 600.0);
            self.settings.save();
        }
    }
}
