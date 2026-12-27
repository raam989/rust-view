//! A picture pasted from the clipboard: it is edited without having a file. Meanwhile the
//! file shown before stays behind the editor (`wanted`), and nothing may act on it.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use eframe::egui;

use super::RustViewApp;
use super::edit::After;
use crate::editor::Editor;
use crate::editor::save::Format;
use crate::i18n::t;
use crate::platform::ClipboardContent;
use crate::ui::toast::Toast;
use crate::viewer::input::Action;

/// What an action does while the edited picture has no file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum WithoutFile {
    /// It works on the picture or only on the window (or asks before leaving it).
    Run,
    /// The user expects something to happen with the picture: say that it needs a file.
    SaveFirst,
    Ignore,
}

/// The allow list. There is no `_` arm on purpose: a new action has to be decided here.
pub(super) fn without_file(action: Action) -> WithoutFile {
    use WithoutFile::{Ignore, Run, SaveFirst};
    match action {
        Action::Escape
        | Action::ToggleEdit
        // Paging closes the editor, after the question about the unsaved picture.
        | Action::Next
        | Action::Prev
        | Action::First
        | Action::Last
        | Action::Turn(_)
        | Action::Instant(_)
        | Action::EffectTool(_)
        | Action::Undo
        | Action::Redo
        | Action::Confirm
        | Action::Save
        | Action::SaveAs
        | Action::CopyImage
        | Action::Print
        // A new picture replaces this one, after the question about it.
        | Action::PasteClipboard
        | Action::ToggleGuideGrid
        | Action::ToggleFullscreen
        | Action::ToggleAlwaysOnTop => Run,
        Action::Trash
        | Action::Rename
        | Action::CopyToFolder
        | Action::MoveToFolder
        | Action::Reveal
        | Action::CopyPath
        | Action::ExifDate
        | Action::Iptc
        | Action::AutoRotate
        | Action::Batch => SaveFirst,
        Action::TogglePause
        | Action::StepFrame(_)
        | Action::Speed(_)
        | Action::Seek(_)
        | Action::Volume(_)
        | Action::ToggleMute
        | Action::Mark(_)
        | Action::Filter(_)
        | Action::TrashRejected
        | Action::SaveFrame
        | Action::SortBy(_)
        | Action::ToggleDescending
        | Action::Show(_)
        | Action::ToggleGrid
        | Action::ToggleInfo
        | Action::ToggleKeepZoom
        | Action::ToggleCompare
        | Action::CompareSwitch
        | Action::CompareLink
        | Action::Search
        | Action::OpenFile
        | Action::OpenFolder
        | Action::Screenshot
        | Action::ExtractIcons
        | Action::Slideshow
        | Action::SlideshowNow
        | Action::SlideshowPause => Ignore,
    }
}

/// What the Save As dialog starts with.
#[derive(Debug, PartialEq)]
pub(super) struct SaveStart {
    pub file_name: String,
    pub folder: Option<PathBuf>,
    pub format: Format,
}

/// For a file: its name and folder, in its format if that can be written.
pub(super) fn save_start(source: &Path, alpha: bool) -> SaveStart {
    let own = Format::from_path(source);
    let format = own.unwrap_or(if alpha { Format::Png } else { Format::Jpeg });
    let stem = source
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "image".into());
    let ext = match own {
        Some(_) => source
            .extension()
            .map(|e| e.to_string_lossy().into_owned())
            .unwrap_or_default(),
        None => format.extensions()[0].to_owned(),
    };
    SaveStart {
        file_name: format!("{stem}.{ext}"),
        folder: source.parent().map(Path::to_path_buf),
        format,
    }
}

/// For a pasted picture: "`name`.png" in the folder of the file shown behind, if any.
pub(super) fn save_start_pasted(name: &str, shown: Option<&Path>) -> SaveStart {
    SaveStart {
        file_name: format!("{name}.{}", Format::Png.extensions()[0]),
        folder: shown.and_then(Path::parent).map(Path::to_path_buf),
        format: Format::Png,
    }
}

/// What has to be brought up to date after a save.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Refresh {
    /// A remembered on-screen turn of the written file is stale.
    pub forget_turn: bool,
    /// The written file is the one shown: decode it again.
    pub reload_shown: bool,
    /// Another file was written: open it.
    pub open: bool,
}

/// `source`: what was saved (None: a pasted picture); `shown`: the viewer's file.
pub(super) fn after_save(source: Option<&Path>, target: &Path, shown: Option<&Path>) -> Refresh {
    let own_file = source == Some(target);
    Refresh {
        forget_turn: own_file || source.is_none(),
        reload_shown: own_file && shown == Some(target),
        open: !own_file,
    }
}

impl RustViewApp {
    /// The editor holds a pasted picture that has no file yet.
    pub(super) fn editing_pasted(&self) -> bool {
        self.edit
            .editor
            .as_ref()
            .is_some_and(Editor::is_unsaved_new)
    }

    /// ⌘V or the menu item: opens what the clipboard holds. A file opens like a dropped
    /// one, picture data goes to the editor; unsaved work is asked about first.
    pub(super) fn paste_clipboard(&mut self, ctx: &egui::Context) {
        if !crate::platform::clipboard_available() || self.modal_busy() {
            return;
        }
        let typed = self
            .edit
            .editor
            .as_ref()
            .and_then(|e| e.draw.text.as_ref())
            .is_some_and(|draft| !draft.text.is_empty());
        if typed {
            return;
        }
        match self.read_clipboard() {
            ClipboardContent::File(path) => self.open_external(path, ctx),
            ClipboardContent::Image(bytes) => self.open_pasted(bytes, ctx),
            ClipboardContent::Nothing => self.toast(Toast::info(t("clipboard.no_picture"))),
        }
    }

    /// The user's clipboard. A developer run has its own stand-in and never reads it.
    fn read_clipboard(&self) -> ClipboardContent {
        #[cfg(feature = "dev-tools")]
        if let Some(stand_in) = &self.dev.clipboard {
            return stand_in.clone();
        }
        crate::platform::clipboard_content()
    }

    /// Edits the picture in `bytes` (from the clipboard), from any state of the window.
    /// Unsaved work is asked about first. Refused while something else runs.
    pub(super) fn open_pasted(&mut self, bytes: Vec<u8>, ctx: &egui::Context) {
        if self.modal_busy() || self.edit_job_running() {
            self.toast(Toast::info(t("edit.busy_try_again")));
            return;
        }
        let bytes = Arc::new(bytes);
        if self.editing() {
            self.leave_editor(After::Paste(bytes), ctx);
        } else {
            self.start_pasted(bytes, ctx);
        }
    }

    /// Opens the editor on the pasted picture. There must be no unsaved work left.
    pub(super) fn start_pasted(&mut self, bytes: Arc<Vec<u8>>, ctx: &egui::Context) {
        self.opening = None;
        self.close_grid(None);
        self.settings_open = false;
        if self
            .wanted
            .as_deref()
            .is_some_and(crate::media::is_playable)
        {
            self.video.stop();
        }
        self.files.drop_undo_toast();
        let date = crate::capture::stamp(super::exif_date::now_local());
        let budget = self.settings.edit_memory_mb as usize * 1024 * 1024;
        log::info!("editor: pasted picture, {} bytes", bytes.len());
        self.edit.editor = Some(Editor::paste(bytes, date, budget));
        crate::fonts::preload();
        ctx.request_repaint();
    }

    /// The pasted picture is gone: a video or sound behind it plays again (from the start).
    pub(super) fn resume_shown_media(&mut self) {
        if let Some(path) = self.wanted.clone()
            && crate::media::is_playable(&path)
        {
            self.show(path);
        }
    }

    /// Developer actions of pasting, none of which touches the user's clipboard:
    /// `paste-file:FILE` opens the content of FILE as pasted picture data; `clipboard:FILE`
    /// and `clipboard-file:PATH` set what the stand-in clipboard holds; `paste-key` and
    /// `paste-image-key` send the event egui makes of ⌘V.
    #[cfg(feature = "dev-tools")]
    pub(super) fn dev_paste(&mut self, name: &str, ctx: &egui::Context) -> bool {
        let read = |file: &str| {
            std::fs::read(file)
                .map_err(|e| log::warn!("--action {name}: {e}"))
                .ok()
        };
        if let Some(file) = name.strip_prefix("paste-file:") {
            if let Some(bytes) = read(file) {
                self.open_pasted(bytes, ctx);
            }
        } else if let Some(file) = name.strip_prefix("clipboard:") {
            self.dev.clipboard = read(file).map(ClipboardContent::Image);
        } else if let Some(path) = name.strip_prefix("clipboard-file:") {
            self.dev.clipboard = Some(ClipboardContent::File(path.into()));
        } else if name == "paste-key" || name == "paste-image-key" {
            let event = if name == "paste-key" {
                egui::Event::Paste("pasted-text".to_owned())
            } else {
                let pixel = egui::ColorImage::filled([1, 1], egui::Color32::WHITE);
                egui::Event::PasteImage(std::sync::Arc::new(pixel))
            };
            if let Ok(mut events) = super::dev::INJECTED.lock() {
                events.push(event);
            }
            ctx.request_repaint();
        } else {
            return false;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_that_changes_files_runs_without_a_file() {
        for action in [
            Action::Trash,
            Action::Rename,
            Action::CopyToFolder,
            Action::MoveToFolder,
            Action::AutoRotate,
            Action::ExifDate,
            Action::Iptc,
            Action::Batch,
            Action::Reveal,
            Action::CopyPath,
        ] {
            assert_eq!(without_file(action), WithoutFile::SaveFirst, "{action:?}");
        }
        for action in [
            Action::SaveFrame,
            Action::ExtractIcons,
            Action::ToggleKeepZoom,
            Action::ToggleCompare,
            Action::Slideshow,
            Action::Mark(crate::marks::Mark::Favourite),
        ] {
            assert_eq!(without_file(action), WithoutFile::Ignore, "{action:?}");
        }
        for action in [
            Action::Save,
            Action::SaveAs,
            Action::Print,
            Action::CopyImage,
            Action::Undo,
            Action::Escape,
            Action::PasteClipboard,
            Action::ToggleAlwaysOnTop,
        ] {
            assert_eq!(without_file(action), WithoutFile::Run, "{action:?}");
        }
    }

    #[test]
    fn a_pasted_picture_is_offered_as_png_next_to_the_shown_file() {
        let name = "Clipboard 2026-12-27 14-03-09";
        let start = save_start_pasted(name, Some(Path::new("/d/photo.jpg")));
        assert_eq!(start.file_name, "Clipboard 2026-12-27 14-03-09.png");
        assert_eq!(start.folder.as_deref(), Some(Path::new("/d")));
        assert_eq!(start.format, Format::Png);
        assert_eq!(save_start_pasted(name, None).folder, None);
    }

    #[test]
    fn a_file_is_offered_in_its_own_name_and_format() {
        let start = save_start(Path::new("/d/a.JPG"), true);
        assert_eq!(
            (start.file_name.as_str(), start.format),
            ("a.JPG", Format::Jpeg)
        );
        let start = save_start(Path::new("/d/a.gif"), true);
        assert_eq!(
            (start.file_name.as_str(), start.format),
            ("a.png", Format::Png)
        );
    }

    #[test]
    fn saving_a_paste_over_the_shown_file_reloads_it_and_forgets_its_turn() {
        let shown = Path::new("/d/photo.png");
        let refresh = after_save(None, shown, Some(shown));
        // `open` lists the folder again and decodes the file (the cache entry is dropped).
        assert!(refresh.forget_turn && refresh.open && !refresh.reload_shown);
        // ⌘S on the shown file: reloaded in place.
        let refresh = after_save(Some(shown), shown, Some(shown));
        assert!(refresh.forget_turn && refresh.reload_shown && !refresh.open);
        // Save As of a file to another one: that one is opened, turns stay.
        let refresh = after_save(Some(shown), Path::new("/d/b.png"), Some(shown));
        assert!(!refresh.forget_turn && !refresh.reload_shown && refresh.open);
    }
}
