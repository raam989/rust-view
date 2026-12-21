//! The File types window (from Settings): one tick per file type. Ticked: Rust-View opens it
//! by default. Unticking gives the type back to the app it had before.

use eframe::egui::{self, RichText};

use crate::default_viewer::{DefaultApps, Group, is_me};
use crate::i18n::t;
use crate::settings::Settings;
use crate::theme::Palette;

fn group_key(group: Group) -> &'static str {
    match group {
        Group::Image => "file_types.images",
        Group::Video => "file_types.videos",
        Group::Audio => "file_types.audio",
    }
}

/// Shows the window while `defaults.window_open`. Returns true if the remembered earlier
/// apps changed (the caller saves the settings).
pub fn show(
    ctx: &egui::Context,
    defaults: &mut DefaultApps,
    s: &mut Settings,
    palette: &Palette,
) -> bool {
    if !defaults.window_open {
        return false;
    }
    let before = s.earlier_apps.clone();
    let me = defaults.me.clone().unwrap_or_default();
    let mut open = true;
    egui::Window::new(t("file_types.title"))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .default_width(360.0)
        .show(ctx, |ui| {
            ui.label(RichText::new(t("file_types.hint")).color(palette.grey));
            egui::ScrollArea::vertical()
                .max_height(420.0)
                .show(ui, |ui| {
                    for group in Group::ALL {
                        ui.add_space(8.0);
                        ui.label(
                            RichText::new(t(group_key(group)).to_uppercase())
                                .size(10.0)
                                .color(palette.grey),
                        );
                        egui::Grid::new(group_key(group))
                            .num_columns(2)
                            .spacing([24.0, 4.0])
                            .show(ui, |ui| {
                                for index in 0..defaults.rows.len() {
                                    let row = &defaults.rows[index];
                                    if row.group != group {
                                        continue;
                                    }
                                    let mut on = is_me(row.handler.as_deref(), &me);
                                    let label = row
                                        .extensions
                                        .iter()
                                        .map(|e| e.to_uppercase())
                                        .collect::<Vec<_>>()
                                        .join(", ");
                                    let other = row.handler.clone().filter(|_| !on);
                                    if ui.checkbox(&mut on, label).changed() {
                                        defaults.toggle(index, on, &mut s.earlier_apps);
                                    }
                                    let name = other.map(|app| defaults.app_name(&app));
                                    ui.label(
                                        RichText::new(name.unwrap_or_default())
                                            .size(11.0)
                                            .color(palette.grey),
                                    );
                                    ui.end_row();
                                }
                            });
                    }
                });
        });
    defaults.window_open = open;
    s.earlier_apps != before
}
