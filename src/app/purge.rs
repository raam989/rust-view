//! "Move pictures marked for the Trash": waits for the folder's marks, asks, and starts
//! the batch. The rules are in `files::purge`.

use std::time::Duration;

use eframe::egui;

use super::RustViewApp;
use super::grid_ops::{Done, Kind};
use crate::files::purge::{self, Bin, Counted, ListId, Step};
use crate::i18n::t;
use crate::ui::dialogs::{self, Answer};
use crate::ui::toast::Toast;

/// The open question, from the menu item until it is answered.
pub(super) struct Purge {
    list: ListId,
    bin: Bin,
    /// None while the marks are still being read.
    counted: Option<Vec<Counted>>,
}

impl RustViewApp {
    /// Whether the menu item is enabled: a list is open and nothing else is going on.
    pub(super) fn can_trash_rejected(&self) -> bool {
        self.folder.as_ref().is_some_and(|f| !f.all().is_empty())
            && !self.editing()
            && !self.modal_busy()
    }

    /// The menu item. Marks still being written go to disk first.
    pub(super) fn trash_rejected_action(&mut self, bin: Bin) {
        if !self.can_trash_rejected() {
            return;
        }
        self.after_marks(true, move |app| {
            let Some(folder) = &app.folder else {
                return;
            };
            app.files.purge = Some(Purge {
                list: ListId::of(folder),
                bin,
                counted: None,
            });
        });
    }

    /// Once per frame while the question is open.
    pub(super) fn purge_ui(&mut self, ctx: &egui::Context) {
        let Some(purge) = self.files.purge.as_mut() else {
            return;
        };
        let folder = self.folder.as_ref();
        let all_known = folder.is_some_and(|f| self.marks.all_known(f));
        match purge::step(&purge.list, folder, all_known) {
            Step::GiveUp => {
                self.files.purge = None;
                self.toast(Toast::info(t("marks.purge_changed")));
                return;
            }
            Step::Wait if purge.counted.is_none() => {
                ctx.request_repaint_after(Duration::from_millis(50));
            }
            // Once counted, the list stays as the question shows it.
            Step::Wait => {}
            Step::Count if purge.counted.is_none() => {
                let all = folder.map_or(&[][..], |f| f.all());
                let counted = purge::rejected(all, |p| self.marks.known(p));
                log::info!("trash rejected: {} counted", counted.len());
                if counted.is_empty() {
                    self.files.purge = None;
                    self.toast(Toast::info(t("marks.purge_none")));
                    return;
                }
                purge.counted = Some(counted);
            }
            Step::Count => {}
        }
        let count = purge.counted.as_ref().map(Vec::len);
        match dialogs::trash_rejected(ctx, &self.theme.palette, count) {
            Answer::Open => {}
            Answer::Cancel => self.files.purge = None,
            Answer::Done(()) => self.start_purge(),
        }
    }

    fn start_purge(&mut self) {
        let Some(Purge {
            bin,
            counted: Some(files),
            ..
        }) = self.files.purge.take()
        else {
            return;
        };
        let total = files.len();
        self.spawn_work(Kind::TrashRejected, total, move |p| {
            Done::Files(purge::run(&files, bin.trash_fn(), p))
        });
    }

    /// `trash-rejected:DIR` opens the question with the folder DIR standing in for the
    /// Trash; `trash-rejected-ok` confirms it, and only such a one.
    #[cfg(feature = "dev-tools")]
    pub(super) fn dev_purge(&mut self, name: &str) -> bool {
        if let Some(dir) = name.strip_prefix("trash-rejected:") {
            self.trash_rejected_action(Bin::Folder(dir.into()));
            return true;
        }
        if name != "trash-rejected-ok" {
            return false;
        }
        match &self.files.purge {
            Some(Purge {
                bin: Bin::Folder(_),
                counted: Some(_),
                ..
            }) => self.start_purge(),
            _ => log::warn!("--action {name}: no question with a stand-in folder is open"),
        }
        true
    }
}
