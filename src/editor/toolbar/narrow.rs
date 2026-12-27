//! The first row of the top panel in a narrow window: how much of it is shown in full, and
//! the `⋯` menu that holds the rest.

use eframe::egui::{self, PopupCloseBehavior, TextStyle, containers::menu};

use super::{IconButton, Toolbar, groups, named};
use crate::editor::draw_tool::PaintTool;
use crate::editor::icons::Icon;
use crate::editor::overlay::GUIDE_PARTS;
use crate::i18n::t;

/// How much the row gives up, step by step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Level {
    /// Everything, with texts.
    Full,
    /// Straighten, Resize and Grid as icon buttons.
    Icons,
    /// The guide grid and the transforms are in the `⋯` menu.
    Compact,
    /// The Effects menu too.
    Minimal,
    /// As `Minimal`, and even that has to scroll sideways.
    Scroll,
}

/// Widths of the parts left of the Save group, in points.
#[derive(Debug, Clone, Copy)]
pub(super) struct Widths {
    pub gap: f32,
    pub separator: f32,
    /// Undo, redo and the tools: they never leave the row.
    pub fixed: [f32; 2],
    pub turn_flip: f32,
    pub straighten_resize: f32,
    pub straighten_resize_icons: f32,
    pub guide: f32,
    pub guide_icons: f32,
    pub effects: f32,
    /// The `⋯` button, which stands beside the Save group.
    pub more: f32,
}

impl Widths {
    /// Measured from the fonts, before anything is drawn.
    pub(super) fn measure(ui: &egui::Ui) -> Self {
        let spacing = ui.spacing();
        let gap = spacing.item_spacing.x;
        let text = |key: &str| {
            let font = TextStyle::Button.resolve(ui.style());
            let text = t(key);
            ui.fonts_mut(|f| f.layout_no_wrap(text, font, egui::Color32::WHITE))
                .size()
                .x
                .ceil()
                + 2.0 * spacing.button_padding.x
        };
        // A row of `n` buttons of one width.
        let row = |n: usize, width: f32| n as f32 * width + (n as f32 - 1.0) * gap;
        let parts = GUIDE_PARTS.len() as f32 * (26.0 + gap);
        Self {
            gap,
            // What `ui.separator()` takes.
            separator: 6.0,
            fixed: [row(2, 28.0), row(1 + PaintTool::ALL.len(), 28.0)],
            turn_flip: row(4, 28.0),
            straighten_resize: text("edit.straighten") + gap + text("edit.resize"),
            straighten_resize_icons: row(2, 28.0),
            guide: text("edit.guide_grid") + parts,
            guide_icons: 28.0 + parts,
            effects: text("edit.effects"),
            more: 28.0 + gap,
        }
    }

    /// The width the row takes at `level`, the `⋯` button included.
    fn total(&self, level: Level) -> f32 {
        let [history, tools] = self.fixed;
        let mut parts = vec![history, self.separator, tools];
        match level {
            Level::Full => parts.extend([
                self.separator,
                self.turn_flip,
                self.straighten_resize,
                self.separator,
                self.guide,
            ]),
            Level::Icons => parts.extend([
                self.separator,
                self.turn_flip,
                self.straighten_resize_icons,
                self.separator,
                self.guide_icons,
            ]),
            _ => {}
        }
        if level < Level::Minimal {
            parts.extend([self.separator, self.effects]);
        }
        let row: f32 = parts.iter().sum::<f32>() + (parts.len() - 1) as f32 * self.gap;
        row + if level >= Level::Compact {
            self.more
        } else {
            0.0
        }
    }
}

/// The first level whose row fits into `room` points.
pub(super) fn level(widths: &Widths, room: f32) -> Level {
    [Level::Full, Level::Icons, Level::Compact, Level::Minimal]
        .into_iter()
        .find(|&level| widths.total(level) <= room)
        .unwrap_or(Level::Scroll)
}

/// The `⋯` button and its menu with what `level` took out of the row.
pub(super) fn menu_button(ui: &mut egui::Ui, bar: &mut Toolbar, level: Level) {
    let name = t("edit.more_commands");
    let button = IconButton::new(Icon::More).button(ui);
    let config = menu::MenuConfig::new().close_behavior(PopupCloseBehavior::CloseOnClickOutside);
    let (response, _) = menu::MenuButton::from_button(button)
        .config(config)
        .ui(ui, |ui| {
            groups::transform_items(ui, bar);
            ui.separator();
            ui.horizontal(|ui| groups::guide_grid(ui, bar, false));
            if level >= Level::Minimal {
                ui.separator();
                groups::effects_menu(ui, bar);
            }
        });
    named(&response, ui.is_enabled(), None, &name);
    response.on_hover_text(name);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn widths() -> Widths {
        Widths {
            gap: 4.0,
            separator: 6.0,
            fixed: [60.0, 380.0],
            turn_flip: 124.0,
            straighten_resize: 200.0,
            straighten_resize_icons: 60.0,
            guide: 170.0,
            guide_icons: 148.0,
            effects: 70.0,
            more: 32.0,
        }
    }

    #[test]
    fn the_levels_come_in_order_and_a_wider_row_never_shows_less() {
        let w = widths();
        let mut seen = vec![];
        for room in (0..1400).rev() {
            let level = level(&w, room as f32);
            if seen.last() != Some(&level) {
                seen.push(level);
            }
        }
        use Level::*;
        assert_eq!(seen, [Full, Icons, Compact, Minimal, Scroll]);
    }

    #[test]
    fn a_level_fits_its_room_exactly() {
        let w = widths();
        for l in [Level::Full, Level::Icons, Level::Compact, Level::Minimal] {
            assert_eq!(level(&w, w.total(l)), l);
            assert!(level(&w, w.total(l) - 0.5) > l);
        }
    }
}
