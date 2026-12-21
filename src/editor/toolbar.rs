//! The editor panel on the left: file actions, tools, transforms, effects, and the options
//! of the current tool (vertical layout), or a narrow strip of tool icons when collapsed.

use eframe::egui::{self, Button, RichText};

use super::crop::{ASPECTS, Aspect};
use super::draw_tool::{DrawSettings, PaintTool};
use super::effect_tool::EffectSettings;
use super::effects::{EffectKind, InstantEffect};
use super::pixels::PxRect;
use super::retouch::RegionShape;
use super::{Editor, Tool};
use crate::decode::Orientation;
use crate::i18n::{t, t_args};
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
}

fn aspect_label(a: Aspect) -> String {
    match a {
        Aspect::Free => t("edit.aspect_free"),
        Aspect::Original => t("edit.aspect_original"),
        Aspect::Ratio(w, h) => format!("{w}:{h}"),
    }
}

fn shortcut(ctx: &egui::Context, key: egui::Key, shift: bool) -> String {
    let mods = if shift {
        egui::Modifiers::COMMAND | egui::Modifiers::SHIFT
    } else {
        egui::Modifiers::COMMAND
    };
    ctx.format_shortcut(&egui::KeyboardShortcut::new(mods, key))
}

/// A small button with a tooltip; returns true if clicked.
fn tool_button(ui: &mut egui::Ui, enabled: bool, label: &str, hint: String) -> bool {
    ui.add_enabled(enabled, Button::new(label).min_size(egui::vec2(28.0, 24.0)))
        .on_hover_text(hint)
        .on_disabled_hover_text("")
        .clicked()
}

/// The crop settings: ratio, direction, exact values, apply.
#[allow(clippy::too_many_arguments)]
fn crop_row(
    ui: &mut egui::Ui,
    editor: &mut Editor,
    lossless: &mut bool,
    palette: &Palette,
    ready: bool,
    grid: Option<super::crop::Grid>,
    image: [usize; 2],
    commands: &mut Vec<Command>,
) {
    let grid_possible = editor.plan().is_some();
    ui.add_enabled_ui(ready, |ui| {
        ui.label(t("edit.aspect"));
        let before = (editor.crop.aspect, editor.crop.portrait);
        ui.horizontal(|ui| {
            egui::ComboBox::from_id_salt("aspect")
                .width(90.0)
                .selected_text(aspect_label(editor.crop.aspect))
                .show_ui(ui, |ui| {
                    for a in ASPECTS {
                        ui.selectable_value(&mut editor.crop.aspect, a, aspect_label(a));
                    }
                });
            let turn_label = if editor.crop.portrait { "▯" } else { "▭" };
            if ui
                .add_enabled(editor.crop.aspect != Aspect::Free, Button::new(turn_label))
                .on_hover_text(t("edit.aspect_turn"))
                .clicked()
            {
                editor.crop.portrait = !editor.crop.portrait;
            }
        });
        if before != (editor.crop.aspect, editor.crop.portrait) {
            editor.crop.apply_ratio(image, grid);
        }
        ui.add_space(4.0);
        let sel = editor.crop.px(image);
        let mut r = sel.unwrap_or(PxRect {
            x: 0,
            y: 0,
            w: image[0],
            h: image[1],
        });
        let mut changed = false;
        ui.add_enabled_ui(sel.is_some(), |ui| {
            egui::Grid::new("crop_values")
                .num_columns(4)
                .spacing([6.0, 4.0])
                .show(ui, |ui| {
                    let mut cell =
                        |ui: &mut egui::Ui, label: &str, value: &mut usize, max: usize| {
                            ui.label(RichText::new(label).color(palette.grey));
                            changed |= ui
                                .add(egui::DragValue::new(value).range(0..=max).speed(1.0))
                                .changed();
                        };
                    cell(ui, "X", &mut r.x, image[0] - 1);
                    cell(ui, "Y", &mut r.y, image[1] - 1);
                    ui.end_row();
                    cell(ui, "W", &mut r.w, image[0]);
                    cell(ui, "H", &mut r.h, image[1]);
                    ui.end_row();
                });
        });
        if changed && sel.is_some() {
            r.w = r.w.max(1);
            r.h = r.h.max(1);
            editor.crop.set_px(r, image, grid);
        }
        ui.add_space(4.0);
        let crop = Button::new(RichText::new(t("edit.crop")).color(palette.accent_fg))
            .fill(palette.accent);
        if ui
            .add_enabled(sel.is_some(), crop)
            .on_hover_text(t("edit.crop_hint"))
            .on_disabled_hover_text(t("edit.crop_hint"))
            .clicked()
        {
            commands.push(Command::Crop);
        }
        if grid_possible {
            ui.add_space(4.0);
            let before = *lossless;
            ui.checkbox(lossless, t("edit.lossless_crop"))
                .on_hover_text(t("edit.lossless_crop_hint"));
            if before != *lossless && *lossless {
                // Snap the current selection to the grid right away.
                if let Some(sel) = editor.crop.px(image) {
                    let g = editor.crop_grid(true);
                    editor.crop.set_px(sel, image, g);
                }
            }
        }
    });
}

/// Colour button, eyedropper, recent colours and opacity.
fn color_row(ui: &mut egui::Ui, s: &mut DrawSettings, palette: &Palette) {
    ui.label(t("edit.color"));
    ui.horizontal_wrapped(|ui| {
        egui::color_picker::color_edit_button_srgb(ui, &mut s.color);
        let (rect, response) = ui.allocate_exact_size(egui::vec2(22.0, 22.0), egui::Sense::click());
        let fill = if s.picking {
            palette.accent
        } else if response.hovered() {
            ui.visuals().widgets.hovered.weak_bg_fill
        } else {
            egui::Color32::TRANSPARENT
        };
        ui.painter().rect_filled(rect, 4.0, fill);
        let ink = if s.picking {
            palette.accent_fg
        } else {
            ui.visuals().text_color()
        };
        super::eyedropper::paint_icon(ui.painter(), rect, ink);
        if response
            .on_hover_text(t("edit.eyedropper"))
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
        {
            s.picking = !s.picking;
        }
        for c in s.recent.clone() {
            let (rect, response) =
                ui.allocate_exact_size(egui::vec2(16.0, 16.0), egui::Sense::click());
            ui.painter()
                .rect_filled(rect, 3.0, egui::Color32::from_rgb(c[0], c[1], c[2]));
            ui.painter().rect_stroke(
                rect,
                3.0,
                egui::Stroke::new(1.0, palette.border),
                egui::StrokeKind::Inside,
            );
            if response
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
            {
                s.color = c;
            }
        }
    });
    ui.add_space(4.0);
    ui.label(t("edit.opacity"));
    let mut percent = (s.opacity * 100.0).round();
    if ui
        .add(
            egui::Slider::new(&mut percent, 1.0..=100.0)
                .suffix(" %")
                .fixed_decimals(0),
        )
        .changed()
    {
        s.opacity = percent / 100.0;
    }
}

/// A brush / line width in image pixels.
fn width_slider(ui: &mut egui::Ui, label: &str, width: &mut f32) {
    ui.label(label);
    ui.add(
        egui::Slider::new(width, 1.0..=400.0)
            .logarithmic(true)
            .fixed_decimals(0)
            .suffix(" px"),
    );
}

fn hint(ui: &mut egui::Ui, palette: &Palette, key: &str) {
    ui.add(egui::Label::new(RichText::new(t(key)).small().color(palette.grey)).wrap());
}

/// The settings row of a drawing tool.
fn paint_row(
    ui: &mut egui::Ui,
    tool: PaintTool,
    s: &mut DrawSettings,
    palette: &Palette,
    has_selection: bool,
    has_clone_source: bool,
    commands: &mut Vec<Command>,
) {
    match tool {
        PaintTool::Brush => {
            color_row(ui, s, palette);
            ui.add_space(6.0);
            width_slider(ui, &t("edit.line_width"), &mut s.width);
        }
        PaintTool::Line | PaintTool::Arrow | PaintTool::Rect | PaintTool::Ellipse => {
            color_row(ui, s, palette);
            ui.add_space(6.0);
            let shape = matches!(tool, PaintTool::Rect | PaintTool::Ellipse);
            if !(shape && s.fill) {
                width_slider(ui, &t("edit.line_width"), &mut s.width);
            }
            if shape {
                ui.checkbox(&mut s.fill, t("edit.fill"));
            }
            ui.add_space(6.0);
            hint(
                ui,
                palette,
                if shape {
                    "edit.hint_shape"
                } else {
                    "edit.hint_line"
                },
            );
        }
        PaintTool::Text => {
            if s.font.is_empty() {
                s.font = crate::fonts::default_family();
            }
            ui.label(t("edit.font"));
            egui::ComboBox::from_id_salt("font")
                .width(190.0)
                .selected_text(s.font.clone())
                .height(400.0)
                .show_ui(ui, |ui| {
                    for f in crate::fonts::families() {
                        ui.selectable_value(&mut s.font, f.clone(), f);
                    }
                });
            ui.horizontal(|ui| {
                ui.add(
                    egui::DragValue::new(&mut s.font_size)
                        .range(4.0..=2000.0)
                        .speed(1.0)
                        .suffix(" px"),
                );
                ui.toggle_value(&mut s.bold, RichText::new("B"))
                    .on_hover_text(t("edit.bold"));
            });
            ui.add_space(6.0);
            color_row(ui, s, palette);
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.checkbox(&mut s.text_background, t("edit.background"));
                if s.text_background {
                    egui::color_picker::color_edit_button_srgb(ui, &mut s.background);
                }
            });
            ui.add_space(6.0);
            hint(ui, palette, "edit.hint_text");
        }
        PaintTool::Pixelate | PaintTool::Blur => {
            ui.label(t("edit.region_shape"));
            ui.horizontal(|ui| {
                for (shape, icon, key) in [
                    (RegionShape::Rect, "▭", "edit.shape_rect"),
                    (RegionShape::Ellipse, "◯", "edit.shape_ellipse"),
                ] {
                    let button = Button::selectable(s.region_shape == shape, icon)
                        .min_size(egui::vec2(28.0, 24.0));
                    if ui.add(button).on_hover_text(t(key)).clicked() {
                        s.region_shape = shape;
                    }
                }
            });
            ui.add_space(4.0);
            if tool == PaintTool::Pixelate {
                ui.label(t("edit.block"));
                ui.add(
                    egui::Slider::new(&mut s.block, 2..=200)
                        .logarithmic(true)
                        .suffix(" px"),
                );
            } else {
                ui.label(t("edit.strength"));
                ui.add(
                    egui::Slider::new(&mut s.blur, 1..=200)
                        .logarithmic(true)
                        .suffix(" px"),
                );
            }
            let apply = Button::new(RichText::new(t("edit.apply")).color(palette.accent_fg))
                .fill(palette.accent);
            if ui
                .add_enabled(has_selection, apply)
                .on_hover_text("↩")
                .clicked()
            {
                commands.push(Command::ApplyRegion);
            }
            ui.add_space(6.0);
            hint(ui, palette, "edit.hint_region");
        }
        PaintTool::Clone | PaintTool::Heal | PaintTool::Erase => {
            width_slider(ui, &t("edit.brush_size"), &mut s.retouch_width);
            ui.add_space(6.0);
            let key = match tool {
                PaintTool::Clone if has_clone_source => "edit.hint_clone_ready",
                PaintTool::Clone => "edit.hint_clone",
                PaintTool::Heal => "edit.hint_heal",
                _ => "edit.hint_erase",
            };
            hint(ui, palette, key);
        }
    }
}

/// Width of the collapsed strip, in points.
pub const STRIP_WIDTH: f32 = 44.0;

/// A small muted section label.
fn section(ui: &mut egui::Ui, palette: &Palette, key: &str) {
    ui.add_space(8.0);
    ui.label(
        RichText::new(t(key).to_uppercase())
            .size(10.0)
            .color(palette.grey),
    );
    ui.add_space(2.0);
}

/// The tool buttons (crop and the drawing tools). Drawing is allowed while an edit runs (the
/// steps queue up), so this does not depend on "busy".
fn tool_buttons(ui: &mut egui::Ui, editor: &Editor, locked: bool, commands: &mut Vec<Command>) {
    let tools = std::iter::once((Tool::Crop, "⛶", "edit.tool_crop")).chain(
        PaintTool::ALL
            .iter()
            .map(|&p| (Tool::Paint(p), p.icon(), p.name_key())),
    );
    for (tool, icon, key) in tools {
        let selected = editor.tool == tool;
        let button = Button::selectable(selected, RichText::new(icon).size(15.0))
            .min_size(egui::vec2(28.0, 26.0));
        if ui
            .add_enabled(editor.ready() && !locked, button)
            .on_hover_text(t(key))
            .clicked()
            && !selected
        {
            commands.push(Command::Tool(tool));
        }
    }
}

/// The Effects menu button.
fn effects_menu(ui: &mut egui::Ui, ctx: &egui::Context, commands: &mut Vec<Command>) {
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

/// The settings of the active tool (straighten, effect, crop or drawing tool).
fn options(
    ui: &mut egui::Ui,
    editor: &mut Editor,
    lossless: &mut bool,
    draw: &mut DrawSettings,
    effects: &mut EffectSettings,
    palette: &Palette,
    commands: &mut Vec<Command>,
) {
    let ready = editor.ready() && !editor.busy();
    let image = editor.size().unwrap_or([1, 1]);
    let grid = editor.crop_grid(*lossless);
    // Sliders take the width of the panel (minus the number box).
    ui.spacing_mut().slider_width = (ui.available_width() - 80.0).max(60.0);
    match &mut editor.tool {
        Tool::Straighten { degrees, auto_crop } => {
            ui.label(t("edit.angle"));
            // Room for the widest value ("-45.0°"), or the row grows the panel every frame.
            let font = egui::TextStyle::Button.resolve(ui.style());
            let text_w = |s: &str| {
                ui.fonts_mut(|f| f.layout_no_wrap(s.to_owned(), font.clone(), egui::Color32::WHITE))
                    .size()
                    .x
            };
            let pad = ui.spacing().button_padding.x * 2.0;
            let gap = ui.spacing().item_spacing.x;
            let value_w = (text_w("-45.0°") + pad).max(ui.spacing().interact_size.x);
            let reserve = value_w + text_w("0") + pad + gap * 2.0 + 4.0;
            ui.spacing_mut().slider_width = (ui.available_width() - reserve).max(60.0);
            ui.horizontal(|ui| {
                ui.add(
                    egui::Slider::new(degrees, -45.0..=45.0)
                        .step_by(0.1)
                        .fixed_decimals(1)
                        .suffix("°"),
                );
                if ui.small_button("0").clicked() {
                    *degrees = 0.0;
                }
            });
            ui.checkbox(auto_crop, t("edit.auto_crop"))
                .on_hover_text(t("edit.auto_crop_hint"));
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let apply = Button::new(RichText::new(t("edit.apply")).color(palette.accent_fg))
                    .fill(palette.accent);
                if ui.add_enabled(*degrees != 0.0, apply).clicked() {
                    commands.push(Command::ApplyStraighten);
                }
                if ui.button(t("files.cancel")).clicked() {
                    commands.push(Command::CancelTool);
                }
            });
        }
        Tool::Effect(kind) => {
            let kind = *kind;
            super::effect_panel::row(ui, kind, effects, &mut editor.effect, palette, commands);
        }
        Tool::Crop => crop_row(ui, editor, lossless, palette, ready, grid, image, commands),
        Tool::Paint(tool) => {
            let tool = *tool;
            let has_selection = editor.crop.sel.is_some();
            let has_source = editor.draw.has_clone_source();
            paint_row(ui, tool, draw, palette, has_selection, has_source, commands);
        }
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
    let mut commands = Vec::new();
    let ctx = ui.ctx().clone();
    // Straightening and the effect tools own the image until applied or cancelled.
    let locked = matches!(editor.tool, Tool::Straighten { .. } | Tool::Effect(_));

    let footer = egui::Panel::bottom("edit_footer")
        .frame(egui::Frame::NONE)
        .resizable(false)
        .show_separator_line(false)
        .show(ui, |ui| {
            crate::ui::credit::panel_footer(ui, palette, *collapsed)
        });
    match footer.inner {
        crate::ui::credit::FooterClick::Settings => commands.push(Command::OpenSettings),
        crate::ui::credit::FooterClick::Help => commands.push(Command::OpenHelp),
        crate::ui::credit::FooterClick::None => {}
    }

    if *collapsed {
        ui.vertical_centered(|ui| {
            if ui
                .add(Button::new("»").min_size(egui::vec2(28.0, 24.0)))
                .on_hover_text(t("edit.panel_expand"))
                .clicked()
            {
                *collapsed = false;
            }
            ui.add_space(4.0);
            ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                .show(ui, |ui| {
                    ui.vertical_centered(|ui| tool_buttons(ui, editor, locked, &mut commands));
                });
        });
        if commands.iter().any(|c| matches!(c, Command::Tool(_))) {
            *collapsed = false;
        }
        return commands;
    }

    let ready = editor.ready() && !editor.busy();
    let (can_undo, can_redo, undo_name, redo_name) = match editor.history() {
        Some(h) => (
            h.can_undo(),
            h.can_redo(),
            h.undo_op().map(|o| t(o.name_key())),
            h.redo_op().map(|o| t(o.name_key())),
        ),
        None => (false, false, None, None),
    };
    let dirty = editor.dirty();
    let busy = editor.busy();
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
            ui.horizontal(|ui| {
                if ui
                    .add(Button::new("«").min_size(egui::vec2(28.0, 24.0)))
                    .on_hover_text(t("edit.panel_collapse"))
                    .clicked()
                {
                    *collapsed = true;
                }
                if busy {
                    ui.spinner();
                }
            });

            // File actions.
            section(ui, palette, "edit.sec_file");
            ui.horizontal_wrapped(|ui| {
                let undo_hint = match undo_name {
                    Some(n) => t_args("edit.undo_named", &[("name", &n)]),
                    None => t("edit.undo"),
                } + &format!("  {}", shortcut(&ctx, egui::Key::Z, false));
                if tool_button(ui, ready && can_undo, "↶", undo_hint) {
                    commands.push(Command::Undo);
                }
                let redo_hint = match redo_name {
                    Some(n) => t_args("edit.redo_named", &[("name", &n)]),
                    None => t("edit.redo"),
                } + &format!("  {}", shortcut(&ctx, egui::Key::Z, true));
                if tool_button(ui, ready && can_redo, "↷", redo_hint) {
                    commands.push(Command::Redo);
                }
            });
            ui.horizontal_wrapped(|ui| {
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
                    commands.push(Command::Save);
                }
                if ui
                    .add_enabled(ready, Button::new(t("edit.save_as")))
                    .on_hover_text(shortcut(&ctx, egui::Key::S, true))
                    .clicked()
                {
                    commands.push(Command::SaveAs);
                }
                if ui
                    .button(t("edit.done"))
                    .on_hover_text(t("edit.done_hint"))
                    .clicked()
                {
                    commands.push(Command::Close);
                }
            });

            // Tools.
            section(ui, palette, "edit.sec_tools");
            ui.horizontal_wrapped(|ui| tool_buttons(ui, editor, locked, &mut commands));

            // Transform.
            section(ui, palette, "edit.sec_transform");
            ui.horizontal_wrapped(|ui| {
                for (label, key, keyname, o) in [
                    ("⟲", "edit.turn_left", "L", Orientation::Rotate270),
                    ("⟳", "edit.turn_right", "R", Orientation::Rotate90),
                    ("⇆", "edit.flip_h", "H", Orientation::FlipH),
                    ("⇅", "edit.flip_v", "V", Orientation::FlipV),
                ] {
                    if tool_button(
                        ui,
                        ready && !locked,
                        label,
                        format!("{}  {keyname}", t(key)),
                    ) {
                        commands.push(Command::Turn(o));
                    }
                }
            });
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(ready && !locked, Button::new(t("edit.straighten")))
                    .on_hover_text(t("edit.straighten_hint"))
                    .clicked()
                {
                    commands.push(Command::Straighten);
                }
                if ui
                    .add_enabled(ready && !locked, Button::new(t("edit.resize")))
                    .clicked()
                {
                    commands.push(Command::Resize);
                }
            });

            // Guide grid (only on screen).
            section(ui, palette, "edit.sec_guides");
            ui.horizontal_wrapped(|ui| {
                let on = Button::selectable(draw.guide_grid, t("edit.guide_grid"))
                    .min_size(egui::vec2(0.0, 24.0));
                if ui
                    .add(on)
                    .on_hover_text(format!("{}  G", t("edit.guide_grid_hint")))
                    .clicked()
                {
                    draw.guide_grid = !draw.guide_grid;
                }
                for n in super::overlay::GUIDE_PARTS {
                    let selected = draw.guide_parts == n;
                    let b = Button::selectable(selected, n.to_string())
                        .min_size(egui::vec2(26.0, 24.0));
                    if ui
                        .add(b)
                        .on_hover_text(t_args("edit.guide_parts_hint", &[("n", &n.to_string())]))
                        .clicked()
                    {
                        draw.guide_parts = n;
                        draw.guide_grid = true;
                    }
                }
            });

            // Effects.
            section(ui, palette, "edit.sec_effects");
            ui.add_enabled_ui(ready && !locked, |ui| effects_menu(ui, &ctx, &mut commands));

            // Options of the current tool.
            section(ui, palette, "edit.sec_options");
            options(ui, editor, lossless, draw, effects, palette, &mut commands);
        });
    commands
}
