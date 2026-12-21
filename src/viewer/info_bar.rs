//! The info line at the bottom: name, size, format, zoom, position. Appears when the
//! mouse moves and fades out after a moment, so the image stays the main thing.

use eframe::egui::{self, Align2, Color32, FontId, Rect, Vec2};

use crate::i18n::{self, t_args};

/// How long the bar stays after the last mouse movement.
const SHOW_SECONDS: f64 = 2.0;
/// Height of the bar in points.
pub const HEIGHT: f32 = 28.0;

#[derive(Default)]
pub struct InfoBar {
    last_activity: f64,
}

/// What the bar shows.
pub struct Info {
    pub name: String,
    pub size: Option<[usize; 2]>,
    pub file_size: Option<u64>,
    pub format: Option<&'static str>,
    /// Format name made at run time (e.g. a video's extension).
    pub format_text: Option<String>,
    pub zoom_percent: Option<f32>,
    /// Animation: frame on screen (from 1), frame count, paused.
    pub animation: Option<(usize, usize, bool)>,
    pub position: Option<(usize, usize)>,
    /// The Edit (E) button on the right (an image is shown and the setting is on).
    pub edit_button: bool,
}

impl InfoBar {
    /// How visible the bars are now (0..1): shown on mouse movement, faded out after a
    /// moment. Call once per frame; `force` keeps them visible.
    pub fn visibility(&mut self, ctx: &egui::Context, force: bool) -> f32 {
        let now = ctx.input(|i| i.time);
        let moved = ctx.input(|i| i.pointer.delta() != Vec2::ZERO || i.pointer.any_pressed());
        if moved || force {
            self.last_activity = now;
        }
        let visible = now - self.last_activity < SHOW_SECONDS;
        let alpha = ctx.animate_bool_with_time(egui::Id::unique("info_bar"), visible, 0.25);
        if visible {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(SHOW_SECONDS));
        }
        alpha
    }

    /// Draws the bar with the `alpha` from `visibility`. Returns true if the Edit button
    /// was clicked.
    pub fn show(
        &self,
        ui: &egui::Ui,
        painter: &egui::Painter,
        area: Rect,
        info: &Info,
        alpha: f32,
        accent: Color32,
    ) -> bool {
        if alpha <= 0.0 {
            return false;
        }

        let mut parts = vec![info.name.clone()];
        if let Some([w, h]) = info.size {
            parts.push(format!("{w} × {h}"));
        }
        if let Some(bytes) = info.file_size {
            parts.push(i18n::file_size(bytes));
        }
        if let Some(format) = info.format {
            parts.push(format.to_owned());
        }
        if let Some(format) = &info.format_text {
            parts.push(format.clone());
        }
        if let Some(p) = info.zoom_percent {
            parts.push(t_args("viewer.zoom", &[("percent", &format!("{p:.0}"))]));
        }
        if let Some((frame, count, paused)) = info.animation {
            let key = if paused {
                "viewer.frame_paused"
            } else {
                "viewer.frame"
            };
            parts.push(t_args(
                key,
                &[("frame", &frame.to_string()), ("count", &count.to_string())],
            ));
        }
        if let Some((index, count)) = info.position {
            parts.push(t_args(
                "viewer.position",
                &[("index", &index.to_string()), ("count", &count.to_string())],
            ));
        }
        let text = parts.join("   ·   ");

        let bar = Rect::from_min_max(egui::pos2(area.left(), area.bottom() - HEIGHT), area.max);
        let fade = |c: Color32| c.gamma_multiply(alpha);
        painter.rect_filled(bar, 0.0, fade(Color32::from_black_alpha(150)));
        let font = FontId::proportional(13.0);
        let left = painter.text(
            bar.left_center() + Vec2::new(12.0, 0.0),
            Align2::LEFT_CENTER,
            text,
            font.clone(),
            fade(Color32::from_gray(0xe8)),
        );
        if info.edit_button {
            edit_button(ui, painter, bar, left.right(), font, alpha, accent)
        } else {
            false
        }
    }
}

/// The "✎ Edit  E" button at the right end of the bar: a faint outline, the E in a small
/// key cap; the accent colour on hover. Left out if it does not fit beside the text.
fn edit_button(
    ui: &egui::Ui,
    painter: &egui::Painter,
    bar: Rect,
    text_right: f32,
    font: FontId,
    alpha: f32,
    accent: Color32,
) -> bool {
    let fade = |c: Color32| c.gamma_multiply(alpha);
    let label = painter.layout_no_wrap(
        crate::i18n::t("viewer.edit_button"),
        font.clone(),
        Color32::PLACEHOLDER,
    );
    let key = painter.layout_no_wrap(
        "E".to_owned(),
        FontId::proportional(11.0),
        Color32::PLACEHOLDER,
    );
    let key_size = Vec2::new(key.size().x.max(8.0) + 8.0, 16.0);
    let size = Vec2::new(
        8.0 + 12.0 + 6.0 + label.size().x + 8.0 + key_size.x + 5.0,
        20.0,
    );
    let rect = Rect::from_center_size(
        egui::pos2(bar.right() - 8.0 - size.x / 2.0, bar.center().y),
        size,
    );
    if rect.left() < text_right + 24.0 {
        return false;
    }
    let response = ui
        .interact(
            rect,
            egui::Id::unique("info_bar_edit_button"),
            egui::Sense::click(),
        )
        .on_hover_text(crate::i18n::t("viewer.edit_button_tip"))
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let hovered = response.hovered();
    let text_colour = if hovered {
        accent
    } else {
        Color32::from_gray(0xc8)
    };
    let outline = if hovered {
        accent
    } else {
        Color32::from_gray(0x5a)
    };
    painter.rect(
        rect,
        5.0,
        fade(if hovered {
            Color32::from_white_alpha(14)
        } else {
            Color32::TRANSPARENT
        }),
        egui::Stroke::new(1.0, fade(outline)),
        egui::StrokeKind::Inside,
    );
    pencil(
        painter,
        egui::pos2(rect.left() + 14.0, rect.center().y),
        fade(text_colour),
    );
    painter.galley(
        egui::pos2(rect.left() + 26.0, rect.center().y - label.size().y / 2.0),
        label,
        fade(text_colour),
    );
    let key_rect = Rect::from_center_size(
        egui::pos2(rect.right() - 5.0 - key_size.x / 2.0, rect.center().y),
        key_size,
    );
    painter.rect_filled(key_rect, 3.0, fade(Color32::from_white_alpha(28)));
    painter.galley(key_rect.center() - key.size() / 2.0, key, fade(text_colour));
    response.clicked()
}

/// A small line pencil (12x12 points) centred at `c`, drawn so it takes the text colour
/// (the font has no plain one-colour pencil sign).
fn pencil(painter: &egui::Painter, c: egui::Pos2, colour: Color32) {
    let stroke = egui::Stroke::new(1.3, colour);
    let d = Vec2::new(1.0, -1.0).normalized();
    let n = Vec2::new(d.y, -d.x) * 2.2;
    let tip = c + Vec2::new(-5.5, 5.5);
    let base = tip + d * 3.5;
    let end = c + Vec2::new(5.0, -5.0);
    painter.add(egui::Shape::closed_line(
        vec![base + n, end + n, end - n, base - n],
        stroke,
    ));
    painter.add(egui::Shape::convex_polygon(
        vec![tip, base + n, base - n],
        colour,
        egui::Stroke::NONE,
    ));
    painter.line_segment([end - d * 2.5 + n, end - d * 2.5 - n], stroke);
}
