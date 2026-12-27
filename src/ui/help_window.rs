//! The Help window (⌘? in the Help menu, or F1): every function with its keys and mouse
//! actions, grouped in cards like the settings, with a search field on top.

use eframe::egui::{self, CornerRadius, RichText, Stroke, Vec2};

use crate::i18n::t;
use crate::theme::Palette;
use crate::ui::settings_window::{card, group};

/// Width of the cards' column, in points.
const WIDTH: f32 = 560.0;
/// Width of the keys column.
const KEYS_WIDTH: f32 = 205.0;

/// One group: its title key and its rows (keys, description key). In the keys, two spaces
/// separate the key caps; `{name}` is a translated word (`help.k_name`, e.g. Space).
const GROUPS: &[(&str, &[(&str, &str)])] = &[
    (
        "help.sec_viewer",
        &[
            ("→  PageDown  {space}", "help.next"),
            ("←  PageUp  ⌫", "help.prev"),
            ("Home  End", "help.first_last"),
            ("+  −  {wheel}  {pinch}", "help.zoom"),
            ("0  /", "help.fit"),
            ("Z", "help.keep_zoom"),
            ("D", "help.compare"),
            ("Tab  {click}", "help.compare_switch"),
            ("{click}", "help.compare_link"),
            ("{space} + {drag}", "help.pan"),
            ("Enter  F", "help.fullscreen"),
            ("Esc", "help.esc"),
            ("I", "help.info"),
            ("T", "help.grid"),
            ("⌘O", "help.open"),
            ("⌘V", "help.paste"),
            ("⌘F", "help.search"),
            ("{rclick}", "help.menu"),
            ("{rclick}", "help.places"),
            ("{rclick}", "help.always_on_top"),
            ("⌘,", "help.settings"),
            ("⌘?  F1", "help.help"),
        ],
    ),
    (
        "help.sec_media",
        &[
            ("P  {space}", "help.pause"),
            (",  .", "help.frame"),
            ("↑  ↓", "help.anim_speed"),
            ("⇧←  ⇧→  ⇧↓  ⇧↑", "help.seek"),
            ("↑  ↓  M", "help.volume"),
        ],
    ),
    (
        "help.sec_files",
        &[
            ("R  L  H  V", "help.rotate"),
            ("⌘S  ⌘⇧S", "help.save"),
            ("Del  ⌘⌫", "help.trash"),
            ("F2", "help.rename"),
            ("F7  F8", "help.move_copy"),
            ("⌘C  ⌘⇧C", "help.copy"),
            ("⌘R", "help.reveal"),
            ("K  X", "help.mark"),
            ("{rclick}", "help.filter"),
            ("⌘Z", "help.undo_file"),
            ("B", "help.batch"),
            ("⌘P", "help.print"),
        ],
    ),
    (
        "help.sec_grid",
        &[
            ("←  →  ↑  ↓  Home  End", "help.g_move"),
            ("Enter  {dclick}", "help.g_open"),
            ("⌘{click}  ⇧{click}  ⌘A", "help.g_select"),
            ("⌘+  ⌘−", "help.g_size"),
            ("Del  F7  F8  R  L  H  V", "help.g_ops"),
            ("D", "help.g_compare"),
        ],
    ),
    (
        "help.sec_editor",
        &[
            ("E  {dclick}", "help.edit"),
            ("{click}", "help.e_panel"),
            ("⌘Z  ⌘⇧Z", "help.e_undo"),
            ("Enter", "help.e_enter"),
            ("Esc", "help.e_esc"),
            ("G", "help.e_grid"),
            ("⌘G", "help.e_gray"),
            ("⇧U", "help.e_auto"),
            ("⇧G", "help.e_adjust"),
            ("⇧S", "help.e_sharpen"),
            ("⌥{click}", "help.e_pick"),
            ("⇧ + {drag}", "help.e_shift"),
            ("⌘Enter", "help.e_text"),
        ],
    ),
    (
        "help.sec_more",
        &[
            ("W  ⇧W", "help.slideshow"),
            ("{space}  ←  →  Esc", "help.s_keys"),
            ("C", "help.screenshot"),
        ],
    ),
];

/// The rows whose keys work only while the editor is closed (the editor uses these keys
/// for itself or keeps them off; see `viewer::input::handle`).
const VIEWER_ONLY: &[&str] = &[
    "help.info",
    "help.grid",
    "help.open",
    "help.search",
    "help.batch",
    "help.slideshow",
    "help.screenshot",
    "help.mark",
    "help.keep_zoom",
    "help.compare",
    "help.compare_switch",
    "help.compare_link",
];

/// The same keys in one line, for the note on top of the editor card.
const VIEWER_ONLY_KEYS: &str = "W  ⇧W  C  T  I  B  K  X  Z  D  ⌘O  ⌘F";

/// The keys as shown on this platform: words translated, and on Windows / Linux the Mac
/// signs spelled out (⌘ → Ctrl+, ⌥ → Alt+, ⇧ → Shift+).
fn keys_text(keys: &str) -> String {
    let mut s = keys.to_owned();
    for word in [
        "space", "wheel", "pinch", "drag", "rclick", "dclick", "click",
    ] {
        let mark = format!("{{{word}}}");
        if s.contains(&mark) {
            s = s.replace(&mark, &t(&format!("help.k_{word}")));
        }
    }
    if !cfg!(target_os = "macos") {
        s = s
            .replace('⌘', "Ctrl+")
            .replace('⌥', "Alt+")
            .replace('⇧', "Shift+")
            .replace('⌫', "Backspace");
    }
    s
}

/// The key caps of one row, wrapped inside the keys column.
fn key_caps(ui: &mut egui::Ui, palette: &Palette, keys: &str) {
    ui.allocate_ui_with_layout(
        Vec2::new(KEYS_WIDTH, 0.0),
        egui::Layout::left_to_right(egui::Align::Center).with_main_wrap(true),
        |ui| {
            ui.set_width(KEYS_WIDTH);
            ui.spacing_mut().item_spacing = Vec2::new(4.0, 4.0);
            for cap in keys.split("  ") {
                egui::Frame::new()
                    .fill(palette.control)
                    .stroke(Stroke::new(1.0, palette.border))
                    .corner_radius(CornerRadius::same(5))
                    .inner_margin(egui::Margin::symmetric(6, 2))
                    .show(ui, |ui| {
                        ui.label(RichText::new(cap).size(12.0).color(palette.text));
                    });
            }
        },
    );
}

/// Shows the window while `open`. `search` is the text of the search field (kept by the
/// caller while the window is open).
pub fn show(ctx: &egui::Context, open: &mut bool, search: &mut String, palette: &Palette) {
    if !*open {
        return;
    }
    let max_height = (ctx.content_rect().height() - 120.0).max(240.0);
    let frame = egui::Frame::window(&ctx.global_style()).fill(palette.bg);
    egui::Window::new(t("help.title"))
        .open(open)
        .collapsible(false)
        .resizable(false)
        .frame(frame)
        .pivot(egui::Align2::CENTER_CENTER)
        .default_pos(ctx.content_rect().center())
        .movable(true)
        .fixed_size([WIDTH + 24.0, max_height])
        .show(ctx, |ui| {
            ui.set_width(WIDTH);
            ui.add_space(4.0);
            ui.add(
                egui::TextEdit::singleline(search)
                    .hint_text(t("help.search_hint"))
                    .desired_width(WIDTH)
                    .min_size(Vec2::new(0.0, 28.0)),
            );
            ui.add_space(4.0);
            let needle = search.trim().to_lowercase();
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.set_width(WIDTH);
                    let mut any = false;
                    for (title, rows) in GROUPS {
                        let rows: Vec<(String, String, bool)> = rows
                            .iter()
                            .map(|(keys, desc)| {
                                (keys_text(keys), t(desc), VIEWER_ONLY.contains(desc))
                            })
                            .filter(|(keys, desc, _)| {
                                needle.is_empty()
                                    || desc.to_lowercase().contains(&needle)
                                    || keys.to_lowercase().contains(&needle)
                            })
                            .collect();
                        let note = (*title == "help.sec_editor")
                            .then(|| (keys_text(VIEWER_ONLY_KEYS), t("help.e_blocked")))
                            .filter(|(keys, desc)| {
                                needle.is_empty()
                                    || desc.to_lowercase().contains(&needle)
                                    || keys.to_lowercase().contains(&needle)
                            });
                        if rows.is_empty() && note.is_none() {
                            continue;
                        }
                        any = true;
                        group(ui, palette, title);
                        card(ui, palette, |ui| {
                            if let Some((keys, desc)) = &note {
                                ui.horizontal_top(|ui| {
                                    key_caps(ui, palette, keys);
                                    ui.add_space(8.0);
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(format!("⚠  {desc}"))
                                                .size(13.0)
                                                .color(palette.accent_text),
                                        )
                                        .wrap(),
                                    );
                                });
                                if !rows.is_empty() {
                                    ui.add_space(4.0);
                                    ui.separator();
                                    ui.add_space(4.0);
                                }
                            }
                            for (i, (keys, desc, viewer_only)) in rows.iter().enumerate() {
                                if i > 0 {
                                    ui.add_space(6.0);
                                }
                                ui.horizontal_top(|ui| {
                                    key_caps(ui, palette, keys);
                                    ui.add_space(8.0);
                                    ui.vertical(|ui| {
                                        ui.spacing_mut().item_spacing.y = 1.0;
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(desc).size(13.0).color(palette.text),
                                            )
                                            .wrap(),
                                        );
                                        if *viewer_only {
                                            ui.label(
                                                RichText::new(t("help.viewer_only"))
                                                    .size(11.0)
                                                    .color(palette.grey),
                                            );
                                        }
                                    });
                                });
                            }
                        });
                    }
                    if !any {
                        ui.add_space(16.0);
                        ui.label(RichText::new(t("help.nothing")).color(palette.grey));
                    }
                    ui.add_space(4.0);
                });
        });
}
