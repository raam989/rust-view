//! The editor's toolbar: the commands it sends and the pieces its layouts are built from.
//!
//! `groups` holds the button groups; `options`, `effects` and `param` the controls of the
//! active tool. All of them only add widgets to the `Ui` they are given. `left` and `top`
//! arrange them into the panel on the left or across the top (`row` with `fit` and `more` for
//! the tool's options there).

mod effects;
mod fit;
mod groups;
mod icon_button;
mod left;
mod more;
mod narrow;
mod options;
mod param;
mod row;
#[cfg(test)]
mod tests;
mod top;

pub(crate) use icon_button::{IconButton, icon_atom, named};

use eframe::egui;

use super::draw_tool::{DrawSettings, PaintTool};
use super::effect_tool::EffectSettings;
use super::effects::{EffectKind, InstantEffect};
use super::icons::Icon;
use super::{Editor, Tool};
use crate::decode::Orientation;
use crate::theme::Palette;

/// What the user asked for in the toolbar.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Command {
    Undo,
    Redo,
    Turn(Orientation),
    Crop,
    Straighten,
    ApplyStraighten,
    CancelTool,
    /// Switch to a tool (crop or a drawing tool).
    Tool(Tool),
    /// Pixelate / blur the selection.
    ApplyRegion,
    Resize,
    /// An effect that applies at once (Effects menu).
    Instant(InstantEffect),
    /// Open the tool of an effect with a preview.
    EffectTool(EffectKind),
    ApplyEffect,
    /// Pick the watermark image file.
    PickWatermarkImage,
    Save,
    SaveAs,
    Close,
    /// The Settings button at the bottom of the panel.
    OpenSettings,
    /// The Help button at the bottom of the panel.
    OpenHelp,
    /// Move the panel to the left or to the top.
    SwitchPanel,
}

/// Height of the panel across the top, in points: two rows and their margins.
pub const TOP_HEIGHT: f32 = 2.0 * top::ROW + top::GAP + 2.0 * top::MARGIN_Y as f32;

/// Margins of the panel across the top, in points.
pub const TOP_MARGIN: egui::Margin = egui::Margin::symmetric(8, top::MARGIN_Y);

/// Width of the collapsed strip, in points.
pub const STRIP_WIDTH: f32 = 44.0;

/// What the groups and options work on during one frame.
struct Toolbar<'a> {
    editor: &'a mut Editor,
    /// The "lossless crop" setting (JPEG only).
    lossless: &'a mut bool,
    draw: &'a mut DrawSettings,
    effects: &'a mut EffectSettings,
    palette: &'a Palette,
    /// What was clicked in this frame.
    commands: Vec<Command>,
}

impl Toolbar<'_> {
    /// An image is there and no edit is running.
    fn ready(&self) -> bool {
        self.editor.ready() && !self.editor.busy()
    }

    /// Straightening and the effect tools own the image until applied or cancelled.
    fn locked(&self) -> bool {
        matches!(self.editor.tool, Tool::Straighten { .. } | Tool::Effect(_))
    }

    /// Size of the edited image in pixels (1 x 1 while it loads).
    fn image(&self) -> [usize; 2] {
        self.editor.size().unwrap_or([1, 1])
    }

    /// The rectangle or ellipse tool is active.
    fn shape_tool(&self) -> bool {
        matches!(
            self.editor.tool,
            Tool::Paint(PaintTool::Rect | PaintTool::Ellipse)
        )
    }
}

/// Draws the editor panel contents. `collapsed`: show only the strip of tool icons (a tool
/// click or the expand button clears it). `lossless`: the "lossless crop" setting (JPEG
/// only); `draw`, `effects`: the tools' settings.
pub fn show(
    ui: &mut egui::Ui,
    editor: &mut Editor,
    lossless: &mut bool,
    draw: &mut DrawSettings,
    effects: &mut EffectSettings,
    palette: &Palette,
    collapsed: &mut bool,
) -> Vec<Command> {
    let mut bar = Toolbar {
        editor,
        lossless,
        draw,
        effects,
        palette,
        commands: Vec::new(),
    };
    // The More window belongs to the top panel: switching the layout closes it.
    bar.editor.more = None;
    left::show(ui, &mut bar, collapsed);
    bar.commands
}

/// Whether the tool panel takes this Esc press for itself, before the editor's own steps
/// (`popup`: a list, colour picker or menu was open when the frame started; egui closes
/// that). Otherwise an open More window is closed by it.
pub fn take_escape(editor: &mut Editor, popup: bool) -> bool {
    popup || editor.more.take().is_some()
}

/// Draws the two rows of the panel across the top; the arguments are those of [`show`].
pub fn show_top(
    ui: &mut egui::Ui,
    editor: &mut Editor,
    lossless: &mut bool,
    draw: &mut DrawSettings,
    effects: &mut EffectSettings,
    palette: &Palette,
) -> Vec<Command> {
    let mut bar = Toolbar {
        editor,
        lossless,
        draw,
        effects,
        palette,
        commands: Vec::new(),
    };
    top::show(ui, &mut bar);
    bar.commands
}

fn shortcut(ctx: &egui::Context, key: egui::Key, shift: bool) -> String {
    let mods = if shift {
        egui::Modifiers::COMMAND | egui::Modifiers::SHIFT
    } else {
        egui::Modifiers::COMMAND
    };
    ctx.format_shortcut(&egui::KeyboardShortcut::new(mods, key))
}

/// A small icon button with a tooltip; returns true if clicked.
fn tool_button(ui: &mut egui::Ui, enabled: bool, icon: Icon, hint: String) -> bool {
    IconButton::new(icon)
        .enabled(enabled)
        .show(ui, &hint)
        .on_hover_text(hint)
        .on_disabled_hover_text("")
        .clicked()
}
