//! The options of the effect tools: one function per control, and their arrangement in the
//! left panel (sliders, "Original", Apply, Cancel).

use eframe::egui::{self, Button, RichText};

use super::options::{accent_button, cancel_button};
use super::param::Param;
use super::{Command, IconButton, Toolbar};
use crate::editor::effect_tool::{DEPTH_CHOICES, Logo};
use crate::editor::effects::EffectKind;
use crate::editor::effects::watermark::Placement;
use crate::editor::icons::Icon;
use crate::i18n::t;
use crate::theme::Palette;

/// The list of colour counts.
pub(super) fn depth_colors(ui: &mut egui::Ui, bar: &mut Toolbar) {
    let label = |n: u16| {
        if n == 2 {
            t("edit.colors_bw")
        } else {
            n.to_string()
        }
    };
    let colors = &mut bar.effects.depth_colors;
    egui::ComboBox::from_id_salt("depth_colors")
        .width(120.0)
        .selected_text(label(*colors))
        .show_ui(ui, |ui| {
            for n in DEPTH_CHOICES {
                ui.selectable_value(colors, n, label(n));
            }
        });
}

pub(super) fn dither(ui: &mut egui::Ui, bar: &mut Toolbar) {
    ui.checkbox(&mut bar.effects.depth_dither, t("edit.dither"))
        .on_hover_text(t("edit.dither_hint"));
}

/// Width of the Reset button.
pub(super) const RESET_WIDTH: f32 = 28.0;

pub(super) fn reset_button(ui: &mut egui::Ui, kind: EffectKind, bar: &mut Toolbar) {
    let name = t("edit.reset");
    let size = egui::vec2(RESET_WIDTH, ui.spacing().interact_size.y);
    if IconButton::new(Icon::Reset)
        .min_size(size)
        .show(ui, &name)
        .on_hover_text(name)
        .clicked()
    {
        bar.effects.reset(kind);
    }
}

/// While the button is held, the unchanged image shows.
pub(super) fn original_button(ui: &mut egui::Ui, bar: &mut Toolbar) {
    let original = ui
        .button(t("edit.original"))
        .on_hover_text(t("edit.original_hint"));
    let held = original.is_pointer_button_down_on();
    let state = &mut bar.editor.effect;
    if held != state.show_original {
        state.show_original = held;
        ui.ctx().request_repaint();
    }
}

/// Apply of an effect, enabled when the settings change something.
pub(super) fn apply_effect(ui: &mut egui::Ui, kind: EffectKind, bar: &mut Toolbar) {
    let neutral = bar
        .effects
        .effect(kind, Some(&bar.editor.effect.logo))
        .is_neutral();
    let apply = accent_button(bar.palette, "edit.apply");
    if ui.add_enabled(!neutral, apply).clicked() {
        bar.commands.push(Command::ApplyEffect);
    }
}

/// Text or image watermark. Add it to a horizontal row.
pub(super) fn wm_kind(ui: &mut egui::Ui, bar: &mut Toolbar) {
    ui.selectable_value(&mut bar.effects.wm_image, false, t("edit.wm_text"));
    ui.selectable_value(&mut bar.effects.wm_image, true, t("edit.wm_image"));
}

/// The button that picks the image file, and the file's name. Add it to a horizontal row.
pub(super) fn wm_image(ui: &mut egui::Ui, bar: &mut Toolbar) {
    if ui.button(t("edit.wm_choose")).clicked() {
        bar.commands.push(Command::PickWatermarkImage);
    }
    image_status(
        ui,
        &bar.effects.wm_image_path,
        &bar.editor.effect.logo,
        bar.palette,
    );
}

pub(super) fn wm_text(ui: &mut egui::Ui, bar: &mut Toolbar, width: f32) {
    ui.add(
        egui::TextEdit::singleline(&mut bar.effects.wm_text)
            .hint_text(t("edit.wm_text_hint"))
            .desired_width(width),
    );
}

pub(super) fn wm_font(ui: &mut egui::Ui, bar: &mut Toolbar, width: f32, truncate: bool) {
    let s = &mut *bar.effects;
    let mut combo = egui::ComboBox::from_id_salt("wm_font")
        .width(width)
        .selected_text(if s.wm_font.is_empty() {
            crate::fonts::default_family()
        } else {
            s.wm_font.clone()
        });
    if truncate {
        combo = combo.truncate();
    }
    combo.show_ui(ui, |ui| {
        for f in crate::fonts::families() {
            ui.selectable_value(&mut s.wm_font, f.clone(), f);
        }
    });
}

/// Bold and colour of the watermark text. Add it to a horizontal row.
pub(super) fn wm_style(ui: &mut egui::Ui, bar: &mut Toolbar) {
    ui.toggle_value(&mut bar.effects.wm_bold, egui::RichText::new("B"))
        .on_hover_text(t("edit.bold"));
    super::options::color_button(ui, &mut bar.effects.wm_color);
}

pub(super) fn wm_zero_rotation(ui: &mut egui::Ui, bar: &mut Toolbar) {
    if ui.small_button("0").clicked() {
        bar.effects.wm_rotation = 0.0;
    }
}

/// The 3x3 anchor grid and the free ("custom") place. Add it to a horizontal row.
pub(super) fn wm_place(ui: &mut egui::Ui, bar: &mut Toolbar) {
    let palette = bar.palette;
    let s = &mut *bar.effects;
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(2.0, 2.0);
        for row in 0..3u8 {
            ui.horizontal(|ui| {
                for col in 0..3u8 {
                    let n = row * 3 + col;
                    let selected = s.wm_placement == Placement::Anchor(n);
                    let (rect, response) =
                        ui.allocate_exact_size(egui::vec2(18.0, 14.0), egui::Sense::click());
                    let fill = if selected {
                        palette.accent
                    } else if response.hovered() {
                        palette.control
                    } else {
                        palette.panel
                    };
                    ui.painter().rect_filled(rect, 2.0, fill);
                    ui.painter().rect_stroke(
                        rect,
                        2.0,
                        egui::Stroke::new(1.0, palette.border),
                        egui::StrokeKind::Inside,
                    );
                    if response.on_hover_text(t("edit.wm_anchor")).clicked() {
                        s.wm_placement = Placement::Anchor(n);
                    }
                }
            });
        }
    });
    let custom = matches!(s.wm_placement, Placement::Custom { .. });
    if ui
        .add(Button::selectable(custom, t("edit.wm_custom")))
        .on_hover_text(t("edit.wm_custom_hint"))
        .clicked()
        && !custom
    {
        // From where it is now.
        s.wm_placement = match bar.editor.effect.frame {
            Some((placed, img)) => Placement::Custom {
                x: placed.centre[0] / img[0] as f32,
                y: placed.centre[1] / img[1] as f32,
            },
            None => Placement::Custom { x: 0.5, y: 0.5 },
        }
        .sanitized();
    }
}

// ----- The left panel -----

/// The settings of an effect tool.
pub(super) fn column(ui: &mut egui::Ui, kind: EffectKind, bar: &mut Toolbar) {
    let params: &[Param] = match kind {
        EffectKind::Watermark => return watermark_column(ui, bar),
        EffectKind::Adjust => &[
            Param::Brightness,
            Param::Contrast,
            Param::Gamma,
            Param::Saturation,
        ],
        EffectKind::Sharpen => &[Param::Amount, Param::SharpenRadius],
        EffectKind::Blur => &[Param::BlurRadius],
        EffectKind::ColorDepth => {
            ui.label(t("edit.colors"));
            depth_colors(ui, bar);
            dither(ui, bar);
            &[]
        }
    };
    for param in params {
        param.stacked(ui, bar);
    }
    tail(ui, kind, bar);
}

/// Reset, "Original", Apply and Cancel.
fn tail(ui: &mut egui::Ui, kind: EffectKind, bar: &mut Toolbar) {
    ui.add_space(6.0);
    ui.horizontal_wrapped(|ui| {
        reset_button(ui, kind, bar);
        original_button(ui, bar);
    });
    ui.horizontal_wrapped(|ui| {
        apply_effect(ui, kind, bar);
        cancel_button(ui, bar);
    });
}

/// The watermark's options: what it says, how big and how visible, where it goes.
fn watermark_column(ui: &mut egui::Ui, bar: &mut Toolbar) {
    ui.horizontal(|ui| wm_kind(ui, bar));
    if bar.effects.wm_image {
        ui.horizontal_wrapped(|ui| wm_image(ui, bar));
    } else {
        wm_text(ui, bar, f32::INFINITY);
        wm_font(ui, bar, 170.0, false);
        ui.horizontal(|ui| wm_style(ui, bar));
    }
    ui.add_space(4.0);
    Param::WmSize.stacked(ui, bar);
    Param::WmOpacity.stacked(ui, bar);
    ui.add_enabled_ui(Param::WmMargin.enabled(bar), |ui| {
        Param::WmMargin.stacked(ui, bar);
    });
    ui.label(t("edit.wm_rotation"));
    ui.horizontal(|ui| {
        Param::WmRotation.add(ui, bar);
        wm_zero_rotation(ui, bar);
    });
    ui.add_space(4.0);
    ui.horizontal(|ui| wm_place(ui, bar));
    tail(ui, EffectKind::Watermark, bar);
}

/// The chosen image file's name, or why it cannot be used.
fn image_status(ui: &mut egui::Ui, path: &str, logo: &Logo, palette: &Palette) {
    if path.is_empty() {
        ui.label(RichText::new(t("edit.wm_no_image")).color(palette.grey));
        return;
    }
    let name = crate::files::name_of(std::path::Path::new(path));
    if logo.failed && logo.path == path {
        ui.label(RichText::new(t("edit.wm_load_failed")).color(palette.danger));
    }
    ui.label(name).on_hover_text(path);
    if logo.is_loading() {
        ui.spinner();
    }
}
