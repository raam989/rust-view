//! The editor in the app: entering and leaving, toolbar commands, saving, and the
//! questions about unsaved changes.

use crate::files::name_of;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};

use eframe::egui;

use super::RustViewApp;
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
}

/// A save waiting for a dialog or running.
#[derive(Debug, Clone)]
struct Pending {
    target: PathBuf,
    format: Format,
    quality: u8,
    keep_exif: bool,
    backup: bool,
    lossless: Lossless,
    /// The file shown (the source); in the viewer its on-screen turn is saved.
    source: PathBuf,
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
    fn edit_job_running(&self) -> bool {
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
    }

    /// E / double click / menu: opens the shown image in the editor.
    pub(super) fn enter_editor(&mut self) {
        let Some(path) = self.wanted.clone() else {
            return;
        };
        if crate::media::is_playable(&path)
            || crate::decode::exe_icons::is_exe_path(&path)
            || self.editing()
        {
            return;
        }
        if matches!(self.cache.peek(&path), Some(Entry::Failed(_))) {
            return;
        }
        log::info!("editor: {}", path.display());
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
        let Some(rect) = editor.crop.px(size) else {
            return;
        };
        let s = &self.settings.draw;
        let op = match tool {
            PaintTool::Pixelate => PaintOp::Pixelate {
                rect,
                block: s.block,
                shape: s.region_shape,
            },
            PaintTool::Blur => PaintOp::Blur {
                rect,
                radius: s.blur,
                shape: s.region_shape,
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
            self.open(path);
        }
    }

    fn do_after(&mut self, after: After, ctx: &egui::Context) {
        self.edit.editor = None;
        match after {
            After::CloseEditor => self.set_sticky(false),
            After::Go(delta, absolute) => {
                self.go(delta, absolute);
                self.reenter_editor();
            }
            After::Quit => {
                self.edit.quitting = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            After::Open(path) => {
                self.open(path);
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
        if self.jobs_running() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.cancel_grid_op();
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
        // A settings window over the editor is on top: Esc closes that first.
        if action == Action::Escape && !dialog && self.close_settings_window() {
            return true;
        }
        let Some(editor) = self.edit.editor.as_mut() else {
            return false;
        };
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
            | Action::StepFrame(_) => {}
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
        }
    }

    /// The file whose pixels a save writes: the edited one, or the shown one.
    fn save_source(&self) -> Option<PathBuf> {
        match &self.edit.editor {
            Some(e) => e.ready().then(|| e.path.clone()),
            None => self
                .wanted
                .clone()
                .filter(|p| !crate::media::is_playable(p)),
        }
    }

    /// JPEG quality: the original's if it was a JPEG, else the setting.
    fn default_quality(&self, source: &Path) -> u8 {
        let original = match &self.edit.editor {
            Some(e) => e.original.as_deref().map(|b| lossless::estimate_quality(b)),
            None => std::fs::read(source)
                .ok()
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
            format,
            quality: self.default_quality(&source),
            keep_exif: self.settings.keep_exif,
            backup: self.settings.save_backup,
            lossless: Lossless::Try,
            source,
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
            format,
            quality: self.default_quality(&source),
            keep_exif: self.settings.keep_exif,
            backup: false,
            lossless: Lossless::Try,
            source,
            turn,
            after: None,
        };
        self.start_save(pending);
        true
    }

    /// ⌘⇧S: saves to a new file chosen in the system dialog.
    pub(super) fn save_as(&mut self, after: Option<After>) {
        if self.modal_busy() || self.edit_job_running() {
            return;
        }
        let Some(source) = self.save_source() else {
            return;
        };
        let turn = if self.editing() {
            Orientation::Normal
        } else {
            self.files.view_turn(&source).unwrap_or_default()
        };
        let alpha = match &self.edit.editor {
            Some(e) => e.shown().is_some_and(|s| s.has_alpha),
            None => matches!(self.cache.peek(&source), Some(Entry::Image(i)) if i.has_alpha),
        };
        let own = Format::from_path(&source);
        let default = own.unwrap_or(if alpha { Format::Png } else { Format::Jpeg });
        let stem = source
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "image".into());
        let ext = match own {
            Some(_) => source
                .extension()
                .map(|e| e.to_string_lossy().into_owned())
                .unwrap_or_default(),
            None => default.extensions()[0].to_owned(),
        };
        let mut dialog = rfd::FileDialog::new()
            .set_title(t("edit.save_as"))
            .set_file_name(format!("{stem}.{ext}"));
        if let Some(dir) = source.parent() {
            dialog = dialog.set_directory(dir);
        }
        // The current format first: the dialog starts with it.
        for f in std::iter::once(default).chain(Format::ALL.into_iter().filter(|f| *f != default)) {
            dialog = dialog.add_filter(f.name(), f.extensions());
        }
        let Some(mut target) = dialog.save_file() else {
            return;
        };
        let format = match Format::from_path(&target) {
            Some(f) => f,
            None => {
                target.set_extension(default.extensions()[0]);
                default
            }
        };
        let pending = Pending {
            target,
            format,
            quality: self.default_quality(&source),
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

    /// Runs the save on a background thread.
    fn start_save(&mut self, pending: Pending) {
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
            None => (
                Source::File {
                    path: pending.source.clone(),
                    turn: pending.turn,
                },
                Some(editor::save::Plan {
                    turn: pending.turn,
                    crop: None,
                }),
                None,
            ),
        };
        let p = pending.clone();
        log::info!("saving {} as {:?}", p.target.display(), p.format);
        std::thread::spawn(move || {
            // In the viewer the original JPEG is read here, off the UI thread.
            let original = original.or_else(|| {
                std::fs::read(&p.source)
                    .ok()
                    .filter(|b| b.starts_with(&[0xFF, 0xD8, 0xFF]))
                    .map(Arc::new)
            });
            let request = Request {
                target: p.target.clone(),
                format: p.format,
                quality: p.quality,
                keep_exif: p.keep_exif,
                backup: p.backup && p.target == p.source,
                keep_date,
                lossless: p.lossless,
                source,
                original,
                plan,
            };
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
                if let Some(e) = self.edit.editor.as_mut() {
                    e.path = target.clone();
                }
                if target == pending.source {
                    // The on-screen turn is in the file now (also when the editor saved it).
                    self.files.forget_turn(&target);
                }
                if target == pending.source && self.wanted.as_ref() == Some(&target) {
                    self.files.remember(&target);
                    self.loader.request(target.clone());
                } else {
                    self.cache.remove(&target);
                    if target != pending.source {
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
                        self.edit.sticky_failed = self.edit.editor.as_ref().map(|e| e.path.clone());
                        self.edit.editor = None;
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
            .map(|e| name_of(&e.path))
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
            match dialogs::not_perfect(ctx, &palette, &name_of(&pending.source), cmyk) {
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
