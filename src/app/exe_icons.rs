//! "Extract all icons…" for a shown EXE / DLL / ICL file.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};

use eframe::egui;

use super::RustViewApp;
use crate::decode::exe_icons::{self, ExeError};
use crate::i18n::{t, t_count};
use crate::ui::toast::Toast;

/// The background job: reads the file and writes the icons.
pub(super) struct Job {
    rx: Receiver<Result<Vec<PathBuf>, ExeError>>,
}

impl RustViewApp {
    /// Menu: asks for a folder, then saves `NAME_01.ico` + `NAME_01.png` for every icon.
    pub(super) fn extract_icons_action(&mut self, ctx: &egui::Context) {
        let Some(path) = self.wanted.clone().filter(|p| exe_icons::is_exe_path(p)) else {
            return;
        };
        if self.icons_job.is_some() || self.files.dialog_open() {
            return;
        }
        let Some(dir) = self.pick_folder(&path) else {
            return;
        };
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(exe_icons::extract_file(&path, &dir));
            ctx.request_repaint();
        });
        self.icons_job = Some(Job { rx });
    }

    pub(super) fn poll_icons_job(&mut self) {
        let Some(job) = &self.icons_job else { return };
        let Ok(result) = job.rx.try_recv() else {
            return;
        };
        self.icons_job = None;
        match result {
            Ok(files) => {
                let first = files.first().cloned();
                self.toast(
                    Toast::info(t_count("exe_icons.done", files.len(), &[])).with_reveal(first),
                );
            }
            Err(ExeError::NoIcons) => self.toast(Toast::error(t("exe_icons.none"))),
            Err(e) => {
                log::warn!("extracting icons failed: {e:?}");
                self.toast(Toast::error(t("exe_icons.failed")));
            }
        }
    }
}
