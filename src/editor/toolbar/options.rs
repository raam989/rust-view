//! The settings of crop, straighten and the drawing tools: one function per control, and
//! their arrangement in the left panel. The effect tools are in `effects.rs`, the sliders in
//! `param.rs`, the row across the top in `row.rs`.

use eframe::egui::{self, Button, RichText};

use super::param::Param;
use super::{Command, IconButton, Toolbar, effects};
use crate::editor::crop::{ASPECTS, Aspect};
use crate::editor::draw_tool::PaintTool;
use crate::editor::icons::{self, Icon};
use crate::editor::pixels::PxRect;
use crate::editor::retouch::RegionShape;
use crate::editor::{Editor, Tool};
use crate::i18n::t;
use crate::theme::Palette;
use crate::theme::{rail_color, with_rails};

fn aspect_label(a: Aspect) -> String {
    match a {
        Aspect::Free => t("edit.aspect_free"),
        Aspect::Original => t("edit.aspect_original"),
        Aspect::Ratio(w, h) => format!("{w}:{h}"),
    }
}

/// The filled button of the main action.
pub(super) fn accent_button(palette: &Palette, key: &str) -> Button<'static> {
    Button::new(RichText::new(t(key)).color(palette.accent_fg)).fill(palette.accent)
}

/// Crop ratio and its direction; the selection follows a change. Add it to a horizontal row.
pub(super) fn aspect(ui: &mut egui::Ui, bar: &mut Toolbar) {
    let image = bar.image();
    let grid = bar.editor.crop_grid(*bar.lossless);
    let editor = &mut *bar.editor;
    let before = (editor.crop.aspect, editor.crop.portrait);
    egui::ComboBox::from_id_salt("aspect")
        .width(90.0)
        .selected_text(aspect_label(editor.crop.aspect))
        .show_ui(ui, |ui| {
            for a in ASPECTS {
                ui.selectable_value(&mut editor.crop.aspect, a, aspect_label(a));
            }
        });
    let turn_icon = if editor.crop.portrait {
        Icon::Portrait
    } else {
        Icon::Rect
    };
    let name = t("edit.aspect_turn");
    if IconButton::new(turn_icon)
        .min_size(egui::vec2(28.0, ui.spacing().interact_size.y))
        .enabled(editor.crop.aspect != Aspect::Free)
        .show(ui, &name)
        .on_hover_text(name)
        .clicked()
    {
        editor.crop.portrait = !editor.crop.portrait;
    }
    if before != (editor.crop.aspect, editor.crop.portrait) {
        editor.crop.apply_ratio(image, grid);
    }
}

/// The exact X / Y / W / H of the selection: two rows of pairs (`stacked`) or one line.
pub(super) fn crop_values(ui: &mut egui::Ui, bar: &mut Toolbar, stacked: bool) {
    let image = bar.image();
    let grid = bar.editor.crop_grid(*bar.lossless);
    let grey = bar.palette.grey;
    let editor = &mut *bar.editor;
    let sel = editor.crop.px(image);
    let mut r = sel.unwrap_or(PxRect {
        x: 0,
        y: 0,
        w: image[0],
        h: image[1],
    });
    let mut changed = false;
    ui.add_enabled_ui(sel.is_some(), |ui| {
        let mut cell = |ui: &mut egui::Ui, label: &str, value: &mut usize, max: usize| {
            ui.label(RichText::new(label).color(grey));
            changed |= ui
                .add(egui::DragValue::new(value).range(0..=max).speed(1.0))
                .changed();
        };
        if stacked {
            egui::Grid::new("crop_values")
                .num_columns(4)
                .spacing([6.0, 4.0])
                .show(ui, |ui| {
                    cell(ui, "X", &mut r.x, image[0] - 1);
                    cell(ui, "Y", &mut r.y, image[1] - 1);
                    ui.end_row();
                    cell(ui, "W", &mut r.w, image[0]);
                    cell(ui, "H", &mut r.h, image[1]);
                    ui.end_row();
                });
        } else {
            cell(ui, "X", &mut r.x, image[0] - 1);
            cell(ui, "Y", &mut r.y, image[1] - 1);
            cell(ui, "W", &mut r.w, image[0]);
            cell(ui, "H", &mut r.h, image[1]);
        }
    });
    if changed && sel.is_some() {
        r.w = r.w.max(1);
        r.h = r.h.max(1);
        editor.crop.set_px(r, image, grid);
    }
}

/// The Crop button.
pub(super) fn crop_button(ui: &mut egui::Ui, bar: &mut Toolbar) {
    let selected = bar.editor.crop.px(bar.image()).is_some();
    let crop = accent_button(bar.palette, "edit.crop");
    if ui
        .add_enabled(selected, crop)
        .on_hover_text(t("edit.crop_hint"))
        .on_disabled_hover_text(t("edit.crop_hint"))
        .clicked()
    {
        bar.commands.push(Command::Crop);
    }
}

/// The "lossless crop" switch (only for files that have a block grid).
pub(super) fn lossless_checkbox(ui: &mut egui::Ui, bar: &mut Toolbar) {
    let before = *bar.lossless;
    ui.checkbox(bar.lossless, t("edit.lossless_crop"))
        .on_hover_text(t("edit.lossless_crop_hint"));
    if before != *bar.lossless && *bar.lossless {
        // Snap the current selection to the grid right away.
        let image = bar.image();
        if let Some(sel) = bar.editor.crop.px(image) {
            let g = bar.editor.crop_grid(true);
            bar.editor.crop.set_px(sel, image, g);
        }
    }
}

/// The straighten angle's "0" button.
pub(super) fn zero_angle(ui: &mut egui::Ui, bar: &mut Toolbar) {
    if let Tool::Straighten { degrees, .. } = &mut bar.editor.tool
        && ui.small_button("0").clicked()
    {
        *degrees = 0.0;
    }
}

pub(super) fn auto_crop(ui: &mut egui::Ui, bar: &mut Toolbar) {
    if let Tool::Straighten { auto_crop, .. } = &mut bar.editor.tool {
        ui.checkbox(auto_crop, t("edit.auto_crop"))
            .on_hover_text(t("edit.auto_crop_hint"));
    }
}

/// Apply of the straighten tool, enabled once the angle is not zero.
pub(super) fn apply_straighten(ui: &mut egui::Ui, bar: &mut Toolbar) {
    let turned = matches!(bar.editor.tool, Tool::Straighten { degrees, .. } if degrees != 0.0);
    let apply = accent_button(bar.palette, "edit.apply");
    if ui.add_enabled(turned, apply).clicked() {
        bar.commands.push(Command::ApplyStraighten);
    }
}

pub(super) fn cancel_button(ui: &mut egui::Ui, bar: &mut Toolbar) {
    if ui.button(t("files.cancel")).clicked() {
        bar.commands.push(Command::CancelTool);
    }
}

/// A colour picker button whose outline shows even around white.
pub(super) fn color_button(ui: &mut egui::Ui, color: &mut [u8; 3]) {
    with_rails(ui, |ui| {
        egui::color_picker::color_edit_button_srgb(ui, color);
    });
}

/// The colour picker button and the eyedropper.
pub(super) fn color_and_eyedropper(ui: &mut egui::Ui, bar: &mut Toolbar) {
    let palette = bar.palette;
    let s = &mut *bar.draw;
    color_button(ui, &mut s.color);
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
    let icon_rect = egui::Rect::from_center_size(rect.center(), egui::Vec2::splat(icons::SIZE));
    icons::paint(ui.painter(), icon_rect, Icon::Eyedropper, ink);
    if response
        .on_hover_text(t("edit.eyedropper"))
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
    {
        s.picking = !s.picking;
    }
}

/// A swatch for every recently used colour.
pub(super) fn recent_colors(ui: &mut egui::Ui, bar: &mut Toolbar) {
    let border = rail_color(ui.visuals());
    for c in bar.draw.recent.clone() {
        let (rect, response) = ui.allocate_exact_size(egui::vec2(16.0, 16.0), egui::Sense::click());
        ui.painter()
            .rect_filled(rect, 3.0, egui::Color32::from_rgb(c[0], c[1], c[2]));
        ui.painter().rect_stroke(
            rect,
            3.0,
            egui::Stroke::new(1.0, border),
            egui::StrokeKind::Inside,
        );
        if response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
        {
            bar.draw.color = c;
        }
    }
}

pub(super) fn fill_checkbox(ui: &mut egui::Ui, bar: &mut Toolbar) {
    ui.checkbox(&mut bar.draw.fill, t("edit.fill"));
}

/// The font list; `truncate`: a long name is cut instead of widening the button.
pub(super) fn font_combo(ui: &mut egui::Ui, bar: &mut Toolbar, width: f32, truncate: bool) {
    let s = &mut *bar.draw;
    if s.font.is_empty() {
        s.font = crate::fonts::default_family();
    }
    let mut combo = egui::ComboBox::from_id_salt("font")
        .width(width)
        .selected_text(s.font.clone())
        .height(400.0);
    if truncate {
        combo = combo.truncate();
    }
    combo.show_ui(ui, |ui| {
        for f in crate::fonts::families() {
            ui.selectable_value(&mut s.font, f.clone(), f);
        }
    });
}

/// Font size and bold. Add it to a horizontal row.
pub(super) fn size_and_bold(ui: &mut egui::Ui, bar: &mut Toolbar) {
    ui.add(
        egui::DragValue::new(&mut bar.draw.font_size)
            .range(4.0..=2000.0)
            .speed(1.0)
            .suffix(" px"),
    );
    ui.toggle_value(&mut bar.draw.bold, RichText::new("B"))
        .on_hover_text(t("edit.bold"));
}

/// The text's background switch and its colour. Add it to a horizontal row.
pub(super) fn text_background(ui: &mut egui::Ui, bar: &mut Toolbar) {
    let s = &mut *bar.draw;
    ui.checkbox(&mut s.text_background, t("edit.background"));
    if s.text_background {
        color_button(ui, &mut s.background);
    }
}

/// Rectangle or ellipse for pixelate and blur. Add it to a horizontal row.
pub(super) fn region_shapes(ui: &mut egui::Ui, bar: &mut Toolbar) {
    for (shape, icon, key) in [
        (RegionShape::Rect, Icon::Rect, "edit.shape_rect"),
        (RegionShape::Ellipse, Icon::Ellipse, "edit.shape_ellipse"),
    ] {
        let name = t(key);
        let button = IconButton::new(icon)
            .selected(bar.draw.region_shape == shape)
            .show(ui, &name);
        if button.on_hover_text(name).clicked() {
            bar.draw.region_shape = shape;
        }
    }
}

/// Apply of pixelate / blur, enabled with a selection.
pub(super) fn apply_region(ui: &mut egui::Ui, bar: &mut Toolbar) {
    let apply = accent_button(bar.palette, "edit.apply");
    if ui
        .add_enabled(bar.editor.crop.sel.is_some(), apply)
        .on_hover_text("↩")
        .clicked()
    {
        bar.commands.push(Command::ApplyRegion);
    }
}

/// The text that says how to use the active tool, where there is one.
pub(super) fn hint_key(editor: &Editor) -> Option<&'static str> {
    Some(match editor.tool {
        Tool::Crop => "edit.crop_hint",
        Tool::Straighten { .. } | Tool::Effect(_) => return None,
        Tool::Paint(tool) => match tool {
            PaintTool::Line | PaintTool::Arrow => "edit.hint_line",
            PaintTool::Rect | PaintTool::Ellipse => "edit.hint_shape",
            PaintTool::Text => "edit.hint_text",
            PaintTool::Pixelate | PaintTool::Blur => "edit.hint_region",
            PaintTool::Clone if editor.draw.has_clone_source() => "edit.hint_clone_ready",
            PaintTool::Clone => "edit.hint_clone",
            PaintTool::Heal => "edit.hint_heal",
            PaintTool::Erase => "edit.hint_erase",
            PaintTool::Brush => return None,
        },
    })
}

// ----- The left panel -----

/// The crop settings: ratio, direction, exact values, apply.
fn crop_column(ui: &mut egui::Ui, bar: &mut Toolbar) {
    let grid_possible = bar.editor.plan().is_some();
    ui.add_enabled_ui(bar.ready(), |ui| {
        ui.label(t("edit.aspect"));
        ui.horizontal(|ui| aspect(ui, bar));
        ui.add_space(4.0);
        crop_values(ui, bar, true);
        ui.add_space(4.0);
        crop_button(ui, bar);
        if grid_possible {
            ui.add_space(4.0);
            lossless_checkbox(ui, bar);
        }
    });
}

/// Colour button, eyedropper, recent colours and opacity.
fn color_column(ui: &mut egui::Ui, bar: &mut Toolbar) {
    ui.label(t("edit.color"));
    ui.horizontal_wrapped(|ui| {
        color_and_eyedropper(ui, bar);
        recent_colors(ui, bar);
    });
    ui.add_space(4.0);
    Param::Opacity.stacked(ui, bar);
}

fn hint(ui: &mut egui::Ui, bar: &Toolbar) {
    if let Some(key) = hint_key(bar.editor) {
        let text = RichText::new(t(key)).small().color(bar.palette.grey);
        ui.add(egui::Label::new(text).wrap());
    }
}

/// The settings of a drawing tool.
fn paint_column(ui: &mut egui::Ui, tool: PaintTool, bar: &mut Toolbar) {
    match tool {
        PaintTool::Brush => {
            color_column(ui, bar);
            ui.add_space(6.0);
            Param::Width.stacked(ui, bar);
        }
        PaintTool::Line | PaintTool::Arrow | PaintTool::Rect | PaintTool::Ellipse => {
            color_column(ui, bar);
            ui.add_space(6.0);
            let shape = bar.shape_tool();
            if !(shape && bar.draw.fill) {
                Param::Width.stacked(ui, bar);
            }
            if shape {
                fill_checkbox(ui, bar);
            }
            ui.add_space(6.0);
            hint(ui, bar);
        }
        PaintTool::Text => {
            if bar.draw.font.is_empty() {
                bar.draw.font = crate::fonts::default_family();
            }
            ui.label(t("edit.font"));
            font_combo(ui, bar, 190.0, false);
            ui.horizontal(|ui| size_and_bold(ui, bar));
            ui.add_space(6.0);
            color_column(ui, bar);
            ui.add_space(6.0);
            ui.horizontal(|ui| text_background(ui, bar));
            ui.add_space(6.0);
            hint(ui, bar);
        }
        PaintTool::Pixelate | PaintTool::Blur => {
            ui.label(t("edit.region_shape"));
            ui.horizontal(|ui| region_shapes(ui, bar));
            ui.add_space(4.0);
            if tool == PaintTool::Pixelate {
                Param::Block.stacked(ui, bar);
            } else {
                Param::Blur.stacked(ui, bar);
            }
            apply_region(ui, bar);
            ui.add_space(6.0);
            hint(ui, bar);
        }
        PaintTool::Clone | PaintTool::Heal | PaintTool::Erase => {
            Param::BrushSize.stacked(ui, bar);
            ui.add_space(6.0);
            hint(ui, bar);
        }
    }
}

/// The settings of the active tool (straighten, effect, crop or drawing tool).
pub(super) fn show(ui: &mut egui::Ui, bar: &mut Toolbar) {
    // Sliders take the width of the panel (minus the number box).
    ui.spacing_mut().slider_width = (ui.available_width() - 80.0).max(60.0);
    match bar.editor.tool {
        Tool::Straighten { .. } => {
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
                Param::Angle.add(ui, bar);
                zero_angle(ui, bar);
            });
            auto_crop(ui, bar);
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                apply_straighten(ui, bar);
                cancel_button(ui, bar);
            });
        }
        Tool::Effect(kind) => effects::column(ui, kind, bar),
        Tool::Crop => crop_column(ui, bar),
        Tool::Paint(tool) => paint_column(ui, tool, bar),
    }
}
