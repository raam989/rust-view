//! The settings window (⌘, / Ctrl+,). Changes apply immediately and are saved.
//! Laid out like Vid-Ripper's settings page: group titles, one card per setting (bold title
//! with an ⓘ tip, an Off | On switch on the right, or a full-width control below it).

use eframe::egui::{self, Color32, CornerRadius, RichText, Stroke, Vec2};

use crate::default_viewer::DefaultApps;
use crate::grid::store::CacheStatus;
use crate::i18n::{self, t, t_args};
use crate::settings::{Background, PanelPosition, Settings};
use crate::theme::Palette;

/// Width of the cards' column, in points.
const WIDTH: f32 = 500.0;
/// Width of the value next to a slider ("1024 MB").
const VALUE_WIDTH: f32 = 76.0;

/// Group title: small, bold, upper case, grey (framework design rules).
pub(crate) fn group(ui: &mut egui::Ui, palette: &Palette, key: &str) {
    ui.add_space(10.0);
    ui.horizontal(|ui| {
        ui.add_space(4.0);
        ui.label(
            RichText::new(t(key).to_uppercase())
                .size(10.0)
                .strong()
                .color(palette.grey),
        );
    });
    ui.add_space(2.0);
}

/// A card: PANEL fill, BORDER outline, the corner 4 points rounder than a button's.
pub(crate) fn card(ui: &mut egui::Ui, palette: &Palette, content: impl FnOnce(&mut egui::Ui)) {
    let radius = ui.visuals().widgets.inactive.corner_radius.nw + 4;
    egui::Frame::new()
        .fill(palette.panel)
        .stroke(Stroke::new(1.0, palette.border))
        .corner_radius(CornerRadius::same(radius))
        .inner_margin(egui::Margin::symmetric(18, 14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            content(ui);
        });
    ui.add_space(8.0);
}

/// The ⓘ mark: a small ring with an "i"; hovering it shows `tip`.
fn info_icon(ui: &mut egui::Ui, palette: &Palette, tip: &str) {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(16.0), egui::Sense::hover());
    let colour = if response.hovered() {
        palette.text
    } else {
        palette.grey
    };
    let painter = ui.painter();
    painter.circle_stroke(rect.center(), 7.0, Stroke::new(1.3, colour));
    painter.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        "i",
        egui::FontId::proportional(10.0),
        colour,
    );
    response.on_hover_text(tip);
}

/// The card's head: the bold title (with an ⓘ tip when given) on the left, `aside` (e.g. an
/// Off | On switch) on the right.
fn head(
    ui: &mut egui::Ui,
    palette: &Palette,
    title: &str,
    tip: Option<&str>,
    aside: impl FnOnce(&mut egui::Ui),
) {
    ui.horizontal(|ui| {
        ui.set_min_height(22.0);
        ui.label(RichText::new(title).size(14.0).strong().color(palette.text));
        if let Some(tip) = tip {
            info_icon(ui, palette, tip);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), aside);
    });
}

/// A segmented control (framework 7): a track, the selected option raised and bold. The
/// options share `width` equally.
fn segmented<T: PartialEq + Clone>(
    ui: &mut egui::Ui,
    palette: &Palette,
    value: &mut T,
    options: &[(T, String)],
    width: f32,
    height: f32,
) -> bool {
    let mut changed = false;
    let radius = ui.visuals().widgets.inactive.corner_radius;
    egui::Frame::new()
        .fill(palette.seg_track)
        .corner_radius(radius)
        .inner_margin(2.0)
        .show(ui, |ui| {
            ui.allocate_ui_with_layout(
                Vec2::new(width - 4.0, height - 4.0),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    let n = options.len() as f32;
                    let each = ((width - 4.0 - 2.0 * (n - 1.0)) / n).max(10.0);
                    for (option, label) in options {
                        let selected = value == option;
                        let mut text = RichText::new(label.as_str()).size(13.0);
                        text = if selected {
                            text.strong().color(palette.text)
                        } else {
                            text.color(palette.grey)
                        };
                        let fill = if selected {
                            palette.seg_sel
                        } else {
                            Color32::TRANSPARENT
                        };
                        let button = egui::Button::new(text)
                            .fill(fill)
                            .stroke(Stroke::NONE)
                            .corner_radius(CornerRadius::same(radius.nw.saturating_sub(2)));
                        if ui.add_sized([each, height - 4.0], button).clicked() && !selected {
                            *value = option.clone();
                            changed = true;
                        }
                    }
                },
            );
        });
    changed
}

/// A full-width segmented control under the card's title.
fn wide_segmented<T: PartialEq + Clone>(
    ui: &mut egui::Ui,
    palette: &Palette,
    value: &mut T,
    options: &[(T, String)],
) {
    ui.add_space(8.0);
    let width = ui.available_width();
    segmented(ui, palette, value, options, width, 32.0);
}

/// A card with a title, a tip and an Off | On switch on the right.
fn on_off_card(ui: &mut egui::Ui, palette: &Palette, value: &mut bool, title: &str, tip: &str) {
    card(ui, palette, |ui| {
        head(ui, palette, title, Some(tip), |ui| {
            segmented(
                ui,
                palette,
                value,
                &[(false, t("settings.off")), (true, t("settings.on"))],
                130.0,
                30.0,
            );
        });
    });
}

/// A slider across the card with its value on the right.
fn slider<N: egui::emath::Numeric>(
    ui: &mut egui::Ui,
    palette: &Palette,
    value: &mut N,
    range: std::ops::RangeInclusive<N>,
    step: f64,
    suffix: &str,
) {
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().slider_width = (ui.available_width() - VALUE_WIDTH - 12.0).max(60.0);
        let mut s = egui::Slider::new(value, range).show_value(false);
        if step > 0.0 {
            s = s.step_by(step);
        }
        crate::theme::with_rails(ui, |ui| ui.add(s));
        let text = format!("{}{suffix}", value.to_f64().round() as i64);
        ui.allocate_ui_with_layout(
            Vec2::new(VALUE_WIDTH, 20.0),
            egui::Layout::right_to_left(egui::Align::Center),
            |ui| ui.label(RichText::new(text).size(13.0).color(palette.text)),
        );
    });
}

/// A grey note under a card's control.
fn note(ui: &mut egui::Ui, palette: &Palette, text: &str) {
    ui.add_space(6.0);
    ui.label(RichText::new(text).size(12.0).color(palette.grey));
}

/// "Default image viewer": the state, the button that sets every image type, and the File
/// types window for one type at a time.
fn default_apps(
    ui: &mut egui::Ui,
    palette: &Palette,
    s: &mut Settings,
    defaults: &mut DefaultApps,
) {
    let (mine, total) = defaults.image_status();
    let state = if mine == total {
        t("settings.default_all")
    } else {
        t_args(
            "settings.default_some",
            &[("n", &mine.to_string()), ("total", &total.to_string())],
        )
    };
    card(ui, palette, |ui| {
        head(
            ui,
            palette,
            &t("settings.default_title"),
            Some(&t("settings.default_info")),
            |_| {},
        );
        ui.add_space(8.0);
        ui.label(RichText::new(state).size(13.0).color(palette.text));
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            let main = egui::Button::new(
                RichText::new(t("settings.default_button"))
                    .strong()
                    .color(palette.accent_fg),
            )
            .fill(palette.accent)
            .stroke(Stroke::NONE)
            .min_size(Vec2::new(0.0, 30.0));
            if ui.add_enabled(mine < total, main).clicked() {
                defaults.make_default_viewer(&mut s.earlier_apps);
            }
            let types = egui::Button::new(t("settings.file_types")).min_size(Vec2::new(0.0, 30.0));
            if ui.add(types).clicked() {
                defaults.window_open = true;
            }
        });
        if let Some(outcome) = defaults.outcome
            && outcome.failed > 0
        {
            ui.add_space(6.0);
            ui.label(
                RichText::new(t_args(
                    "settings.default_failed",
                    &[("n", &outcome.failed.to_string())],
                ))
                .size(12.0)
                .color(palette.danger),
            );
        }
        let asked = defaults
            .outcome
            .is_some_and(|o| o.changed > 0 && mine < total);
        note(
            ui,
            palette,
            &t(if asked {
                "settings.default_asked"
            } else {
                "settings.default_note"
            }),
        );
    });
}

/// The theme style's name with a dot in its accent colour.
fn style_label(style: &str, name: &str, palette: &Palette) -> egui::text::LayoutJob {
    let accent = crate::theme::theme_for(style, "dark", true).palette.accent;
    let mut job = egui::text::LayoutJob::default();
    let font = egui::FontId::proportional(13.0);
    job.append("●  ", 0.0, egui::TextFormat::simple(font.clone(), accent));
    job.append(name, 0.0, egui::TextFormat::simple(font, palette.text));
    job
}

/// Language and look.
fn general(ui: &mut egui::Ui, palette: &Palette, s: &mut Settings) {
    group(ui, palette, "settings.general");
    on_off_card(
        ui,
        palette,
        &mut s.remember_recent,
        &t("settings.remember_recent"),
        &t("settings.remember_recent_hint"),
    );
    card(ui, palette, |ui| {
        head(
            ui,
            palette,
            &t("settings.language"),
            Some(&t("settings.language_info")),
            |_| {},
        );
        ui.add_space(8.0);
        let mut languages = vec![("system".to_owned(), t("language.system"))];
        languages.extend(
            i18n::available()
                .iter()
                .map(|(c, n)| ((*c).to_owned(), n.clone())),
        );
        let current = languages
            .iter()
            .find(|(c, _)| *c == s.language)
            .map(|(_, n)| n.clone())
            .unwrap_or_default();
        ui.spacing_mut().interact_size.y = 30.0;
        egui::ComboBox::from_id_salt("language")
            .width(ui.available_width())
            .height(320.0)
            .selected_text(current)
            .show_ui(ui, |ui| {
                for (code, name) in &languages {
                    ui.selectable_value(&mut s.language, code.clone(), name);
                }
            });
    });

    card(ui, palette, |ui| {
        head(
            ui,
            palette,
            &t("settings.theme"),
            Some(&t("settings.theme_info")),
            |_| {},
        );
        ui.add_space(8.0);
        let styles = [
            ("VD", t("settings.theme_default")),
            ("PH", t("settings.theme_orange")),
            ("YT", t("settings.theme_red")),
            ("TV", t("settings.theme_purple")),
        ];
        let current = styles
            .iter()
            .find(|(k, _)| *k == s.theme_style)
            .unwrap_or(&styles[0]);
        ui.spacing_mut().interact_size.y = 30.0;
        egui::ComboBox::from_id_salt("theme_style")
            .width(ui.available_width())
            .selected_text(style_label(current.0, &current.1, palette))
            .show_ui(ui, |ui| {
                for (key, name) in &styles {
                    ui.selectable_value(
                        &mut s.theme_style,
                        (*key).to_owned(),
                        style_label(key, name, palette),
                    );
                }
            });
        wide_segmented(
            ui,
            palette,
            &mut s.theme_mode,
            &[
                ("dark".into(), t("settings.mode_dark")),
                ("light".into(), t("settings.mode_light")),
                ("system".into(), t("settings.mode_system")),
            ],
        );
    });

    card(ui, palette, |ui| {
        head(
            ui,
            palette,
            &t("settings.background"),
            Some(&t("settings.background_info")),
            |_| {},
        );
        wide_segmented(
            ui,
            palette,
            &mut s.background,
            &[
                (Background::Theme, t("settings.background_theme")),
                (Background::Black, t("settings.background_black")),
                (Background::Gray, t("settings.background_gray")),
                (Background::White, t("settings.background_white")),
            ],
        );
    });
}

/// Paging, Esc, the wheel and the preload memory.
fn viewer(ui: &mut egui::Ui, palette: &Palette, s: &mut Settings) {
    group(ui, palette, "settings.viewer");
    on_off_card(
        ui,
        palette,
        &mut s.wrap,
        &t("settings.wrap"),
        &t("settings.wrap_info"),
    );
    on_off_card(
        ui,
        palette,
        &mut s.esc_leaves_fullscreen_first,
        &t("settings.esc_fullscreen"),
        &t("settings.esc_fullscreen_info"),
    );
    card(ui, palette, |ui| {
        head(
            ui,
            palette,
            &t("settings.wheel"),
            Some(&t("settings.wheel_info")),
            |_| {},
        );
        wide_segmented(
            ui,
            palette,
            &mut s.wheel_pages,
            &[
                (false, t("settings.wheel_zoom")),
                (true, t("settings.wheel_page")),
            ],
        );
    });
    card(ui, palette, |ui| {
        head(
            ui,
            palette,
            &t("settings.cache"),
            Some(&t("settings.cache_info")),
            |_| {},
        );
        slider(
            ui,
            palette,
            &mut s.cache_mb,
            crate::settings::CACHE_MB,
            128.0,
            " MB",
        );
    });
}

/// Favourite and rejected marks.
fn marks(ui: &mut egui::Ui, palette: &Palette, s: &mut Settings) {
    group(ui, palette, "settings.marks");
    on_off_card(
        ui,
        palette,
        &mut s.mark_in_jpeg,
        &t("settings.mark_in_jpeg"),
        &t("settings.mark_in_jpeg_info"),
    );
    on_off_card(
        ui,
        palette,
        &mut s.mark_advance,
        &t("settings.mark_advance"),
        &t("settings.mark_advance_info"),
    );
}

/// The thumbnail cache on disk.
fn thumbnails(ui: &mut egui::Ui, palette: &Palette, s: &mut Settings, thumbs: &CacheStatus) {
    group(ui, palette, "settings.thumbnails");
    card(ui, palette, |ui| {
        head(
            ui,
            palette,
            &t("settings.thumb_cache"),
            Some(&t("settings.thumb_info")),
            |_| {},
        );
        slider(
            ui,
            palette,
            &mut s.thumb_cache_mb,
            crate::settings::THUMB_CACHE_MB,
            100.0,
            " MB",
        );
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let used = thumbs.bytes().map_or_else(
                || "…".to_owned(),
                |b| format!("{:.1} MB", b as f64 / (1024.0 * 1024.0)),
            );
            ui.label(
                RichText::new(t_args("settings.thumb_used", &[("size", &used)]))
                    .size(12.0)
                    .color(palette.grey),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let clear =
                    egui::Button::new(t("settings.thumb_clear")).min_size(Vec2::new(0.0, 30.0));
                if ui.add(clear).clicked() {
                    thumbs.clear();
                }
            });
        });
    });
}

/// The editor and saving.
fn editing(ui: &mut egui::Ui, palette: &Palette, s: &mut Settings) {
    group(ui, palette, "settings.editing");
    card(ui, palette, |ui| {
        head(
            ui,
            palette,
            &t("settings.panel_position"),
            Some(&t("settings.panel_position_hint")),
            |_| {},
        );
        wide_segmented(
            ui,
            palette,
            &mut s.edit_panel_position,
            &[
                (PanelPosition::Left, t("settings.panel_left")),
                (PanelPosition::Top, t("settings.panel_top")),
            ],
        );
    });
    on_off_card(
        ui,
        palette,
        &mut s.edit_reopen,
        &t("settings.edit_reopen"),
        &t("settings.edit_reopen_hint"),
    );
    on_off_card(
        ui,
        palette,
        &mut s.edit_button,
        &t("settings.edit_button"),
        &t("settings.edit_button_hint"),
    );
    on_off_card(
        ui,
        palette,
        &mut s.confirm_overwrite,
        &t("settings.confirm_overwrite"),
        &t("settings.confirm_overwrite_info"),
    );
    on_off_card(
        ui,
        palette,
        &mut s.save_backup,
        &t("settings.backup"),
        &t("edit.backup_hint"),
    );
    on_off_card(
        ui,
        palette,
        &mut s.keep_exif,
        &t("settings.keep_exif"),
        &t("settings.keep_exif_info"),
    );
    on_off_card(
        ui,
        palette,
        &mut s.lossless_crop,
        &t("edit.lossless_crop"),
        &t("edit.lossless_crop_hint"),
    );
    card(ui, palette, |ui| {
        head(
            ui,
            palette,
            &t("settings.jpeg_quality"),
            Some(&t("settings.jpeg_quality_info")),
            |_| {},
        );
        slider(
            ui,
            palette,
            &mut s.jpeg_quality,
            crate::settings::JPEG_QUALITY,
            0.0,
            "",
        );
    });
    card(ui, palette, |ui| {
        head(
            ui,
            palette,
            &t("settings.edit_memory"),
            Some(&t("settings.edit_memory_info")),
            |_| {},
        );
        slider(
            ui,
            palette,
            &mut s.edit_memory_mb,
            crate::settings::EDIT_MEMORY_MB,
            256.0,
            " MB",
        );
    });
}

/// Shows the window. Returns true if a setting changed (the caller applies and saves).
pub fn show(
    ctx: &egui::Context,
    open: &mut bool,
    s: &mut Settings,
    palette: &Palette,
    thumbs: &CacheStatus,
    defaults: &mut DefaultApps,
) -> bool {
    let before = s.clone();
    let mut window_open = *open;
    let max_height = (ctx.content_rect().height() - 120.0).max(240.0);
    let frame = egui::Frame::window(&ctx.global_style()).fill(palette.bg);
    egui::Window::new(t("settings.title"))
        .open(&mut window_open)
        .collapsible(false)
        .resizable(false)
        .frame(frame)
        .pivot(egui::Align2::CENTER_CENTER)
        .default_pos(ctx.content_rect().center())
        .movable(true)
        .fixed_size([WIDTH + 24.0, max_height])
        .show(ctx, |ui| {
            egui::ScrollArea::vertical()
                .max_height(max_height)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.set_width(WIDTH);
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(t("settings.subtitle"))
                            .size(12.0)
                            .color(palette.grey),
                    );
                    general(ui, palette, s);
                    viewer(ui, palette, s);
                    marks(ui, palette, s);
                    thumbnails(ui, palette, s, thumbs);
                    editing(ui, palette, s);
                    if defaults.me.is_some() {
                        group(ui, palette, "settings.defaults");
                        default_apps(ui, palette, s, defaults);
                    }
                    ui.add_space(4.0);
                });
        });
    *open = window_open;
    *s != before
}
