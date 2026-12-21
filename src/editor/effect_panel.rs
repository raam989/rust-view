//! The options of the effect tools (in the left panel): sliders, "Original", Apply, Cancel.

use eframe::egui::{self, Button, RichText, Slider};

use super::effect_tool::Logo;
use super::effect_tool::{DEPTH_CHOICES, EffectSettings, EffectState};
use super::effects::EffectKind;
use super::effects::watermark::Placement;
use super::toolbar::Command;
use crate::i18n::t;
use crate::theme::Palette;

/// A label and a slider.
fn slider<N: egui::emath::Numeric>(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut N,
    range: std::ops::RangeInclusive<N>,
    configure: impl FnOnce(Slider<'_>) -> Slider<'_>,
) {
    ui.label(label);
    ui.add(configure(Slider::new(value, range)));
}

pub fn row(
    ui: &mut egui::Ui,
    kind: EffectKind,
    settings: &mut EffectSettings,
    state: &mut EffectState,
    palette: &Palette,
    commands: &mut Vec<Command>,
) {
    if kind == EffectKind::Watermark {
        watermark(ui, settings, state, palette, commands);
        return;
    }
    match kind {
        EffectKind::Watermark => {}
        EffectKind::Adjust => {
            slider(
                ui,
                &t("edit.brightness"),
                &mut settings.brightness,
                -100..=100,
                |s| s,
            );
            slider(
                ui,
                &t("edit.contrast"),
                &mut settings.contrast,
                -100..=100,
                |s| s,
            );
            slider(ui, &t("edit.gamma"), &mut settings.gamma, 0.1..=5.0, |s| {
                s.logarithmic(true).fixed_decimals(2)
            });
            slider(
                ui,
                &t("edit.saturation"),
                &mut settings.saturation,
                -100..=100,
                |s| s,
            );
        }
        EffectKind::Sharpen => {
            slider(
                ui,
                &t("edit.amount"),
                &mut settings.sharpen_amount,
                0..=500,
                |s| s.suffix("%"),
            );
            slider(
                ui,
                &t("edit.radius"),
                &mut settings.sharpen_radius,
                0.5..=10.0,
                |s| s.fixed_decimals(1).suffix(" px"),
            );
        }
        EffectKind::Blur => {
            slider(
                ui,
                &t("edit.radius"),
                &mut settings.blur_radius,
                0.5..=50.0,
                |s| s.logarithmic(true).fixed_decimals(1).suffix(" px"),
            );
        }
        EffectKind::ColorDepth => {
            ui.label(t("edit.colors"));
            let label = |n: u16| {
                if n == 2 {
                    t("edit.colors_bw")
                } else {
                    n.to_string()
                }
            };
            egui::ComboBox::from_id_salt("depth_colors")
                .width(120.0)
                .selected_text(label(settings.depth_colors))
                .show_ui(ui, |ui| {
                    for n in DEPTH_CHOICES {
                        ui.selectable_value(&mut settings.depth_colors, n, label(n));
                    }
                });
            ui.checkbox(&mut settings.depth_dither, t("edit.dither"))
                .on_hover_text(t("edit.dither_hint"));
        }
    }
    tail(ui, kind, settings, state, palette, commands);
}

/// Reset, "Original", Apply and Cancel.
fn tail(
    ui: &mut egui::Ui,
    kind: EffectKind,
    settings: &mut EffectSettings,
    state: &mut EffectState,
    palette: &Palette,
    commands: &mut Vec<Command>,
) {
    ui.add_space(6.0);
    ui.horizontal_wrapped(|ui| {
        if ui
            .small_button("↺")
            .on_hover_text(t("edit.reset"))
            .clicked()
        {
            settings.reset(kind);
        }
        let original = ui
            .button(t("edit.original"))
            .on_hover_text(t("edit.original_hint"));
        let held = original.is_pointer_button_down_on();
        if held != state.show_original {
            state.show_original = held;
            ui.ctx().request_repaint();
        }
    });
    ui.horizontal_wrapped(|ui| {
        let neutral = settings.effect(kind, Some(&state.logo)).is_neutral();
        let apply = Button::new(RichText::new(t("edit.apply")).color(palette.accent_fg))
            .fill(palette.accent);
        if ui.add_enabled(!neutral, apply).clicked() {
            commands.push(Command::ApplyEffect);
        }
        if ui.button(t("files.cancel")).clicked() {
            commands.push(Command::CancelTool);
        }
    });
}

/// The watermark's options: what it says, how big and how visible, where it goes.
fn watermark(
    ui: &mut egui::Ui,
    s: &mut EffectSettings,
    state: &mut EffectState,
    palette: &Palette,
    commands: &mut Vec<Command>,
) {
    ui.horizontal(|ui| {
        ui.selectable_value(&mut s.wm_image, false, t("edit.wm_text"));
        ui.selectable_value(&mut s.wm_image, true, t("edit.wm_image"));
    });
    if s.wm_image {
        ui.horizontal_wrapped(|ui| {
            if ui.button(t("edit.wm_choose")).clicked() {
                commands.push(Command::PickWatermarkImage);
            }
            image_status(ui, &s.wm_image_path, &state.logo, palette);
        });
    } else {
        ui.add(
            egui::TextEdit::singleline(&mut s.wm_text)
                .hint_text(t("edit.wm_text_hint"))
                .desired_width(f32::INFINITY),
        );
        egui::ComboBox::from_id_salt("wm_font")
            .width(170.0)
            .selected_text(if s.wm_font.is_empty() {
                crate::fonts::default_family()
            } else {
                s.wm_font.clone()
            })
            .show_ui(ui, |ui| {
                for f in crate::fonts::families() {
                    ui.selectable_value(&mut s.wm_font, f.clone(), f);
                }
            });
        ui.horizontal(|ui| {
            ui.toggle_value(&mut s.wm_bold, egui::RichText::new("B"))
                .on_hover_text(t("edit.bold"));
            egui::color_picker::color_edit_button_srgb(ui, &mut s.wm_color);
        });
    }
    ui.add_space(4.0);
    if s.wm_image {
        slider(
            ui,
            &t("edit.wm_size"),
            &mut s.wm_image_size,
            1.0..=100.0,
            |x| x.fixed_decimals(0).suffix(" %"),
        );
    } else {
        slider(
            ui,
            &t("edit.wm_size"),
            &mut s.wm_text_size,
            1.0..=50.0,
            |x| x.fixed_decimals(1).suffix(" %"),
        );
    }
    slider(ui, &t("edit.opacity"), &mut s.wm_opacity, 1..=100, |x| {
        x.suffix(" %")
    });
    let anchored = matches!(s.wm_placement, Placement::Anchor(_));
    ui.add_enabled_ui(anchored, |ui| {
        slider(
            ui,
            &t("edit.wm_margin"),
            &mut s.wm_margin,
            0.0..=20.0,
            |x| x.fixed_decimals(1).suffix(" %"),
        );
    });
    ui.label(t("edit.wm_rotation"));
    ui.horizontal(|ui| {
        ui.add(
            Slider::new(&mut s.wm_rotation, -180.0..=180.0)
                .step_by(1.0)
                .fixed_decimals(0)
                .suffix("°"),
        );
        if ui.small_button("0").clicked() {
            s.wm_rotation = 0.0;
        }
    });
    ui.add_space(4.0);
    // The 3x3 anchor grid and the free ("custom") place.
    ui.horizontal(|ui| {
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
            s.wm_placement = match state.frame {
                Some((placed, img)) => Placement::Custom {
                    x: placed.centre[0] / img[0] as f32,
                    y: placed.centre[1] / img[1] as f32,
                },
                None => Placement::Custom { x: 0.5, y: 0.5 },
            }
            .sanitized();
        }
    });
    tail(ui, EffectKind::Watermark, s, state, palette, commands);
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
