//! Buttons with a drawn icon. The icon takes the colour the button would give its text, so
//! hovered, pressed, selected and disabled look like every other button.

use eframe::egui::{self, Atom, Button, Response, Role, Vec2, WidgetInfo, vec2};

use crate::editor::icons::{self, Icon};

/// The space the icon takes before the text of a full-width row.
const ROW_ICON: f32 = 19.0;

/// A square-ish button showing one icon.
#[derive(Clone, Copy)]
pub(crate) struct IconButton {
    icon: Icon,
    min_size: Vec2,
    enabled: bool,
    /// `Some` for a button that can stay pressed.
    selected: Option<bool>,
    frame_when_inactive: bool,
}

impl IconButton {
    /// A 28 x 24 button.
    pub(crate) fn new(icon: Icon) -> Self {
        Self {
            icon,
            min_size: vec2(28.0, 24.0),
            enabled: true,
            selected: None,
            frame_when_inactive: true,
        }
    }

    pub(crate) fn min_size(mut self, min_size: Vec2) -> Self {
        self.min_size = min_size;
        self
    }

    pub(crate) fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub(crate) fn selected(mut self, selected: bool) -> Self {
        self.selected = Some(selected);
        self
    }

    pub(crate) fn frame_when_inactive(mut self, frame: bool) -> Self {
        self.frame_when_inactive = frame;
        self
    }

    /// Adds the button. `name` is what a screen reader says (the tooltip's text).
    pub(crate) fn show(self, ui: &mut egui::Ui, name: &str) -> Response {
        let button = self.button(ui);
        let response = ui.add_enabled(self.enabled, button);
        named(
            &response,
            self.enabled && ui.is_enabled(),
            self.selected,
            name,
        );
        response
    }

    /// The button itself, for a caller that adds it in its own way (a menu).
    pub(crate) fn button(self, ui: &egui::Ui) -> Button<'static> {
        let icon = self.icon;
        let space = (self.min_size - 2.0 * ui.spacing().button_padding).max(Vec2::ZERO);
        let atom = Atom::paint(space, move |ui, args| {
            let square = egui::Rect::from_center_size(args.rect.center(), Vec2::splat(icons::SIZE));
            icons::paint(ui.painter(), square, icon, args.fallback_text_color);
        });
        let button = match self.selected {
            Some(selected) => Button::selectable(selected, atom),
            None => Button::new(atom).frame_when_inactive(self.frame_when_inactive),
        };
        button.min_size(self.min_size)
    }
}

/// Gives an icon-only button its accessible name.
pub(crate) fn named(response: &Response, enabled: bool, selected: Option<bool>, name: &str) {
    response.widget_info(|| {
        let mut info = WidgetInfo::labeled(Role::Button, enabled, name);
        info.selected = selected;
        info
    });
}

/// An icon in front of the text of a button.
pub(crate) fn icon_atom(ui: &egui::Ui, icon: Icon) -> Atom<'static> {
    let width = (ROW_ICON - ui.spacing().icon_spacing).max(0.0);
    Atom::paint(vec2(width, 0.0), move |ui, args| {
        let square = egui::Rect::from_center_size(args.rect.center(), Vec2::splat(icons::SIZE));
        icons::paint(ui.painter(), square, icon, args.fallback_text_color);
    })
}
