//! The panel on the left: the footer, then either the collapsed strip of tool icons or the
//! sections in a scroll area.

use eframe::egui::{self, RichText};

use super::{Command, IconButton, Toolbar, groups, options};
use crate::editor::icons::Icon;
use crate::i18n::t;
use crate::theme::Palette;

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

/// Draws the panel contents; see [`super::show`] for `collapsed`.
pub(super) fn show(ui: &mut egui::Ui, bar: &mut Toolbar, collapsed: &mut bool) {
    let palette = bar.palette;

    let footer = egui::Panel::bottom("edit_footer")
        .frame(egui::Frame::NONE)
        .resizable(false)
        .show_separator_line(false)
        .show(ui, |ui| {
            crate::ui::credit::panel_footer(ui, palette, *collapsed)
        });
    match footer.inner {
        crate::ui::credit::FooterClick::Settings => bar.commands.push(Command::OpenSettings),
        crate::ui::credit::FooterClick::Help => bar.commands.push(Command::OpenHelp),
        crate::ui::credit::FooterClick::SwitchPanel => bar.commands.push(Command::SwitchPanel),
        crate::ui::credit::FooterClick::None => {}
    }

    if *collapsed {
        ui.vertical_centered(|ui| {
            let name = t("edit.panel_expand");
            if IconButton::new(Icon::Expand)
                .show(ui, &name)
                .on_hover_text(name)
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
                    ui.vertical_centered(|ui| groups::tool_buttons(ui, bar));
                });
        });
        if bar.commands.iter().any(|c| matches!(c, Command::Tool(_))) {
            *collapsed = false;
        }
        return;
    }

    let busy = bar.editor.busy();
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
            ui.horizontal(|ui| {
                let name = t("edit.panel_collapse");
                if IconButton::new(Icon::Collapse)
                    .show(ui, &name)
                    .on_hover_text(name)
                    .clicked()
                {
                    *collapsed = true;
                }
                let name = t("edit.panel_to_top");
                if IconButton::new(Icon::PanelTop)
                    .show(ui, &name)
                    .on_hover_text(name)
                    .clicked()
                {
                    bar.commands.push(Command::SwitchPanel);
                }
                if busy {
                    ui.spinner();
                }
            });

            // File actions.
            section(ui, palette, "edit.sec_file");
            ui.horizontal_wrapped(|ui| groups::undo_redo(ui, bar));
            ui.horizontal_wrapped(|ui| groups::save_done(ui, bar));

            // Tools.
            section(ui, palette, "edit.sec_tools");
            ui.horizontal_wrapped(|ui| groups::tool_buttons(ui, bar));

            // Transform.
            section(ui, palette, "edit.sec_transform");
            ui.horizontal_wrapped(|ui| groups::turn_flip(ui, bar));
            ui.horizontal_wrapped(|ui| groups::straighten_resize(ui, bar, false));

            // Guide grid (only on screen).
            section(ui, palette, "edit.sec_guides");
            ui.horizontal_wrapped(|ui| groups::guide_grid(ui, bar, false));

            // Effects.
            section(ui, palette, "edit.sec_effects");
            groups::effects_menu(ui, bar);

            // Options of the current tool.
            section(ui, palette, "edit.sec_options");
            options::show(ui, bar);
        });
}
