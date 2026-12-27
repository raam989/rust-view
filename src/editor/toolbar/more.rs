//! The More window: the options that the top row has no room for. It is a window and not a
//! menu, because a menu would close on a click into a list or colour picker inside it.

use eframe::egui::{self, Align2, Rect, pos2};

use super::param::Param;
use super::row::Control;
use super::{Toolbar, effects, options};
use crate::editor::Tool;
use crate::i18n::t;

/// Width of the window's content, in points.
const WIDTH: f32 = 230.0;

/// Whether two tools are the same one (the straighten angle may differ).
fn same_tool(a: Tool, b: Tool) -> bool {
    match (a, b) {
        (Tool::Straighten { .. }, Tool::Straighten { .. }) => true,
        _ => a == b,
    }
}

/// The More button of the row; returns where it is.
pub(super) fn button(ui: &mut egui::Ui, bar: &mut Toolbar) -> Rect {
    let tool = bar.editor.tool;
    let open = bar.editor.more.is_some_and(|t| same_tool(t, tool));
    let response = ui.add(egui::Button::selectable(open, t("edit.more")).frame_when_inactive(true));
    if response.clicked() {
        bar.editor.more = (!open).then_some(tool);
    }
    response.rect
}

/// Shows the window if it is open for the active tool. `button`: where the More button is
/// (`None`: everything fits, so there is no window); `hidden`: what the row does not show.
pub(super) fn window(
    ctx: &egui::Context,
    bar: &mut Toolbar,
    button: Option<Rect>,
    hidden: &[Control],
) {
    let tool = bar.editor.tool;
    let (Some(button), true) = (button, bar.editor.more.is_some_and(|t| same_tool(t, tool))) else {
        bar.editor.more = None;
        return;
    };
    let mut open = true;
    let below = pos2(button.right(), button.bottom() + 8.0);
    let height = (ctx.content_rect().bottom() - below.y - 60.0).max(120.0);
    egui::Window::new(t("edit.more_title"))
        .id(egui::Id::unique("edit_more"))
        .collapsible(false)
        .resizable(false)
        .pivot(Align2::RIGHT_TOP)
        .fixed_pos(below)
        .open(&mut open)
        .show(ctx, |ui| {
            ui.set_width(WIDTH);
            egui::ScrollArea::vertical()
                .max_height(height)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
                    ui.spacing_mut().slider_width = WIDTH - 80.0;
                    for &control in hidden {
                        stacked(ui, bar, control);
                        ui.add_space(4.0);
                    }
                });
        });
    if !open {
        bar.editor.more = None;
    }
}

/// A control with its label above it, as in the left panel.
fn stacked(ui: &mut egui::Ui, bar: &mut Toolbar, control: Control) {
    let ready = bar.ready();
    match control {
        Control::Aspect => {
            ui.add_enabled_ui(ready, |ui| {
                ui.label(t("edit.aspect"));
                ui.horizontal(|ui| options::aspect(ui, bar));
            });
        }
        Control::CropValues => {
            ui.add_enabled_ui(ready, |ui| options::crop_values(ui, bar, true));
        }
        Control::Slider(p) => {
            ui.add_enabled_ui(p.enabled(bar), |ui| {
                ui.label(t(p.label_key()));
                ui.horizontal(|ui| {
                    // Room for the "0" button beside the slider.
                    if matches!(p, Param::Angle | Param::WmRotation) {
                        ui.spacing_mut().slider_width -= 24.0;
                    }
                    p.add(ui, bar);
                    match p {
                        Param::Angle => options::zero_angle(ui, bar),
                        Param::WmRotation => effects::wm_zero_rotation(ui, bar),
                        _ => {}
                    }
                });
            });
        }
        Control::Color => {
            ui.label(t("edit.color"));
            ui.horizontal(|ui| options::color_and_eyedropper(ui, bar));
        }
        Control::Recent => {
            ui.horizontal_wrapped(|ui| options::recent_colors(ui, bar));
        }
        Control::Font => {
            ui.label(t("edit.font"));
            options::font_combo(ui, bar, WIDTH - 20.0, true);
        }
        Control::SizeBold => {
            ui.horizontal(|ui| options::size_and_bold(ui, bar));
        }
        Control::Background => {
            ui.horizontal(|ui| options::text_background(ui, bar));
        }
        Control::Shape => {
            ui.label(t("edit.region_shape"));
            ui.horizontal(|ui| options::region_shapes(ui, bar));
        }
        Control::Colors => {
            ui.label(t("edit.colors"));
            effects::depth_colors(ui, bar);
        }
        Control::WmKind => {
            ui.horizontal(|ui| effects::wm_kind(ui, bar));
        }
        Control::WmContent => {
            if bar.effects.wm_image {
                ui.horizontal_wrapped(|ui| effects::wm_image(ui, bar));
            } else {
                effects::wm_text(ui, bar, f32::INFINITY);
            }
        }
        Control::WmFont => effects::wm_font(ui, bar, WIDTH - 20.0, true),
        Control::WmStyle | Control::WmPlace => {
            ui.horizontal(|ui| control.row(ui, bar, WIDTH));
        }
        // Single widgets look the same in both places.
        Control::Lossless | Control::AutoCrop | Control::Fill | Control::Dither => {
            control.row(ui, bar, WIDTH);
        }
    }
}
