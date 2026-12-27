//! The groups of buttons. Each adds its widgets to the `Ui` it is given (the caller provides
//! the row and any heading) and records what was clicked.

use eframe::egui::{self, Button, RichText};

use super::{Command, IconButton, Toolbar, icon_atom, named, shortcut, tool_button};
use crate::decode::Orientation;
use crate::editor::Tool;
use crate::editor::draw_tool::PaintTool;
use crate::editor::effects::{EffectKind, InstantEffect};
use crate::editor::icons::Icon;
use crate::i18n::{t, t_args};

/// Undo and redo, naming the step in the tooltip.
pub(super) fn undo_redo(ui: &mut egui::Ui, bar: &mut Toolbar) {
    let ready = bar.ready();
    let (can_undo, can_redo, undo_name, redo_name) = match bar.editor.history() {
        Some(h) => (
            h.can_undo(),
            h.can_redo(),
            h.undo_op().map(|o| t(o.name_key())),
            h.redo_op().map(|o| t(o.name_key())),
        ),
        None => (false, false, None, None),
    };
    let ctx = ui.ctx().clone();
    let undo_hint = match undo_name {
        Some(n) => t_args("edit.undo_named", &[("name", &n)]),
        None => t("edit.undo"),
    } + &format!("  {}", shortcut(&ctx, egui::Key::Z, false));
    if tool_button(ui, ready && can_undo, Icon::Undo, undo_hint) {
        bar.commands.push(Command::Undo);
    }
    let redo_hint = match redo_name {
        Some(n) => t_args("edit.redo_named", &[("name", &n)]),
        None => t("edit.redo"),
    } + &format!("  {}", shortcut(&ctx, egui::Key::Z, true));
    if tool_button(ui, ready && can_redo, Icon::Redo, redo_hint) {
        bar.commands.push(Command::Redo);
    }
}

/// Save, save as and done.
pub(super) fn save_done(ui: &mut egui::Ui, bar: &mut Toolbar) {
    save(ui, bar);
    let ctx = ui.ctx().clone();
    if ui
        .add_enabled(bar.ready(), Button::new(t("edit.save_as")))
        .on_hover_text(shortcut(&ctx, egui::Key::S, true))
        .clicked()
    {
        bar.commands.push(Command::SaveAs);
    }
    done(ui, bar);
}

/// The Save button, accented while there is something to save.
pub(super) fn save(ui: &mut egui::Ui, bar: &mut Toolbar) {
    let ready = bar.ready();
    let dirty = bar.editor.dirty();
    let palette = bar.palette;
    let ctx = ui.ctx().clone();
    let save = Button::new(RichText::new(t("edit.save")).color(if dirty {
        palette.accent_fg
    } else {
        palette.text
    }))
    .fill(if dirty {
        palette.accent
    } else {
        palette.control
    });
    if ui
        .add_enabled(ready && dirty, save)
        .on_hover_text(shortcut(&ctx, egui::Key::S, false))
        .clicked()
    {
        bar.commands.push(Command::Save);
    }
}

/// A small arrow with a menu holding Save as, which also works while Save is disabled.
pub(super) fn save_as_menu(ui: &mut egui::Ui, bar: &mut Toolbar) {
    let ready = bar.ready();
    let name = t("edit.save_as");
    let size = egui::vec2(18.0, ui.spacing().interact_size.y);
    let arrow = IconButton::new(Icon::ChevronDown).min_size(size).button(ui);
    let commands = &mut bar.commands;
    let (response, _) = egui::containers::menu::MenuButton::from_button(arrow).ui(ui, |ui| {
        let hint = shortcut(ui.ctx(), egui::Key::S, true);
        let item = Button::new(t("edit.save_as")).shortcut_text(hint);
        if ui.add_enabled(ready, item).clicked() {
            commands.push(Command::SaveAs);
            ui.close();
        }
    });
    named(&response, ui.is_enabled(), None, &name);
    response.on_hover_text(name);
}

/// The button that closes the editor.
pub(super) fn done(ui: &mut egui::Ui, bar: &mut Toolbar) {
    if ui
        .button(t("edit.done"))
        .on_hover_text(t("edit.done_hint"))
        .clicked()
    {
        bar.commands.push(Command::Close);
    }
}

/// The tool buttons (crop and the drawing tools). Drawing is allowed while an edit runs (the
/// steps queue up), so this does not depend on "busy".
pub(super) fn tool_buttons(ui: &mut egui::Ui, bar: &mut Toolbar) {
    let locked = bar.locked();
    let tools = std::iter::once((Tool::Crop, Icon::Crop, "edit.tool_crop")).chain(
        PaintTool::ALL
            .iter()
            .map(|&p| (Tool::Paint(p), p.icon(), p.name_key())),
    );
    for (tool, icon, key) in tools {
        let selected = bar.editor.tool == tool;
        let name = t(key);
        if IconButton::new(icon)
            .min_size(egui::vec2(28.0, 26.0))
            .selected(selected)
            .enabled(bar.editor.ready() && !locked)
            .show(ui, &name)
            .on_hover_text(name)
            .clicked()
            && !selected
        {
            bar.commands.push(Command::Tool(tool));
        }
    }
}

/// The quarter turns and flips: icon, text, key.
const TURNS: [(Icon, &str, &str, Orientation); 4] = [
    (
        Icon::TurnLeft,
        "edit.turn_left",
        "L",
        Orientation::Rotate270,
    ),
    (
        Icon::TurnRight,
        "edit.turn_right",
        "R",
        Orientation::Rotate90,
    ),
    (Icon::FlipH, "edit.flip_h", "H", Orientation::FlipH),
    (Icon::FlipV, "edit.flip_v", "V", Orientation::FlipV),
];

/// Turning, flipping, straightening and resizing wait while a tool owns the image.
fn transform_enabled(bar: &Toolbar) -> bool {
    bar.ready() && !bar.locked()
}

/// Quarter turns and flips.
pub(super) fn turn_flip(ui: &mut egui::Ui, bar: &mut Toolbar) {
    let enabled = transform_enabled(bar);
    for (icon, key, keyname, o) in TURNS {
        if tool_button(ui, enabled, icon, format!("{}  {keyname}", t(key))) {
            bar.commands.push(Command::Turn(o));
        }
    }
}

/// The straighten tool and the resize window, with their texts or as `icons`.
pub(super) fn straighten_resize(ui: &mut egui::Ui, bar: &mut Toolbar, icons: bool) {
    let enabled = transform_enabled(bar);
    if icons {
        if tool_button(ui, enabled, Icon::Straighten, t("edit.straighten")) {
            bar.commands.push(Command::Straighten);
        }
        if tool_button(ui, enabled, Icon::Resize, t("edit.resize")) {
            bar.commands.push(Command::Resize);
        }
        return;
    }
    if ui
        .add_enabled(enabled, Button::new(t("edit.straighten")))
        .on_hover_text(t("edit.straighten_hint"))
        .clicked()
    {
        bar.commands.push(Command::Straighten);
    }
    if ui
        .add_enabled(enabled, Button::new(t("edit.resize")))
        .clicked()
    {
        bar.commands.push(Command::Resize);
    }
}

/// Turning, flipping, straightening and resizing as entries of a menu.
pub(super) fn transform_items(ui: &mut egui::Ui, bar: &mut Toolbar) {
    let enabled = transform_enabled(bar);
    let item = |ui: &mut egui::Ui, icon, text: String, key: &str| {
        let button = Button::new((icon_atom(ui, icon), text)).shortcut_text(key);
        let clicked = ui.add_enabled(enabled, button).clicked();
        if clicked {
            ui.close();
        }
        clicked
    };
    for (icon, key, keyname, o) in TURNS {
        if item(ui, icon, t(key), keyname) {
            bar.commands.push(Command::Turn(o));
        }
    }
    if item(ui, Icon::Straighten, t("edit.straighten"), "") {
        bar.commands.push(Command::Straighten);
    }
    if item(ui, Icon::Resize, t("edit.resize"), "") {
        bar.commands.push(Command::Resize);
    }
}

/// The guide grid switch (with its text or as an icon) and its divisions (only on screen).
pub(super) fn guide_grid(ui: &mut egui::Ui, bar: &mut Toolbar, icons: bool) {
    let hint = format!("{}  G", t("edit.guide_grid_hint"));
    let clicked = if icons {
        let name = t("edit.guide_grid");
        IconButton::new(Icon::Grid)
            .selected(bar.draw.guide_grid)
            .show(ui, &name)
            .on_hover_text(format!("{name}  G"))
            .clicked()
    } else {
        let on = Button::selectable(bar.draw.guide_grid, t("edit.guide_grid"))
            .min_size(egui::vec2(0.0, 24.0));
        ui.add(on).on_hover_text(hint).clicked()
    };
    if clicked {
        bar.draw.guide_grid = !bar.draw.guide_grid;
    }
    for n in crate::editor::overlay::GUIDE_PARTS {
        let selected = bar.draw.guide_parts == n;
        let b = Button::selectable(selected, n.to_string()).min_size(egui::vec2(26.0, 24.0));
        if ui
            .add(b)
            .on_hover_text(t_args("edit.guide_parts_hint", &[("n", &n.to_string())]))
            .clicked()
        {
            bar.draw.guide_parts = n;
            bar.draw.guide_grid = true;
        }
    }
}

/// The Effects menu (a submenu inside a menu), disabled while another tool owns the image.
pub(super) fn effects_menu(ui: &mut egui::Ui, bar: &mut Toolbar) {
    let enabled = bar.ready() && !bar.locked();
    let ctx = ui.ctx().clone();
    ui.add_enabled_ui(enabled, |ui| effects_items(ui, &ctx, &mut bar.commands));
}

/// The Effects menu button and its items.
fn effects_items(ui: &mut egui::Ui, ctx: &egui::Context, commands: &mut Vec<Command>) {
    ui.menu_button(t("edit.effects"), |ui| {
        for (kind, key) in [
            (EffectKind::Adjust, egui::Key::G),
            (EffectKind::Sharpen, egui::Key::S),
            (EffectKind::Blur, egui::Key::B),
            (EffectKind::ColorDepth, egui::Key::D),
            (EffectKind::Watermark, egui::Key::W),
        ] {
            let hint = match kind {
                EffectKind::Adjust | EffectKind::Sharpen => {
                    ctx.format_shortcut(&egui::KeyboardShortcut::new(egui::Modifiers::SHIFT, key))
                }
                _ => String::new(),
            };
            if ui
                .add(Button::new(t(kind.label_key())).shortcut_text(hint))
                .clicked()
            {
                commands.push(Command::EffectTool(kind));
                ui.close();
            }
        }
        ui.separator();
        for fx in InstantEffect::ALL {
            let hint = match fx {
                InstantEffect::Grayscale => shortcut(ctx, egui::Key::G, false),
                InstantEffect::AutoLevels => ctx.format_shortcut(&egui::KeyboardShortcut::new(
                    egui::Modifiers::SHIFT,
                    egui::Key::U,
                )),
                _ => String::new(),
            };
            let button = Button::new(t(fx.label_key())).shortcut_text(hint);
            if ui.add(button).clicked() {
                commands.push(Command::Instant(fx));
                ui.close();
            }
        }
    });
}
