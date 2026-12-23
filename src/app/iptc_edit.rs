//! "Edit IPTC": opening the dialog and the developer actions. The writing itself is a
//! background batch (`start_iptc` in grid_ops) on `meta::iptc_write`.

use std::path::{Path, PathBuf};

#[cfg(feature = "dev-tools")]
use eframe::egui;

use super::RustViewApp;
#[cfg(feature = "dev-tools")]
use crate::files::batch::IptcJob;
use crate::i18n::t;
use crate::meta::iptc::Iptc;
#[cfg(feature = "dev-tools")]
use crate::meta::iptc_write::{IptcEdit, KeywordMode, parse_keywords};
use crate::ui::iptc_dialog::IptcDialog;
use crate::ui::toast::Toast;

/// By extension only: a quick test to decide whether the window makes sense at all (the
/// batch checks the file's first bytes).
fn looks_like_jpeg(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
        matches!(
            e.to_ascii_lowercase().as_str(),
            "jpg" | "jpeg" | "jpe" | "jfif"
        )
    })
}

impl RustViewApp {
    /// The files the IPTC edit acts on: the grid's selection, else the shown file.
    fn iptc_targets(&self) -> Vec<PathBuf> {
        match &self.grid {
            Some(g) => g.targets(self.folder.as_ref()),
            None => self.wanted.iter().cloned().collect(),
        }
    }

    /// Opens the dialog for `targets` (one file: filled with what the file has).
    pub(super) fn open_iptc_dialog(&mut self, targets: Vec<PathBuf>) {
        if targets.is_empty() || self.grid_op.is_some() {
            return;
        }
        if !targets.iter().any(|p| looks_like_jpeg(p)) {
            self.toast(Toast::info(t("iptc.not_jpeg")));
            return;
        }
        let current = match targets.as_slice() {
            [one] => std::fs::read(one).ok().and_then(|b| Iptc::parse(&b)),
            _ => None,
        };
        self.files.iptc = Some(IptcDialog::new(
            targets,
            current.as_ref(),
            self.settings.iptc_keep_date,
        ));
    }

    /// The menu item on the shown file (or the grid's selection).
    pub(super) fn iptc_action(&mut self) {
        let targets = self.iptc_targets();
        self.open_iptc_dialog(targets);
    }

    /// Developer actions: `iptc-dialog` (opens the window), `iptc-batch-dialog-demo` (the
    /// window for several files, title ticked, keywords "add"), `iptc-demo` (writes fixed
    /// test values at once to the shown image or the selection: copies of images only!).
    #[cfg(feature = "dev-tools")]
    pub(super) fn dev_iptc(&mut self, name: &str, ctx: &egui::Context) -> bool {
        match name {
            "iptc-dialog" => self.iptc_action(),
            "iptc-batch-dialog-demo" => {
                self.iptc_action();
                if let Some(d) = self.files.iptc.as_mut() {
                    d.dev_batch_demo();
                }
            }
            "iptc-demo" => {
                let job = IptcJob {
                    edit: IptcEdit {
                        title: Some("Teszt cím – ő".into()),           // unicode sample
                        caption: Some("Első sor\nMásodik sor".into()), // unicode sample
                        keywords: Some((parse_keywords("alma, körte"), KeywordMode::Replace)), // unicode sample
                        byline: Some("Teszt Elek".into()),
                        copyright: Some("© 2026 Teszt Elek".into()),
                    },
                    keep_date: true,
                };
                let targets = self.iptc_targets();
                self.start_iptc(targets, job);
                ctx.request_repaint();
            }
            _ => return false,
        }
        true
    }
}
