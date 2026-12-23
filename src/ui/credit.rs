//! The support ("buy me a coffee") and new version buttons and the "app by 2six" credit at
//! the bottom of the editor panel; the new version button also on the empty start screen.
//! (The About window has its own credit and buttons: ui/about_window.rs.)

use eframe::egui::{self, RichText};

use crate::i18n::t;
use crate::theme::Palette;

/// Where the support button leads.
pub const KOFI_URL: &str = "https://ko-fi.com/twosix989";
/// The public source code.
pub const REPO_URL: &str = "https://github.com/raam989/rust-view";
/// The credit after the version (a name, so it is not translated).
pub const CREDIT: &str = "app by 2six";

/// "app by 2six" and, under it, "v0.1.0".
pub fn credit_line() -> String {
    format!("{CREDIT}\nv{}", env!("CARGO_PKG_VERSION"))
}

/// Width of the support buttons (as in Vid-Ripper's sidebar).
const BUTTON_WIDTH: f32 = 200.0;

/// "♥  Buy me a coffee" with a red heart.
fn coffee_text(ui: &egui::Ui, palette: &Palette) -> egui::text::LayoutJob {
    let font = egui::TextStyle::Button.resolve(ui.style());
    let mut job = egui::text::LayoutJob::default();
    let format = |color| egui::TextFormat::simple(font.clone(), color);
    job.append("♥", 0.0, format(palette.danger));
    job.append(&t("support.kofi"), 7.0, format(palette.text));
    job
}

/// The accent "↓  New version available" button, only when the check found one.
fn update_button(ui: &mut egui::Ui, palette: &Palette, width: f32) {
    if crate::update::newer_version().is_none() {
        return;
    }
    let label = RichText::new(t("update.available")).color(palette.accent_fg);
    let button = egui::Button::new(label)
        .fill(palette.accent)
        .min_size(egui::vec2(width, 24.0));
    if ui
        .add(button)
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
    {
        crate::platform::open_external(crate::update::RELEASES_PAGE);
    }
}

fn coffee_button(ui: &mut egui::Ui, palette: &Palette) {
    let button =
        egui::Button::new(coffee_text(ui, palette)).min_size(egui::vec2(BUTTON_WIDTH, 24.0));
    if ui
        .add(button)
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
    {
        crate::platform::open_external(KOFI_URL);
    }
}

fn credit_label(ui: &mut egui::Ui, palette: &Palette) {
    ui.label(RichText::new(credit_line()).size(11.0).color(palette.grey));
}

/// The new version button on the empty start screen, centred; nothing when there is none.
pub fn start_screen(ui: &mut egui::Ui, palette: &Palette) {
    ui.vertical_centered(|ui| update_button(ui, palette, BUTTON_WIDTH));
}

/// Height of the start screen block (the new version button), 0 without one.
pub fn block_height() -> f32 {
    if crate::update::newer_version().is_some() {
        24.0
    } else {
        0.0
    }
}

/// The bottom of the editor panel: Settings, new version, coffee, credit. Collapsed: the
/// same as icons and "2six". Returns true when Settings was clicked.
pub fn panel_footer(ui: &mut egui::Ui, palette: &Palette, collapsed: bool) -> FooterClick {
    let mut click = FooterClick::None;
    ui.add_space(6.0);
    ui.separator();
    ui.add_space(2.0);
    ui.vertical_centered(|ui| {
        ui.spacing_mut().item_spacing.y = 6.0;
        let settings_hint = format!("{}  {}", t("settings.title"), settings_shortcut(ui.ctx()));
        let help_hint = format!("{}  {}", t("help.title"), help_shortcut());
        if collapsed {
            let icon = egui::Button::new(RichText::new("⚙").size(15.0))
                .frame(true)
                .frame_when_inactive(false)
                .min_size(egui::vec2(28.0, 24.0));
            if ui.add(icon).on_hover_text(settings_hint).clicked() {
                click = FooterClick::Settings;
            }
            let icon = egui::Button::new(RichText::new("?").size(15.0))
                .frame(true)
                .frame_when_inactive(false)
                .min_size(egui::vec2(28.0, 24.0));
            if ui.add(icon).on_hover_text(help_hint).clicked() {
                click = FooterClick::Help;
            }
            if crate::update::newer_version().is_some() {
                let icon = egui::Button::new(RichText::new("↓").color(palette.accent_fg))
                    .fill(palette.accent)
                    .min_size(egui::vec2(28.0, 24.0));
                if ui
                    .add(icon)
                    .on_hover_text(t("update.available"))
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                {
                    crate::platform::open_external(crate::update::RELEASES_PAGE);
                }
            }
            let heart = egui::Button::new(RichText::new("♥").size(15.0).color(palette.danger))
                .frame(true)
                .frame_when_inactive(false)
                .min_size(egui::vec2(28.0, 24.0));
            if ui
                .add(heart)
                .on_hover_text(t("support.kofi"))
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
            {
                crate::platform::open_external(KOFI_URL);
            }
            ui.label(RichText::new("2six").size(10.0).color(palette.grey));
        } else {
            let row = egui::Button::new(format!("⚙  {}", t("settings.title")))
                .frame(true)
                .frame_when_inactive(false)
                .shortcut_text(RichText::new(settings_shortcut(ui.ctx())).color(palette.grey))
                .min_size(egui::vec2(ui.available_width(), 26.0));
            if ui.add(row).clicked() {
                click = FooterClick::Settings;
            }
            let row = egui::Button::new(format!("?   {}", t("help.title")))
                .frame(true)
                .frame_when_inactive(false)
                .shortcut_text(RichText::new(help_shortcut()).color(palette.grey))
                .min_size(egui::vec2(ui.available_width(), 26.0));
            if ui.add(row).clicked() {
                click = FooterClick::Help;
            }
            update_button(ui, palette, BUTTON_WIDTH.min(ui.available_width()));
            coffee_button(ui, palette);
            credit_label(ui, palette);
        }
    });
    click
}

/// Which footer button was clicked this frame.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FooterClick {
    None,
    Settings,
    Help,
}

/// The Help shortcut: "⌘?" on a Mac, "F1" elsewhere.
fn help_shortcut() -> &'static str {
    if cfg!(target_os = "macos") {
        "⌘?"
    } else {
        "F1"
    }
}

/// "⌘," on a Mac, "Ctrl+," elsewhere.
fn settings_shortcut(ctx: &egui::Context) -> String {
    ctx.format_shortcut(&egui::KeyboardShortcut::new(
        egui::Modifiers::COMMAND,
        egui::Key::Comma,
    ))
}

/// The macOS application menu texts in the current language.
pub fn app_menu_texts() -> crate::platform::AppMenuTexts {
    crate::platform::AppMenuTexts {
        about: t("app_menu.about"),
        hide: t("app_menu.hide"),
        hide_others: t("app_menu.hide_others"),
        show_all: t("app_menu.show_all"),
        services: t("app_menu.services"),
        quit: t("app_menu.quit"),
        settings: t("app_menu.settings"),
        help_menu: t("app_menu.help_menu"),
        help: t("app_menu.help"),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn credit_line_has_version_and_credit() {
        let line = super::credit_line();
        assert!(
            line.starts_with("app by 2six\nv") && line.ends_with(env!("CARGO_PKG_VERSION")),
            "{line}"
        );
    }
}
