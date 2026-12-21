//! The About window (Rust-View menu > About Rust-View): the banner with the cat, name,
//! version and credit, a new version notice, a short description, the key features, and
//! the support and source code buttons. Cards like the settings and help windows.

use eframe::egui::{self, RichText, Vec2};

use crate::i18n::{t, t_args};
use crate::theme::Palette;
use crate::ui::credit::{CREDIT, KOFI_URL, REPO_URL};
use crate::ui::settings_window::card;

/// Width of the content column, in points.
const WIDTH: f32 = 420.0;
/// Copyright line at the bottom.
pub const COPYRIGHT: &str = "© 2026 2six · MIT License";
/// The banner (2x) and the GitHub mark (white, tinted), made by scripts/make_about_banner.py.
const BANNER_PNG: &[u8] = include_bytes!("../../assets/about-banner.png");
const GITHUB_PNG: &[u8] = include_bytes!("../../assets/github-mark.png");
/// Feature lines, in order.
const FEATURES: [&str; 6] = [
    "about.f_open",
    "about.f_formats",
    "about.f_edit",
    "about.f_grid",
    "about.f_batch",
    "about.f_more",
];

/// A built-in PNG as a texture, decoded once (on first show) and kept in egui's memory.
fn texture(ctx: &egui::Context, name: &str, png: &[u8]) -> Option<egui::TextureHandle> {
    let id = egui::Id::unique(("about_texture", name));
    if let Some(handle) = ctx.data(|d| d.get_temp::<egui::TextureHandle>(id)) {
        return Some(handle);
    }
    let image = image::load_from_memory_with_format(png, image::ImageFormat::Png)
        .map_err(|e| log::warn!("about: {name}: {e}"))
        .ok()?
        .to_rgba8();
    let size = [image.width() as usize, image.height() as usize];
    let color = egui::ColorImage::from_rgba_unmultiplied(size, image.as_raw());
    let handle = ctx.load_texture(name, color, egui::TextureOptions::LINEAR);
    ctx.data_mut(|d| d.insert_temp(id, handle.clone()));
    Some(handle)
}

/// A button like the ones at the bottom of the editor panel, opening `url`.
fn link_button(ui: &mut egui::Ui, width: f32, content: impl Into<egui::WidgetText>, url: &str) {
    let button = egui::Button::new(content).min_size(Vec2::new(width, 28.0));
    if ui
        .add(button)
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(url)
        .clicked()
    {
        crate::platform::open_external(url);
    }
}

/// "♥  Buy me a coffee" with a red heart.
fn coffee_text(ui: &egui::Ui, palette: &Palette) -> egui::text::LayoutJob {
    let font = egui::TextStyle::Button.resolve(ui.style());
    let mut job = egui::text::LayoutJob::default();
    let format = |color| egui::TextFormat::simple(font.clone(), color);
    job.append("♥", 0.0, format(palette.danger));
    job.append(&t("support.kofi"), 7.0, format(palette.text));
    job
}

/// The accent card with the newer version and a download button.
fn update_card(ui: &mut egui::Ui, palette: &Palette, newer: &str) {
    let radius = ui.visuals().widgets.inactive.corner_radius.nw + 4;
    egui::Frame::new()
        .fill(palette.accent.gamma_multiply(0.16))
        .stroke(egui::Stroke::new(1.0, palette.accent))
        .corner_radius(egui::CornerRadius::same(radius))
        .inner_margin(egui::Margin::symmetric(16, 12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new(t_args("about.update_title", &[("version", newer)]))
                            .size(14.0)
                            .strong()
                            .color(palette.text),
                    );
                    ui.label(
                        RichText::new(t_args(
                            "about.update_current",
                            &[("version", env!("CARGO_PKG_VERSION"))],
                        ))
                        .size(12.0)
                        .color(palette.grey),
                    );
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let label = RichText::new(t("about.download")).color(palette.accent_fg);
                    let button = egui::Button::new(label)
                        .fill(palette.accent)
                        .min_size(Vec2::new(0.0, 28.0));
                    if ui
                        .add(button)
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                    {
                        crate::platform::open_external(crate::update::RELEASES_PAGE);
                    }
                });
            });
        });
    ui.add_space(8.0);
}

/// A card with a bold title and free content.
fn titled_card(
    ui: &mut egui::Ui,
    palette: &Palette,
    title: &str,
    content: impl FnOnce(&mut egui::Ui),
) {
    card(ui, palette, |ui| {
        ui.label(
            RichText::new(t(title))
                .size(14.0)
                .strong()
                .color(palette.text),
        );
        ui.add_space(4.0);
        content(ui);
    });
}

/// Shows the window while `open`.
pub fn show(ctx: &egui::Context, open: &mut bool, palette: &Palette) {
    if !*open {
        return;
    }
    let measured_id = egui::Id::unique("about_content_height");
    let (measured, chrome) = ctx
        .data(|d| d.get_temp::<(f32, f32)>(measured_id))
        .unwrap_or((640.0, 48.0));
    let max_height = (ctx.content_rect().height() - 70.0).max(240.0);
    let frame = egui::Frame::window(&ctx.global_style()).fill(palette.bg);
    egui::Window::new(t("about.title"))
        .open(open)
        .collapsible(false)
        .resizable(false)
        .frame(frame)
        .pivot(egui::Align2::CENTER_CENTER)
        .default_pos(ctx.content_rect().center())
        .movable(true)
        .fixed_size([WIDTH + 24.0, (measured + chrome).min(max_height)])
        .show(ctx, |ui| {
            ui.set_width(WIDTH);
            let output = egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.set_width(WIDTH);
                    content(ui, palette);
                });
            let height = output.content_size.y;
            let lost = (measured + chrome).min(max_height) - output.inner_rect.height();
            if (height - measured).abs() > 0.5 || (lost - chrome).abs() > 0.5 {
                ui.ctx()
                    .data_mut(|d| d.insert_temp(measured_id, (height, lost.max(0.0))));
                ui.ctx().request_repaint();
            }
        });
}

fn content(ui: &mut egui::Ui, palette: &Palette) {
    ui.add_space(4.0);
    if let Some(banner) = texture(ui.ctx(), "about_banner", BANNER_PNG) {
        let size = banner.resolution_vec2();
        let height = WIDTH * size.y / size.x;
        ui.add(egui::Image::new((banner.id(), Vec2::new(WIDTH, height))));
    }
    ui.add_space(8.0);
    ui.vertical_centered(|ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.label(
            RichText::new("Rust-View")
                .size(22.0)
                .strong()
                .color(palette.text),
        );
        ui.label(
            RichText::new(t_args(
                "about.version",
                &[("version", env!("CARGO_PKG_VERSION"))],
            ))
            .size(13.0)
            .color(palette.grey),
        );
        ui.label(RichText::new(CREDIT).size(12.0).color(palette.grey));
    });
    ui.add_space(12.0);

    if let Some(newer) = crate::update::newer_version() {
        update_card(ui, palette, &newer);
    }
    titled_card(ui, palette, "about.what_title", |ui| {
        ui.add(
            egui::Label::new(
                RichText::new(t("about.what"))
                    .size(13.0)
                    .color(palette.text),
            )
            .wrap(),
        );
        ui.add_space(10.0);
        ui.label(
            RichText::new(t("about.features_title"))
                .size(14.0)
                .strong()
                .color(palette.text),
        );
        ui.add_space(4.0);
        ui.spacing_mut().item_spacing.y = 4.0;
        for key in FEATURES {
            ui.horizontal_top(|ui| {
                let (rect, _) = ui.allocate_exact_size(Vec2::new(10.0, 17.0), egui::Sense::hover());
                ui.painter()
                    .circle_filled(rect.center(), 2.5, palette.accent);
                ui.add(
                    egui::Label::new(RichText::new(t(key)).size(13.0).color(palette.text)).wrap(),
                );
            });
        }
    });

    let gap = ui.spacing().item_spacing.x;
    let half = (WIDTH - gap) / 2.0;
    ui.horizontal(|ui| {
        link_button(ui, half, coffee_text(ui, palette), KOFI_URL);
        let mut job = egui::text::LayoutJob::default();
        let font = egui::TextStyle::Button.resolve(ui.style());
        job.append(
            &t("app_menu.source"),
            0.0,
            egui::TextFormat::simple(font, palette.text),
        );
        let github = texture(ui.ctx(), "github_mark", GITHUB_PNG);
        let button = match github {
            Some(mark) => egui::Button::image_and_text(
                egui::Image::new((mark.id(), Vec2::splat(14.0))).tint(palette.text),
                job,
            ),
            None => egui::Button::new(job),
        }
        .min_size(Vec2::new(half, 28.0));
        if ui
            .add(button)
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(REPO_URL)
            .clicked()
        {
            crate::platform::open_external(REPO_URL);
        }
    });
    ui.add_space(10.0);
    ui.vertical_centered(|ui| {
        ui.label(RichText::new(COPYRIGHT).size(11.0).color(palette.grey));
    });
    ui.add_space(4.0);
}
