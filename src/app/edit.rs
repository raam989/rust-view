//! The editor in the app: entering and leaving, toolbar commands, saving, and the
//! questions about unsaved changes.

use crate::files::name_of;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};

use eframe::egui;

use super::RustViewApp;
use super::pasted::{self, WithoutFile};
use crate::cache::Entry;
use crate::decode::Orientation;
use crate::editor::draw_tool::{self, PaintTool};
use crate::editor::paint::PaintOp;
use crate::editor::save::{Format, Lossless, Request, SaveError, Saved, Source};
use crate::editor::toolbar::Command;
use crate::editor::{self, Editor, Tool, ops::Op};
use crate::files::lossless;
use crate::i18n::{t, t_args};
use crate::ui::dialogs::{self, Answer, NotPerfectChoice};
use crate::ui::edit_dialogs::{self, JpegDialog, OverwriteDialog, ResizeDialog, UnsavedChoice};
use crate::ui::toast::Toast;
use crate::viewer::input::Action;

const MB: usize = 1024 * 1024;

/// What to do once the unsaved changes are dealt with (saved or thrown away).
#[derive(Debug, Clone)]
pub enum After {
    CloseEditor,
    /// Page (like `go`).
    Go(isize, Option<usize>),
    Quit,
    /// Open this file from outside (Finder, a drop, a second instance).
    Open(PathBuf),
    /// Edit the picture pasted from the clipboard (still encoded).
    Paste(Arc<Vec<u8>>),
}

/// A save waiting for a dialog or running.
#[derive(Debug, Clone)]
struct Pending {
    target: PathBuf,
    /// The name was completed by us, not confirmed in the dialog: never replace a file.
    new_file: bool,
    format: Format,
    quality: u8,
    keep_exif: bool,
    backup: bool,
    lossless: Lossless,
    /// The file shown (the source); in the viewer its on-screen turn is saved. None: a
    /// pasted picture, which no file is read for.
    source: Option<PathBuf>,
    turn: Orientation,
    after: Option<After>,
}

struct SaveDone {
    pending: Pending,
    result: Result<Saved, SaveError>,
}

#[derive(Default)]
pub struct EditState {
    pub editor: Option<Editor>,
    unsaved: Option<After>,
    overwrite: Option<(OverwriteDialog, Pending)>,
    jpeg: Option<(JpegDialog, Pending)>,
    not_perfect: Option<Pending>,
    resize: Option<ResizeDialog>,
    saving: Option<Receiver<SaveDone>>,
    /// A popup (colour picker, combo box) was open in the previous frame.
    pub(super) popup_open: bool,
    /// Editor mode: the user opened the editor and did not close it. Paging and opening keep
    /// the editor on the next image (and the window stays fitted for it).
    pub(super) sticky: bool,
    /// The editor could not open this file: editor mode does not retry it in every frame.
    pub(super) sticky_failed: Option<PathBuf>,
    /// The editor panel was collapsed / expanded by hand (until the window changes size class).
    pub(super) panel_override: Option<bool>,
    pub(super) last_narrow: bool,
    /// A list, colour picker or menu was open when the frame started (Esc closes only that).
    pub(super) popup_at_frame_start: bool,
    /// Where the tool panel was drawn last, and whether it has moved since the image was
    /// last pulled into its area.
    pub(super) drawn_position: Option<crate::settings::PanelPosition>,
    pub(super) panel_moved: bool,
    /// The window was already fitted for this editor session.
    pub(super) fit_done: bool,
    /// Set when the editor grew the window: what to give back.
    pub(super) grown: Option<super::window_fit::Grown>,
    /// The mouse button went down while a popup was open: the click only closes the popup
    /// and is not for the canvas.
    pub(super) click_closes_popup: bool,
    /// Where the image was drawn in the last frame (developer actions aim with it).
    pub(super) last_map: Option<crate::editor::overlay::Mapping>,
    /// Quitting was confirmed: the next close request is let through.
    pub quitting: bool,
}

impl EditState {
    /// `sticky`: start in editor mode (the editor was open at the last quit).
    pub fn with_sticky(sticky: bool) -> Self {
        Self {
            sticky,
            ..Default::default()
        }
    }

    pub fn dialog_open(&self) -> bool {
        self.unsaved.is_some()
            || self.overwrite.is_some()
            || self.jpeg.is_some()
            || self.not_perfect.is_some()
            || self.resize.is_some()
    }

    /// A save runs on its background thread.
    pub fn save_running(&self) -> bool {
        self.saving.is_some()
    }

    pub fn active(&self) -> bool {
        self.editor.is_some()
    }

    pub fn dirty(&self) -> bool {
        self.editor.as_ref().is_some_and(Editor::dirty)
    }
}

impl RustViewApp {
    pub(super) fn editing(&self) -> bool {
        self.edit.active()
    }

    /// The file has several frames or pages (animation, multi-page TIFF): the editor and
    /// the viewer's turn work on the first one only.
    fn multi_frame_source(&self, source: &Path) -> bool {
        if let Some(e) = &self.edit.editor {
            return e.multi_frame;
        }
        let animated =
            matches!(self.cache.peek(source), Some(Entry::Image(i)) if i.animation.is_some());
        animated
            || (Format::from_path(source) == Some(Format::Tiff)
                && crate::decode::animation::tiff_file_pages(source).is_some_and(|n| n > 1))
    }

    /// The editor computes a step: a save now would write the image from before it.
    pub(super) fn edit_job_running(&self) -> bool {
        self.edit.editor.as_ref().is_some_and(Editor::busy)
    }

    /// Something conflicting is going on: a dialog is open, a background job (batch, save,
    /// capture, print preparation) runs, or the slideshow plays. Every entry point that
    /// starts a new job asks this first, so two jobs never run on the same files at once.
    /// (Opening the editor, and printing from it, have their own extra rules.)
    pub(super) fn modal_busy(&self) -> bool {
        self.files.dialog_open()
            || self.edit.dialog_open()
            || self.grid_op.is_some()
            || self.slideshow.is_some()
            || self.edit.saving.is_some()
            || self.capture.is_some()
            || self.print_loading.is_some()
            || self.marks.holding()
    }

    /// E / double click / menu: opens the shown image in the editor.
    pub(super) fn enter_editor(&mut self) {
        let Some(path) = self.wanted.clone() else {
            return;
        };
        if crate::media::is_playable(&path)
            || crate::decode::exe_icons::is_exe_path(&path)
            || self.editing()
            || self.marks.holding()
        {
            return;
        }
        if matches!(self.cache.peek(&path), Some(Entry::Failed(_))) {
            return;
        }
        self.after_marks(true, move |app| app.open_editor(path));
    }

    /// The editor on `path`, unless something else is shown by now.
    fn open_editor(&mut self, path: PathBuf) {
        if self.wanted.as_ref() != Some(&path) || self.editing() || self.grid.is_some() {
            return;
        }
        log::info!("editor: {}", path.display());
        // A folder still being listed must not take the picture away under the editor.
        self.opening = None;
        self.set_sticky(true);
        self.settings_open = false;
        let turn = self.files.view_turn(&path);
        let budget = self.settings.edit_memory_mb as usize * MB;
        self.edit.editor = Some(Editor::open(path, turn, budget));
        crate::fonts::preload();
    }

    /// A drawing step: remembers its colour, then applies it.
    pub(super) fn apply_paint(&mut self, op: Op) {
        if let Op::Paint(p) = &op
            && let Some(c) = p.color()
        {
            self.settings.draw.remember_color(c);
        }
        if let Some(e) = self.edit.editor.as_mut() {
            e.apply(op);
        }
    }

    /// Something from a drawing tool.
    pub(super) fn draw_event(&mut self, event: draw_tool::DrawEvent) {
        match event {
            draw_tool::DrawEvent::Apply(op) => self.apply_paint(op),
            draw_tool::DrawEvent::NoCloneSource => {
                self.toast(Toast::info(t("edit.hint_clone")));
            }
        }
    }

    /// Switches tool; text being typed is applied first.
    fn switch_tool(&mut self, tool: Tool) {
        let Some(editor) = self.edit.editor.as_mut() else {
            return;
        };
        let text = draw_tool::take_text(editor, &self.settings.draw);
        editor.draw.cancel();
        if !tool.selects() {
            editor.crop.sel = None;
        } else if tool == Tool::Crop
            && let Some(size) = editor.size()
        {
            // The crop frame is always upright.
            editor.crop.set_upright(size);
        }
        editor.tool = tool;
        if let Some(op) = text {
            self.apply_paint(op);
        }
    }

    /// Pixelate or blur the selection.
    fn apply_region(&mut self) {
        let Some(editor) = self.edit.editor.as_mut() else {
            return;
        };
        let (Some(size), Tool::Paint(tool)) = (editor.size(), editor.tool) else {
            return;
        };
        let s = &self.settings.draw;
        let Some(region) = editor.crop.region(size, s.region_shape) else {
            return;
        };
        let op = match tool {
            PaintTool::Pixelate => PaintOp::Pixelate {
                region,
                block: s.block,
            },
            PaintTool::Blur => PaintOp::Blur {
                region,
                radius: s.blur,
            },
            _ => return,
        };
        self.apply_paint(Op::Paint(Arc::new(op)));
    }

    /// Leaves the editor (or pages, or quits), asking first if there are unsaved changes.
    pub(super) fn leave_editor(&mut self, after: After, ctx: &egui::Context) {
        if self.edit.dirty() {
            self.edit.unsaved = Some(after);
        } else {
            self.do_after(after, ctx);
        }
    }

    /// A file from outside (Finder, a drop, a second instance): with unsaved edits the
    /// editor asks first, like for paging.
    pub(super) fn open_external(&mut self, path: PathBuf, ctx: &egui::Context) {
        if self.editing() {
            self.leave_editor(After::Open(path), ctx);
        } else {
            self.open_new(path);
        }
    }

    fn do_after(&mut self, after: After, ctx: &egui::Context) {
        // A pasted picture that was never saved is thrown away here.
        let discarded = self.edit.editor.take().is_some_and(|e| e.is_unsaved_new());
        if discarded && matches!(after, After::CloseEditor | After::Go(..)) {
            self.resume_shown_media();
        }
        match after {
            After::CloseEditor if discarded => {}
            After::CloseEditor => self.set_sticky(false),
            After::Paste(bytes) => self.start_pasted(bytes, ctx),
            After::Go(delta, absolute) => {
                self.go(delta, absolute);
                self.reenter_editor();
            }
            After::Quit => {
                self.edit.quitting = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            After::Open(path) => {
                self.open_new(path);
                self.reenter_editor();
            }
        }
    }

    /// Editor mode on or off; remembered in the settings for the next start.
    fn set_sticky(&mut self, on: bool) {
        self.edit.sticky = on;
        if self.settings.edit_open != on {
            self.settings.edit_open = on;
            self.settings.save();
        }
    }

    /// In editor mode the editor opens on the shown image (after paging, at start, after a
    /// video). Not over the settings window or a dialog, and not again on a file it failed on.
    pub(super) fn reenter_editor(&mut self) {
        if !self.edit.sticky
            || self.editing()
            || self.settings_open
            || self.modal_busy()
            || self.grid.is_some()
            || self.opening.is_some()
            || self.wanted.is_none()
            || self.wanted == self.edit.sticky_failed
        {
            return;
        }
        let keep = self.edit.sticky;
        self.enter_editor();
        self.edit.sticky = keep;
    }

    /// The window is about to close: with unsaved edits, ask first.
    pub(super) fn intercept_close(&mut self, ctx: &egui::Context) {
        if !ctx.input(|i| i.viewport().close_requested()) {
            return;
        }
        if self.jobs_running() || self.marks.busy() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.cancel_grid_op();
            if self.marks.busy() {
                log::info!("quit: waiting for the marks to be written");
            }
            self.marks.quitting();
            self.close_after_jobs = true;
            return;
        }
        if self.edit.dirty() && !self.edit.quitting {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            if self.edit.unsaved.is_none() {
                self.edit.unsaved = Some(After::Quit);
            }
        }
    }

    /// An input action while the editor is open. Returns false if the viewer should
    /// handle it as usual.
    pub(super) fn run_in_editor(&mut self, action: Action, ctx: &egui::Context) -> bool {
        let dialog = self.edit.dialog_open();
        if self.edit.editor.is_none() {
            return false;
        }
        if self.editing_pasted() {
            match pasted::without_file(action) {
                WithoutFile::Run => {}
                WithoutFile::SaveFirst => {
                    self.toast(Toast::info(t("edit.save_first")));
                    return true;
                }
                WithoutFile::Ignore => return true,
            }
            // Over the empty window there is nothing to page to.
            let paging = matches!(
                action,
                Action::Next | Action::Prev | Action::First | Action::Last
            );
            if paging && self.wanted.is_none() {
                return true;
            }
        }
        // A settings window over the editor is on top: Esc closes that first.
        if action == Action::Escape && !dialog && self.close_settings_window() {
            return true;
        }
        let popup = self.edit.popup_at_frame_start;
        let Some(editor) = self.edit.editor.as_mut() else {
            return false;
        };
        // An open popup goes first, then the More window (which only the top panel has).
        if action == Action::Escape && !dialog && crate::editor::toolbar::take_escape(editor, popup)
        {
            return true;
        }
        match action {
            // Straightening and the effect tools own the image: no turns meanwhile (the
            // toolbar buttons are disabled too).
            Action::Turn(_) if matches!(editor.tool, Tool::Straighten { .. } | Tool::Effect(_)) => {
            }
            Action::Turn(o) => editor.apply(Op::Turn(o)),
            Action::Instant(fx) if !matches!(editor.tool, Tool::Effect(_)) => {
                editor.apply(Op::Effect(Arc::new(fx.effect())))
            }
            Action::Instant(_) => {}
            Action::EffectTool(kind) => self.edit_command(Command::EffectTool(kind), ctx),
            Action::Undo => editor.undo(),
            Action::Redo => editor.redo(),
            Action::Confirm => match editor.tool {
                Tool::Straighten { .. } => self.edit_command(Command::ApplyStraighten, ctx),
                Tool::Effect(_) => self.edit_command(Command::ApplyEffect, ctx),
                Tool::Crop => self.edit_command(Command::Crop, ctx),
                Tool::Paint(PaintTool::Pixelate | PaintTool::Blur) => self.apply_region(),
                Tool::Paint(_) => {}
            },
            Action::Escape => {
                if dialog {
                    // the dialog closes itself
                } else if self.settings.draw.picking {
                    self.settings.draw.picking = false;
                } else if editor.draw.text.is_some() || editor.draw.dragging() {
                    editor.draw.cancel();
                } else if editor.crop.sel.is_some() {
                    editor.crop.sel = None;
                } else if editor.tool != Tool::Crop {
                    editor.tool = Tool::Crop;
                    editor.effect.close();
                } else {
                    self.leave_editor(After::CloseEditor, ctx);
                }
            }
            Action::ToggleEdit => self.leave_editor(After::CloseEditor, ctx),
            Action::ToggleGuideGrid => {
                self.settings.draw.guide_grid = !self.settings.draw.guide_grid;
            }
            Action::Next | Action::Prev | Action::First | Action::Last => {
                let after = match action {
                    Action::Next => After::Go(1, None),
                    Action::Prev => After::Go(-1, None),
                    Action::First => After::Go(0, Some(0)),
                    _ => After::Go(
                        0,
                        Some(
                            self.folder
                                .as_ref()
                                .map_or(0, |f| f.len().saturating_sub(1)),
                        ),
                    ),
                };
                self.leave_editor(after, ctx);
            }
            Action::Save if !editor.dirty() => {
                self.toast(Toast::info(t("edit.nothing_to_save")));
            }
            Action::Save => self.save(None),
            Action::SaveAs => self.save_as(None),
            Action::CopyImage => {
                // The edited image, not the file.
                if let Some(p) = editor.current() {
                    ctx.copy_image(p.to_color_image());
                    self.toast(Toast::info(t("files.image_copied")));
                }
            }
            // File operations wait until the editor is closed.
            Action::Trash
            | Action::Rename
            | Action::MoveToFolder
            | Action::SortBy(_)
            | Action::ToggleDescending
            | Action::Show(_)
            | Action::TogglePause
            | Action::StepFrame(_)
            | Action::Speed(_)
            | Action::SaveFrame
            | Action::Mark(_)
            | Action::Filter(_)
            | Action::TrashRejected => {}
            _ => return false,
        }
        true
    }

    /// A toolbar button.
    pub(super) fn edit_command(&mut self, command: Command, ctx: &egui::Context) {
        let grid_wanted = self.settings.lossless_crop;
        let Some(editor) = self.edit.editor.as_mut() else {
            return;
        };
        match command {
            Command::Undo => editor.undo(),
            Command::Redo => editor.redo(),
            Command::Turn(o) => editor.apply(Op::Turn(o)),
            Command::Instant(fx) => editor.apply(Op::Effect(Arc::new(fx.effect()))),
            Command::Crop => {
                let size = editor.size();
                if let Some(r) = size.and_then(|s| editor.crop.px(s)) {
                    let _ = editor.crop_grid(grid_wanted);
                    editor.apply(Op::Crop(r));
                }
            }
            Command::Straighten => {
                editor.crop.sel = None;
                editor.tool = Tool::Straighten {
                    degrees: 0.0,
                    auto_crop: true,
                };
            }
            Command::ApplyStraighten => {
                if let Tool::Straighten { degrees, auto_crop } = editor.tool
                    && !editor.busy()
                {
                    editor.tool = Tool::Crop;
                    if degrees != 0.0 {
                        editor.apply(Op::Rotate { degrees, auto_crop });
                    }
                }
            }
            Command::EffectTool(kind) => {
                // Only from the normal tools (not while straightening or in an effect).
                if !matches!(editor.tool, Tool::Straighten { .. } | Tool::Effect(_))
                    && editor.ready()
                {
                    editor.crop.sel = None;
                    editor.draw.cancel();
                    editor.effect.close();
                    editor.tool = Tool::Effect(kind);
                }
            }
            Command::PickWatermarkImage => {
                let mut dialog = rfd::FileDialog::new()
                    .set_title(t("edit.wm_choose"))
                    .add_filter(t("edit.wm_images"), crate::decode::IMAGE_EXTENSIONS);
                if let Some(dir) = Path::new(&self.settings.effects.wm_image_path).parent()
                    && dir.is_dir()
                {
                    dialog = dialog.set_directory(dir);
                }
                if let Some(file) = dialog.pick_file() {
                    self.settings.effects.wm_image_path = file.to_string_lossy().into_owned();
                    self.settings.effects.wm_image = true;
                }
            }
            Command::ApplyEffect => {
                if let Tool::Effect(kind) = editor.tool
                    && !editor.busy()
                {
                    let effect = self
                        .settings
                        .effects
                        .effect(kind, Some(&editor.effect.logo));
                    editor.tool = Tool::Crop;
                    editor.effect.close();
                    if !effect.is_neutral() {
                        editor.apply(Op::Effect(Arc::new(effect)));
                    }
                }
            }
            Command::CancelTool => {
                editor.tool = Tool::Crop;
                editor.effect.close();
            }
            Command::Tool(tool) => self.switch_tool(tool),
            Command::ApplyRegion => self.apply_region(),
            Command::Resize => {
                if let Some(size) = editor.size() {
                    self.edit.resize = Some(ResizeDialog::new(size));
                }
            }
            Command::Save => self.save(None),
            Command::SaveAs => self.save_as(None),
            Command::Close => self.leave_editor(After::CloseEditor, ctx),
            Command::OpenSettings => self.settings_open = true,
            Command::OpenHelp => self.help_open = true,
            Command::SwitchPanel => {
                self.settings.edit_panel_position = self.settings.edit_panel_position.other();
                self.settings.save();
                ctx.request_repaint();
            }
        }
    }

    /// The file whose pixels a save writes: the edited one, or the shown one. None also
    /// for a pasted picture (it has no file).
    fn save_source(&self) -> Option<PathBuf> {
        match &self.edit.editor {
            Some(e) => e.file().filter(|_| e.ready()).map(Path::to_path_buf),
            None => self
                .wanted
                .clone()
                .filter(|p| !crate::media::is_playable(p)),
        }
    }

    /// JPEG quality: the original's if it was a JPEG, else the setting.
    fn default_quality(&self, source: Option<&Path>) -> u8 {
        let original = match &self.edit.editor {
            Some(e) => e.original.as_deref().map(|b| lossless::estimate_quality(b)),
            None => source
                .and_then(|p| std::fs::read(p).ok())
                .filter(|b| b.starts_with(&[0xFF, 0xD8, 0xFF]))
                .map(|b| lossless::estimate_quality(&b)),
        };
        original.map_or(self.settings.jpeg_quality, |q| q.clamp(1, 100) as u8)
    }

    /// ⌘S: overwrites the file (asks the first time).
    pub(super) fn save(&mut self, after: Option<After>) {
        if self.modal_busy() || self.edit_job_running() {
            return;
        }
        if self.editing_pasted() {
            self.save_as(after);
            return;
        }
        let Some(source) = self.save_source() else {
            return;
        };
        let turn = self.files.view_turn(&source).unwrap_or_default();
        if !self.editing() && turn == Orientation::Normal {
            self.toast(Toast::info(t("edit.nothing_to_save")));
            return;
        }
        let Some(format) = Format::from_path(&source) else {
            // This format cannot be written: pick a new file.
            self.save_as(after);
            return;
        };
        if self.multi_frame_source(&source) {
            self.toast(Toast::info(t("edit.multi_frame_save_as")));
            self.save_as(after);
            return;
        }
        let pending = Pending {
            target: source.clone(),
            new_file: false,
            format,
            quality: self.default_quality(Some(&source)),
            keep_exif: self.settings.keep_exif,
            backup: self.settings.save_backup,
            lossless: Lossless::Try,
            source: Some(source),
            turn,
            after,
        };
        if self.settings.confirm_overwrite {
            let dialog = OverwriteDialog {
                backup: self.settings.save_backup,
                dont_ask: false,
            };
            self.edit.overwrite = Some((dialog, pending));
        } else {
            self.start_save(pending);
        }
    }

    /// Developer action `save-as:png` (webp, tiff, bmp, jpg): saves the shown image next to
    /// the source as "NAME-saved.EXT" without a dialog, with the settings' EXIF choice.
    #[cfg(feature = "dev-tools")]
    pub(super) fn dev_save_as(&mut self, name: &str) -> bool {
        let Some(ext) = name.strip_prefix("save-as:") else {
            return false;
        };
        if self.editing_pasted() {
            self.dev_save_pasted(ext);
            return true;
        }
        let (Some(source), Some(format)) = (
            self.save_source(),
            Format::from_path(Path::new(&format!("x.{ext}"))),
        ) else {
            return true;
        };
        let turn = if self.editing() {
            Orientation::Normal
        } else {
            self.files.view_turn(&source).unwrap_or_default()
        };
        let stem = source.file_stem().map(|s| s.to_string_lossy().into_owned());
        let target = source.with_file_name(format!("{}-saved.{ext}", stem.unwrap_or_default()));
        let pending = Pending {
            target,
            new_file: false,
            format,
            quality: self.default_quality(Some(&source)),
            keep_exif: self.settings.keep_exif,
            backup: false,
            lossless: Lossless::Try,
            source: Some(source),
            turn,
            after: None,
        };
        self.start_save(pending);
        true
    }

    /// `save-as:EXT` for a pasted picture: "Clipboard ...-saved.EXT" next to the file behind.
    /// `save-as:over` writes over that file, as if it was picked in the dialog (scratchpad
    /// copies only!).
    #[cfg(feature = "dev-tools")]
    fn dev_save_pasted(&mut self, ext: &str) {
        let (Some(e), Some(shown)) = (&self.edit.editor, &self.wanted) else {
            log::warn!("--action save-as:{ext}: no file behind to save next to");
            return;
        };
        let (target, new_file) = if ext == "over" {
            (shown.clone(), false)
        } else {
            let name = format!("{}-saved.{ext}", e.display_name());
            (shown.with_file_name(name), true)
        };
        let Some(format) = Format::from_path(&target) else {
            return;
        };
        let pending = Pending {
            target,
            new_file,
            format,
            quality: self.default_quality(None),
            keep_exif: self.settings.keep_exif,
            backup: false,
            lossless: Lossless::Try,
            source: None,
            turn: Orientation::Normal,
            after: None,
        };
        self.start_save(pending);
    }

    /// ⌘⇧S: saves to a new file chosen in the system dialog.
    pub(super) fn save_as(&mut self, after: Option<After>) {
        if self.modal_busy() || self.edit_job_running() {
            return;
        }
        // A pasted picture has no source file, only a name.
        let pasted = self
            .edit
            .editor
            .as_ref()
            .filter(|e| e.is_unsaved_new() && e.ready())
            .map(Editor::display_name);
        let source = self.save_source();
        if source.is_none() && pasted.is_none() {
            return;
        }
        let turn = match &source {
            Some(p) if !self.editing() => self.files.view_turn(p).unwrap_or_default(),
            _ => Orientation::Normal,
        };
        let alpha = match &self.edit.editor {
            Some(e) => e.shown().is_some_and(|s| s.has_alpha),
            None => source.as_deref().is_some_and(
                |p| matches!(self.cache.peek(p), Some(Entry::Image(i)) if i.has_alpha),
            ),
        };
        let start = match (&source, &pasted) {
            (Some(source), _) => pasted::save_start(source, alpha),
            (None, Some(name)) => pasted::save_start_pasted(name, self.wanted.as_deref()),
            (None, None) => return,
        };
        let default = start.format;
        let own = source.as_deref().and_then(Format::from_path);
        let mut dialog = rfd::FileDialog::new()
            .set_title(t("edit.save_as"))
            .set_file_name(start.file_name);
        if let Some(dir) = start.folder {
            dialog = dialog.set_directory(dir);
        }
        // The current format first: the dialog starts with it.
        for f in std::iter::once(default).chain(Format::ALL.into_iter().filter(|f| *f != default)) {
            dialog = dialog.add_filter(f.name(), f.extensions());
        }
        let Some(chosen) = dialog.save_file() else {
            return;
        };
        let (target, format, new_file) = editor::save::target_for(chosen, default);
        if new_file && target.exists() {
            self.toast(Toast::error(t("files.name_exists")));
            return;
        }
        let pending = Pending {
            target,
            new_file,
            format,
            quality: self.default_quality(source.as_deref()),
            keep_exif: self.settings.keep_exif,
            backup: false,
            lossless: Lossless::Try,
            source,
            turn,
            after,
        };
        if format == Format::Jpeg {
            let has_exif = match &self.edit.editor {
                Some(e) => e.original.is_some(),
                None => own == Some(Format::Jpeg),
            };
            let dialog = JpegDialog {
                quality: pending.quality,
                keep_exif: pending.keep_exif && has_exif,
                has_exif,
            };
            self.edit.jpeg = Some((dialog, pending));
        } else {
            self.start_save(pending);
        }
    }

    /// Every save goes through here.
    fn start_save(&mut self, pending: Pending) {
        self.after_marks(false, move |app| app.run_save(pending));
    }

    /// Runs the save on a background thread.
    fn run_save(&mut self, pending: Pending) {
        if self.edit.saving.is_some() {
            return;
        }
        let (tx, rx) = channel();
        let editing = self.editing();
        let keep_date = !editing && self.settings.keep_date_on_rotate;
        let (source, plan, original) = match &mut self.edit.editor {
            Some(e) => {
                let Some((pixels, _step)) = e.begin_save() else {
                    return;
                };
                let source = Source::Edited {
                    pixels,
                    high_depth: e.high_depth,
                };
                (source, e.plan(), e.original.clone())
            }
            None => {
                let Some(path) = pending.source.clone() else {
                    return;
                };
                (
                    Source::File {
                        path,
                        turn: pending.turn,
                    },
                    Some(editor::save::Plan {
                        turn: pending.turn,
                        crop: None,
                    }),
                    None,
                )
            }
        };
        let p = pending.clone();
        log::info!("saving {} as {:?}", p.target.display(), p.format);
        std::thread::spawn(move || {
            let request = request(&p, source, original, plan, keep_date);
            let result = request.run();
            let _ = tx.send(SaveDone { pending: p, result });
            crate::wake::wake();
        });
        self.edit.saving = Some(rx);
    }

    fn poll_save(&mut self, ctx: &egui::Context) {
        use std::sync::mpsc::TryRecvError;
        let received = self.edit.saving.as_ref().map(|rx| rx.try_recv());
        let done = match received {
            Some(Ok(done)) => done,
            Some(Err(TryRecvError::Disconnected)) => {
                log::error!("the save thread died without a result");
                self.edit.saving = None;
                if let Some(e) = self.edit.editor.as_mut() {
                    e.finish_save(false);
                }
                self.toast(Toast::error(t_args(
                    "files.failed",
                    &[("error", "internal error")],
                )));
                return;
            }
            _ => return,
        };
        self.edit.saving = None;
        if let Some(e) = self.edit.editor.as_mut() {
            e.finish_save(done.result.is_ok());
        }
        let SaveDone { pending, result } = done;
        match result {
            Ok(saved) => {
                let target = pending.target.clone();
                crate::grid::store::forget(&target);
                self.marks.forget([&target]);
                if let Some(e) = self.edit.editor.as_mut() {
                    if e.is_unsaved_new() {
                        e.format = pending.format.name();
                    }
                    e.saved_to(target.clone());
                }
                let refresh =
                    pasted::after_save(pending.source.as_deref(), &target, self.wanted.as_deref());
                if refresh.forget_turn {
                    // The on-screen turn is in the file now (also when the editor saved it).
                    self.files.forget_turn(&target);
                }
                if refresh.reload_shown {
                    self.files.remember(&target);
                    self.loader.request(target.clone());
                } else {
                    self.cache.remove(&target);
                    if refresh.open {
                        self.open(target.clone());
                    }
                }
                let key = if saved.lossless {
                    "edit.saved_lossless"
                } else if saved.reduced_depth {
                    "edit.saved_8bit"
                } else {
                    "edit.saved"
                };
                let text = t_args(key, &[("name", &name_of(&target))]);
                let text = if saved.exif_dropped {
                    format!("{text} · {}", t("edit.exif_not_in_format"))
                } else {
                    text
                };
                self.toast(Toast::info(text));
                if let Some(after) = pending.after {
                    self.do_after(after, ctx);
                }
            }
            Err(SaveError::NotPerfect) => self.edit.not_perfect = Some(pending),
            Err(SaveError::Exists) => self.toast(Toast::error(t("files.name_exists"))),
            Err(SaveError::Failed(e)) => {
                log::warn!("save failed: {e}");
                self.toast(Toast::error(t_args("files.failed", &[("error", &e)])));
            }
        }
    }

    /// Editor dialogs and background results; called once per frame.
    /// Grows a small window for the editor and gives the old size back afterwards.
    fn fit_window(&mut self, ctx: &egui::Context) {
        use super::window_fit::{self, Grown};
        let editing = self.editing() || self.edit.sticky;
        let info = ctx.input(|i| i.viewport().clone());
        let inner = info.inner_rect.map(|r| r.size());
        let Some(inner) = inner.map(|s| [s.x, s.y]) else {
            return;
        };
        if editing && !self.edit.fit_done {
            self.edit.fit_done = true;
            if info.fullscreen == Some(true) || info.maximized == Some(true) {
                return;
            }
            let outer = info.outer_rect;
            let chrome = outer.map_or([0.0, 0.0], |o| {
                [
                    (o.width() - inner[0]).max(0.0),
                    (o.height() - inner[1]).max(0.0),
                ]
            });
            let pos = outer.map(|o| [o.min.x, o.min.y]);
            let Some(monitor) = info.monitor_size else {
                return;
            };
            if let Some(fit) =
                window_fit::fit_for_editor(inner, pos, chrome, [monitor.x, monitor.y])
            {
                self.edit.grown = Some(Grown {
                    before_size: inner,
                    before_pos: pos,
                    settled: None,
                    last_seen: inner,
                });
                ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(fit.size.into()));
                if let Some(p) = fit.pos {
                    ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(p.into()));
                }
            }
        } else if editing {
            // The first size that stays put after the change is what the system gave us.
            if let Some(g) = self.edit.grown.as_mut()
                && g.settled.is_none()
            {
                let changed = (inner[0] - g.before_size[0]).abs() > 1.0
                    || (inner[1] - g.before_size[1]).abs() > 1.0;
                if changed && inner == g.last_seen {
                    g.settled = Some(inner);
                }
                g.last_seen = inner;
            }
        } else if self.edit.fit_done {
            self.edit.fit_done = false;
            if let Some(g) = self.edit.grown.take()
                && window_fit::untouched(inner, g.settled)
            {
                ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(g.before_size.into()));
                if let Some(p) = g.before_pos {
                    ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(p.into()));
                }
            }
        }
    }

    /// Results of the save thread and the editor's background jobs. Runs in every frame,
    /// also while the grid is shown (a save started in the viewer may finish there).
    pub(super) fn poll_background(&mut self, ctx: &egui::Context) {
        self.poll_save(ctx);
        if let Some(editor) = self.edit.editor.as_mut() {
            for event in editor.poll(ctx) {
                match event {
                    editor::Event::OpenFailed(code) => {
                        log::warn!("editor could not open: {code}");
                        match self.edit.editor.take().as_ref().and_then(Editor::file) {
                            Some(path) => self.edit.sticky_failed = Some(path.to_path_buf()),
                            None => self.resume_shown_media(),
                        }
                        self.toast(Toast::error(t("edit.open_failed")));
                        break;
                    }
                    editor::Event::StepFailed => {
                        self.toast(Toast::error(t("edit.step_failed")));
                    }
                    editor::Event::FirstFrameOnly => {
                        self.toast(Toast::info(t("edit.first_frame_only")));
                    }
                }
            }
        }
    }

    pub(super) fn edit_ui(&mut self, ctx: &egui::Context) {
        self.fit_window(ctx);
        self.poll_background(ctx);
        let palette = self.theme.palette;
        let name = self
            .edit
            .editor
            .as_ref()
            .map(Editor::display_name)
            .or_else(|| self.wanted.as_deref().map(name_of))
            .unwrap_or_default();

        if let Some(after) = self.edit.unsaved.clone() {
            match edit_dialogs::unsaved(ctx, &palette, &name) {
                Answer::Open => {}
                Answer::Cancel => self.edit.unsaved = None,
                Answer::Done(choice) => {
                    self.edit.unsaved = None;
                    match choice {
                        UnsavedChoice::Discard => self.do_after(after, ctx),
                        UnsavedChoice::Save => self.save(Some(after)),
                    }
                }
            }
        }
        if let Some((dialog, _)) = self.edit.overwrite.as_mut() {
            match dialog.show(ctx, &palette, &name) {
                Answer::Open => {}
                Answer::Cancel => self.edit.overwrite = None,
                Answer::Done(()) => {
                    let Some((dialog, mut pending)) = self.edit.overwrite.take() else {
                        return;
                    };
                    pending.backup = dialog.backup;
                    if dialog.backup != self.settings.save_backup || dialog.dont_ask {
                        self.settings.save_backup = dialog.backup;
                        self.settings.confirm_overwrite = !dialog.dont_ask;
                        self.settings.save();
                    }
                    self.start_save(pending);
                }
            }
        }
        if let Some((dialog, pending)) = self.edit.jpeg.as_mut() {
            let target = name_of(&pending.target);
            match dialog.show(ctx, &palette, &target) {
                Answer::Open => {}
                Answer::Cancel => self.edit.jpeg = None,
                Answer::Done(()) => {
                    let Some((dialog, mut pending)) = self.edit.jpeg.take() else {
                        return;
                    };
                    pending.quality = dialog.quality;
                    pending.keep_exif = dialog.keep_exif;
                    self.start_save(pending);
                }
            }
        }
        if let Some(pending) = &self.edit.not_perfect {
            let cmyk = false;
            let file = pending.source.as_ref().unwrap_or(&pending.target);
            match dialogs::not_perfect(ctx, &palette, &name_of(file), cmyk) {
                Answer::Open => {}
                Answer::Cancel => self.edit.not_perfect = None,
                Answer::Done(choice) => {
                    if let Some(mut pending) = self.edit.not_perfect.take() {
                        pending.lossless = match choice {
                            NotPerfectChoice::Trim => Lossless::Trim,
                            NotPerfectChoice::Reencode => Lossless::Off,
                        };
                        self.start_save(pending);
                    }
                }
            }
        }
        if let Some(dialog) = self.edit.resize.as_mut() {
            match dialog.show(ctx, &palette) {
                Answer::Open => {}
                Answer::Cancel => self.edit.resize = None,
                Answer::Done((width, height)) => {
                    self.edit.resize = None;
                    let accepted = self
                        .edit
                        .editor
                        .as_mut()
                        .is_none_or(|e| e.try_apply(Op::Resize { width, height }));
                    if !accepted {
                        self.toast(Toast::info(t("edit.busy_try_again")));
                    }
                }
            }
        }
    }
}

/// The save request of `pending`. Runs on the save thread.
fn request(
    pending: &Pending,
    source: Source,
    original: Option<Arc<Vec<u8>>>,
    plan: Option<editor::save::Plan>,
    keep_date: bool,
) -> Request {
    // In the viewer the original JPEG is read here, off the UI thread. A pasted picture
    // has no source: no file is read for it.
    let original = original.or_else(|| {
        std::fs::read(pending.source.as_ref()?)
            .ok()
            .filter(|b| b.starts_with(&[0xFF, 0xD8, 0xFF]))
            .map(Arc::new)
    });
    Request {
        target: pending.target.clone(),
        source_path: pending.source.clone(),
        new_file: pending.new_file,
        format: pending.format,
        quality: pending.quality,
        keep_exif: pending.keep_exif,
        backup: pending.backup && pending.source.as_ref() == Some(&pending.target),
        keep_date,
        lossless: pending.lossless,
        source,
        original,
        plan,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::pixels::tests::numbered;

    /// What a pasted picture's save asks for reads no file and replaces none unasked.
    #[test]
    fn saving_a_pasted_picture_touches_only_the_target() {
        let dir = crate::files::tests::test_dir("save-pasted");
        let pending = Pending {
            target: dir.join("new.png"),
            new_file: true,
            format: Format::Png,
            quality: 90,
            keep_exif: true,
            backup: true,
            lossless: Lossless::Try,
            source: None,
            turn: Orientation::Normal,
            after: Some(After::CloseEditor),
        };
        let source = || Source::Edited {
            pixels: Arc::new(numbered(8, 6)),
            high_depth: false,
        };
        let request = request(&pending, source(), None, None, false);
        assert!(request.original.is_none() && request.plan.is_none());
        assert!(!request.backup && !request.keep_date && request.new_file);
        request.run().unwrap();
        assert!(pending.target.exists());
        // The same name again: not replaced without the dialog having asked.
        assert!(matches!(request.run(), Err(SaveError::Exists)));
    }
}
