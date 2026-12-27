//! Opening a folder: whether a path is one, and its listing, are found out on a thread,
//! so a drive that does not answer never freezes the window.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use eframe::egui;

use super::RustViewApp;
use crate::folder::{Folder, Order};
use crate::i18n::{t, t_args};
use crate::ui::toast::Toast;

/// A listing shorter than this shows no message.
const QUIET: Duration = Duration::from_millis(200);

/// What a path turned out to be.
enum Listed {
    /// Not a folder: opened as a file.
    File,
    Folder(Folder),
    Empty,
    Gone,
    Denied,
    Package,
}

/// A path being looked at in the background. Dropping it gives the listing up: its
/// answer then has nobody to go to.
pub(super) struct Opening {
    path: PathBuf,
    order: Order,
    rx: Receiver<Listed>,
    since: Instant,
}

impl Opening {
    pub(super) fn start(path: PathBuf, order: Order) -> Self {
        let (tx, rx) = channel();
        let path = std::path::absolute(&path).unwrap_or(path);
        let asked = path.clone();
        std::thread::spawn(move || {
            let _ = tx.send(look(&asked, order));
            crate::wake::wake();
        });
        Self {
            path,
            order,
            rx,
            since: Instant::now(),
        }
    }
}

fn look(path: &Path, order: Order) -> Listed {
    let failed = |e: std::io::Error| {
        log::warn!("cannot open {}: {e}", path.display());
        if e.kind() == std::io::ErrorKind::PermissionDenied {
            Listed::Denied
        } else {
            Listed::Gone
        }
    };
    match std::fs::metadata(path) {
        Err(e) => failed(e),
        Ok(meta) if !meta.is_dir() => Listed::File,
        Ok(_) if crate::platform::is_package(path) => Listed::Package,
        Ok(_) => match Folder::scan(path, order) {
            Ok(folder) if folder.len() == 0 => Listed::Empty,
            Ok(folder) => {
                log::info!("folder {}: {} files", path.display(), folder.len());
                Listed::Folder(folder)
            }
            Err(e) => failed(e),
        },
    }
}

impl RustViewApp {
    /// "Open folder…": the system dialog (blocks until closed), with the guards of ⌘O.
    pub(super) fn open_folder_dialog(&mut self) {
        if self.editing() || self.modal_busy() {
            return;
        }
        #[cfg(test)]
        {
            self.dialog_asks += 1;
            return;
        }
        #[cfg_attr(test, allow(unreachable_code))]
        let mut dialog = rfd::FileDialog::new().set_title(t("open_folder.title"));
        if let Some(dir) = self.current_folder().filter(|d| d.is_dir()) {
            dialog = dialog.set_directory(dir);
        }
        let picked = dialog.pick_folder();
        crate::platform::take_file_menu_command();
        if let Some(path) = picked {
            self.open_new_folder(path);
        }
    }

    /// Opens what is known to be a folder, whatever its name looks like ("trip.jpg").
    pub(super) fn open_new_folder(&mut self, dir: PathBuf) {
        log::info!("open folder: {}", dir.display());
        self.keep_zoom.restart();
        self.opening = Some(Opening::start(dir, self.order()));
    }

    /// Esc: gives up the listing. False if there is none.
    pub(super) fn cancel_opening(&mut self) -> bool {
        self.opening.take().is_some()
    }

    /// Per frame: takes the answer about the path being opened.
    pub(super) fn poll_opening(&mut self) {
        // Not under a window or a running job that is about the pictures on screen.
        if self.files.dialog_open()
            || self.edit.dialog_open()
            || self.grid_op.is_some()
            || self.edit.save_running()
            || self.marks.holding()
        {
            return;
        }
        let Some(listed) = self.opening.as_ref().and_then(|o| o.rx.try_recv().ok()) else {
            return;
        };
        let Some(Opening {
            path, order, since, ..
        }) = self.opening.take()
        else {
            return;
        };
        if matches!(listed, Listed::Folder(_)) && order != self.order() {
            // The sorting was changed meanwhile: listed again.
            let again = Opening::start(path, self.order());
            self.opening = Some(Opening { since, ..again });
            return;
        }
        let error = match listed {
            Listed::File => {
                self.recent.opened_file(&path);
                self.open_file(path);
                return;
            }
            Listed::Folder(folder) => {
                self.recent.opened_folder(&path);
                self.show_opened_folder(folder);
                return;
            }
            Listed::Empty => "open_folder.empty",
            Listed::Gone => "open_folder.gone",
            Listed::Denied => "open_folder.denied",
            Listed::Package => "open_folder.package",
        };
        let name = path
            .file_name()
            .map_or_else(|| path.to_string_lossy(), |n| n.to_string_lossy());
        self.toast(Toast::error(t_args(error, &[("name", &name)])));
    }

    /// The listed folder replaces what was there, in the grid with its first file.
    fn show_opened_folder(&mut self, folder: Folder) {
        let Some(first) = folder.get(0).cloned() else {
            return;
        };
        if self.editing() {
            // Changes made while the listing ran are not thrown away.
            if self.edit.dirty() {
                log::info!("folder not opened: unsaved changes");
                return;
            }
            self.edit.editor = None;
        }
        self.leave_compare();
        self.slideshow_folder_changed();
        if self.grid.take().is_some()
            && let Some(pool) = &self.thumbs
        {
            pool.set_wanted(Vec::new());
        }
        self.search = None;
        self.hidden = None;
        self.grid_seek = None;
        self.grid_came_from = None;
        self.folder_rx = None;
        self.folder = Some(folder);
        self.index = Some(0);
        self.drawn = None;
        self.direction = 1;
        self.keep_zoom.restart();
        if crate::media::is_playable(&first) {
            self.video.stop();
            self.media_file_size = None;
            self.files.remember(&first);
            self.wanted = Some(first.clone());
        } else {
            self.show(first.clone());
        }
        self.ensure_watch();
        if self.ensure_thumbs() {
            self.grid = Some(crate::grid::GridState::new(
                Some(first),
                self.settings.grid_tile,
            ));
        } else if crate::media::is_playable(&first) {
            self.show(first);
        }
    }

    /// The short message while a listing takes its time.
    pub(super) fn opening_message(&self, ctx: &egui::Context) {
        let Some(opening) = &self.opening else {
            return;
        };
        let left = QUIET.saturating_sub(opening.since.elapsed());
        if !left.is_zero() {
            ctx.request_repaint_after(left);
            return;
        }
        egui::Area::new(egui::Id::unique("opening"))
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 48.0))
            .interactable(false)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.add(egui::Label::new(t("open_folder.listing")).extend());
                });
            });
    }
}
