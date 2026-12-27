//! The "Recent" and "Favourite folders" submenus of the context menus.

use std::cell::Cell;

use eframe::egui::{self, Button, Checkbox};

use crate::places::{Command, Line, Lists, MenuItem};
use crate::ui::context_menu::scrolling;

/// Where a menu gets its lists from: they are only put together when a submenu opens.
pub struct PlacesSource<'a> {
    pub recent_on: bool,
    pub lists: &'a dyn Fn() -> Lists,
    /// Set while a list is on screen, so the app asks what is reachable.
    pub seen: &'a Cell<bool>,
}

/// The two submenu lines; returns what was chosen in them.
pub fn show(ui: &mut egui::Ui, source: &PlacesSource<'_>) -> Option<Command> {
    let mut chosen = None;
    let texts = crate::places::texts();
    if source.recent_on {
        ui.menu_button(texts.recent.clone(), |ui| {
            source.seen.set(true);
            let items = crate::places::recent_items(&(source.lists)(), &texts);
            chosen = scrolling(ui, |ui| lines(ui, &items));
        });
    }
    ui.menu_button(texts.favourites.clone(), |ui| {
        source.seen.set(true);
        let items = crate::places::favourite_items(&(source.lists)(), &texts);
        if let Some(c) = scrolling(ui, |ui| lines(ui, &items)) {
            chosen = Some(c);
        }
    });
    chosen
}

fn lines(ui: &mut egui::Ui, items: &[MenuItem]) -> Option<Command> {
    let mut chosen = None;
    ui.set_min_width(300.0);
    for item in items {
        match item {
            MenuItem::Separator => {
                ui.separator();
            }
            MenuItem::Item(line) => {
                if show_line(ui, line) {
                    chosen = Some(line.command.clone());
                    ui.close();
                }
            }
            // The lists have no submenus of their own.
            MenuItem::Submenu { .. } => {}
        }
    }
    chosen
}

fn show_line(ui: &mut egui::Ui, line: &Line) -> bool {
    let response = match line.checked {
        Some(mut on) => ui.add_enabled(line.enabled, Checkbox::new(&mut on, &line.title)),
        None => ui.add_enabled(
            line.enabled,
            Button::new(&line.title).shortcut_text(&line.detail),
        ),
    };
    if line.tip.is_empty() {
        return response.clicked();
    }
    response
        .on_hover_text(&line.tip)
        .on_disabled_hover_text(&line.tip)
        .clicked()
}

/// Developer view: one of the lists drawn at a fixed place (a screenshot cannot hover).
#[cfg(feature = "dev-tools")]
pub fn demo(ctx: &egui::Context, pos: egui::Pos2, items: &[MenuItem]) {
    egui::Area::new(egui::Id::NULL.with("places_menu_demo"))
        .fixed_pos(pos)
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                egui::containers::menu::menu_style(ui.style_mut());
                ui.set_max_width(520.0);
                let layout = egui::Layout::top_down_justified(egui::Align::Min);
                ui.with_layout(layout, |ui| scrolling(ui, |ui| lines(ui, items)));
            });
        });
}
