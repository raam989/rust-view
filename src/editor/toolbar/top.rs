//! The panel across the top: two rows of constant height. The first holds the groups of
//! buttons, the second the options of the active tool.

use eframe::egui::{self, Align, Layout, Sense, UiBuilder};

use super::narrow::{self, Level, Widths};
use super::{Command, IconButton, Toolbar, groups, row as options_row};
use crate::editor::icons::Icon;
use crate::i18n::t;
use crate::ui::credit;

/// Height of one row, the space between them and above / below them, in points.
pub(super) const ROW: f32 = 28.0;
pub(super) const GAP: f32 = 4.0;
pub(super) const MARGIN_Y: i8 = 6;

pub(super) fn show(ui: &mut egui::Ui, bar: &mut Toolbar) {
    ui.spacing_mut().item_spacing = egui::vec2(4.0, GAP);
    row(ui, Layout::right_to_left(Align::Center), |ui| {
        right_side(ui, bar);
        let level = narrow::level(&Widths::measure(ui), ui.available_width());
        if level >= Level::Compact {
            narrow::menu_button(ui, bar, level);
        }
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            left_side(ui, bar, level);
        });
    });
    row(ui, Layout::left_to_right(Align::Center), |ui| {
        options_row::show(ui, bar);
    });
}

/// A row of exactly `ROW` points, whatever is in it, so the image below never moves.
fn row(ui: &mut egui::Ui, layout: Layout, content: impl FnOnce(&mut egui::Ui)) {
    let size = egui::vec2(ui.available_width(), ROW);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let mut child = ui.new_child(UiBuilder::new().max_rect(rect).layout(layout));
    content(&mut child);
}

/// Help, Settings, the panel switch, a new version, Done and Save, from the right edge.
fn right_side(ui: &mut egui::Ui, bar: &mut Toolbar) {
    let quiet = |icon| IconButton::new(icon).frame_when_inactive(false);
    let help = credit::help_hint();
    if quiet(Icon::Help)
        .show(ui, &help)
        .on_hover_text(help)
        .clicked()
    {
        bar.commands.push(Command::OpenHelp);
    }
    let settings = credit::settings_hint(ui.ctx());
    if quiet(Icon::Settings)
        .show(ui, &settings)
        .on_hover_text(settings)
        .clicked()
    {
        bar.commands.push(Command::OpenSettings);
    }
    let to_left = t("edit.panel_to_left");
    if quiet(Icon::PanelLeft)
        .show(ui, &to_left)
        .on_hover_text(to_left)
        .clicked()
    {
        bar.commands.push(Command::SwitchPanel);
    }
    credit::update_icon(ui, bar.palette);
    ui.add_space(6.0);
    groups::done(ui, bar);
    ui.add_space(6.0);
    groups::save_as_menu(ui, bar);
    ui.spacing_mut().item_spacing.x = 1.0;
    groups::save(ui, bar);
    ui.spacing_mut().item_spacing.x = 4.0;
    ui.add_space(6.0);
}

/// The other groups. Scrolls sideways when even the smallest level does not fit.
fn left_side(ui: &mut egui::Ui, bar: &mut Toolbar, level: Level) {
    ui.style_mut().always_scroll_the_only_direction = true;
    egui::ScrollArea::horizontal()
        .id_salt("edit_top_row")
        .auto_shrink([false, false])
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
        .show(ui, |ui| {
            ui.horizontal_centered(|ui| {
                let icons = level >= Level::Icons;
                groups::undo_redo(ui, bar);
                ui.separator();
                groups::tool_buttons(ui, bar);
                if level < Level::Compact {
                    ui.separator();
                    groups::turn_flip(ui, bar);
                    groups::straighten_resize(ui, bar, icons);
                    ui.separator();
                    groups::guide_grid(ui, bar, icons);
                }
                if level < Level::Minimal {
                    ui.separator();
                    groups::effects_menu(ui, bar);
                }
            });
        });
}
