//! The info line at the bottom: size, format, zoom, position (the name is in the window's
//! title). Appears when the mouse moves and fades out after a moment, so the image stays the
//! main thing.

use eframe::egui::{self, Align2, Color32, FontId, Rect, Vec2};

use crate::editor::icons::{self, Icon};
use crate::i18n::{self, t_args};
use crate::marks::Mark;
use crate::viewer::{AnimationLimit, folder_slider};

/// How long the bar stays after the last mouse movement.
const SHOW_SECONDS: f64 = 4.0;
/// Height of the bar in points.
pub const HEIGHT: f32 = 28.0;

#[derive(Default)]
pub struct InfoBar {
    last_activity: f64,
    /// The folder slider is being dragged.
    drag: Option<Drag>,
    /// Where the slider was drawn last (developer actions aim at it).
    slider: Option<Rect>,
    /// Where the text ended at most, on this bar and with this many pictures: the slider
    /// starts after it, so it does not move from picture to picture.
    text_end: Option<(Rect, usize, f32)>,
}

/// A drag of the folder slider.
struct Drag {
    /// The bar and the slider on it as the drag began. The slider stays there: the text
    /// before it changes from picture to picture and would move it under the mouse.
    bar: Rect,
    slider: Rect,
    /// The last known place of the mouse.
    x: f32,
}

/// The folder as the slider shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FolderPos {
    /// The shown picture, from 0; None if the list does not have it.
    pub index: Option<usize>,
    /// Pictures in the list, at least 2.
    pub len: usize,
}

/// What the bar shows.
pub struct Info {
    pub size: Option<[usize; 2]>,
    pub file_size: Option<u64>,
    pub format: Option<&'static str>,
    /// Format name made at run time (e.g. a video's extension).
    pub format_text: Option<String>,
    /// A warning after the other data; shortened if there is no room.
    pub notice: Option<String>,
    pub zoom_percent: Option<f32>,
    pub position: Option<(usize, usize)>,
    /// The mark of the file: a star or a trash can before the text.
    pub mark: Option<Mark>,
    /// The filter in effect: a sign at the left end that turns it off.
    pub filter: Option<String>,
    /// The zoom is kept while paging: a sign beside the filter's that turns it off.
    pub keep_zoom: bool,
    /// The Edit (E) button on the right (an image is shown and the setting is on).
    pub edit_button: bool,
    /// The folder slider between the text and the button.
    pub slider: Option<FolderPos>,
}

impl InfoBar {
    /// Something happened that the bars should answer (e.g. a playback key): they show
    /// for another few seconds.
    pub fn mark_activity(&mut self, now: f64) {
        self.last_activity = now;
    }

    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }

    /// Forgets a drag (the bar went away under it). True if there was one.
    pub fn cancel_drag(&mut self) -> bool {
        self.slider = None;
        self.drag.take().is_some()
    }

    /// The slider of the last pass; None if it was not drawn.
    pub fn slider_rect(&self) -> Option<Rect> {
        self.slider
    }

    /// How visible the bars are now (0..1): shown on mouse movement, faded out after a
    /// moment. Call once per frame; `force` keeps them visible.
    pub fn visibility(&mut self, ctx: &egui::Context, force: bool) -> f32 {
        let now = ctx.input(|i| i.time);
        let moved = ctx.input(|i| i.pointer.delta() != Vec2::ZERO || i.pointer.any_pressed());
        if moved || force {
            self.last_activity = now;
        }
        let left = SHOW_SECONDS - (now - self.last_activity);
        let visible = left > 0.0;
        let alpha = ctx.animate_bool_with_time(egui::Id::unique("info_bar"), visible, 0.25);
        if visible {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(left + 0.01));
        }
        alpha
    }

    /// Draws the bar with the `alpha` from `visibility`. Returns what was clicked.
    /// `name_of`: the file name at a position of the list, for the slider's bubble.
    #[allow(clippy::too_many_arguments)]
    pub fn show(
        &mut self,
        ui: &egui::Ui,
        painter: &egui::Painter,
        area: Rect,
        info: &Info,
        alpha: f32,
        accent: Color32,
        name_of: &dyn Fn(usize) -> String,
    ) -> Option<Clicked> {
        self.slider = None;
        if alpha <= 0.0 {
            return None;
        }

        let mut parts = Vec::new();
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
        if let Some((index, count)) = info.position {
            parts.push(t_args(
                "viewer.position",
                &[("index", &index.to_string()), ("count", &count.to_string())],
            ));
        }
        if parts.is_empty()
            && !info.edit_button
            && info.mark.is_none()
            && info.filter.is_none()
            && !info.keep_zoom
        {
            return None;
        }
        let mut text = parts.join(SEPARATOR);

        let bar = Rect::from_min_max(egui::pos2(area.left(), area.bottom() - HEIGHT), area.max);
        let fade = |c: Color32| c.gamma_multiply(alpha);
        painter.rect_filled(bar, 0.0, fade(Color32::from_black_alpha(150)));
        let font = FontId::proportional(13.0);
        let text_color = fade(Color32::from_gray(0xe8));
        let mut start = 12.0;
        let mut clicked = None;
        if let Some(label) = &info.filter {
            let sign = Sign {
                id: "info_bar_filter_sign",
                icon: Some(Icon::Filter),
                label,
                tip: "filter.off_tip",
            };
            let (width, off) = sign.show(ui, painter, bar, 8.0, &font, alpha, accent);
            start = 8.0 + width + 14.0;
            if off {
                clicked = Some(Clicked::FilterOff);
            }
        }
        if info.keep_zoom {
            // After the filter's sign, else in its place.
            let left = if info.filter.is_some() {
                start - 8.0
            } else {
                8.0
            };
            let sign = Sign {
                id: "info_bar_keep_zoom_sign",
                icon: None,
                label: &i18n::t("viewer.keep_zoom"),
                tip: "viewer.keep_zoom_tip",
            };
            let (width, off) = sign.show(ui, painter, bar, left, &font, alpha, accent);
            start = left + width + 14.0;
            if off {
                clicked = Some(Clicked::KeepZoomOff);
            }
        }
        if let Some(mark) = info.mark {
            let icon = match mark {
                Mark::Favourite => Icon::Star,
                Mark::Rejected => Icon::Trash,
            };
            let place = Rect::from_center_size(
                egui::pos2(bar.left() + start + 7.0, bar.center().y),
                Vec2::splat(15.0),
            );
            icons::paint(painter, place, icon, text_color);
            start += 15.0 + 9.0;
        }
        if let Some(notice) = &info.notice {
            // The Edit button keeps its place (margins: 12 left, 8 right, 24 before it).
            let button = if info.edit_button {
                button_size(painter, &font).x + 24.0 + 8.0
            } else {
                12.0
            };
            text = with_notice(painter, &font, text, notice, bar.width() - start - button);
        }
        // A drag keeps its slider until the window changes size under it.
        let frozen = self
            .drag
            .as_ref()
            .filter(|d| d.bar == bar)
            .map(|d| d.slider);
        let at = bar.left_center() + Vec2::new(start, 0.0);
        // While dragging, a longer text ends before the slider.
        let text_painter = match frozen {
            Some(slider) => painter.with_clip_rect(Rect::from_min_max(
                bar.min,
                egui::pos2(slider.left() - 8.0, bar.bottom()),
            )),
            None => painter.clone(),
        };
        let text = text_painter.text(at, Align2::LEFT_CENTER, text, font.clone(), text_color);
        let text_right = text.right().max(at.x);
        // The button is left out if it does not fit beside the text.
        let button = info
            .edit_button
            .then(|| button_rect(painter, bar, &font))
            .filter(|r| match frozen {
                Some(slider) => r.left() >= slider.right(),
                None => r.left() >= text_right + 24.0,
            });
        if let Some(rect) = button
            && edit_button(ui, painter, rect, font, alpha, accent)
        {
            clicked = Some(Clicked::Edit);
        }
        if let Some(folder) = info.slider {
            let free = frozen.or_else(|| {
                let limit = button.map_or(bar.right() + 8.0, |r| r.left());
                let end = self
                    .text_end
                    .filter(|(b, len, _)| (*b, *len) == (bar, folder.len))
                    .map_or(text_right, |(.., end)| end.max(text_right));
                // A notice is long and rare: it does not count for the next pictures.
                if info.notice.is_none() {
                    self.text_end = Some((bar, folder.len, end));
                }
                folder_slider::free_rect(bar, end, limit)
                    .or_else(|| folder_slider::free_rect(bar, text_right, limit))
            });
            if let Some(rect) = free {
                clicked = self
                    .folder_slider(ui, painter, area, rect, folder, alpha, accent, name_of)
                    .or(clicked);
            }
        }
        clicked
    }

    /// The slider in `rect`: draws it and follows the mouse.
    #[allow(clippy::too_many_arguments)]
    fn folder_slider(
        &mut self,
        ui: &egui::Ui,
        painter: &egui::Painter,
        area: Rect,
        rect: Rect,
        folder: FolderPos,
        alpha: f32,
        accent: Color32,
        name_of: &dyn Fn(usize) -> String,
    ) -> Option<Clicked> {
        self.slider = Some(rect);
        let bar = Rect::from_min_max(egui::pos2(area.left(), rect.top()), area.max);
        let response = ui
            .interact(
                rect,
                egui::Id::unique("info_bar_folder_slider"),
                egui::Sense::CLICK | egui::Sense::DRAG,
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let held = response.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_down());
        let pointer = response.interact_pointer_pos().map(|p| p.x);
        let mut clicked = None;
        if held && let Some(x) = pointer {
            self.drag = Some(Drag {
                bar,
                slider: rect,
                x,
            });
            clicked = Some(Clicked::Jump(folder_slider::index_at(x, folder.len, rect)));
        } else if let Some(x) = pointer
            .filter(|_| {
                response.clicked() || response.drag_stopped_by(egui::PointerButton::Primary)
            })
            .or_else(|| self.drag.as_ref().map(|d| d.x))
        {
            self.drag = None;
            clicked = Some(Clicked::Release(folder_slider::index_at(
                x, folder.len, rect,
            )));
        }
        let dragged = self
            .drag
            .as_ref()
            .map(|d| folder_slider::index_at(d.x, folder.len, rect));
        let handle = dragged
            .or(folder.index)
            .map(|i| folder_slider::x_of(i, folder.len, rect));
        folder_slider::paint(painter, rect, handle, alpha, accent);
        if let (Some(index), Some(x)) = (dragged, handle) {
            let above = egui::pos2(x, bar.top() - 4.0);
            folder_slider::bubble(ui.ctx(), area, above, index, folder.len, &name_of(index));
        }
        clicked
    }
}

/// What was clicked on the bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Clicked {
    Edit,
    FilterOff,
    KeepZoomOff,
    /// The slider is held over this position of the list.
    Jump(usize),
    /// The slider was let go (or clicked) there.
    Release(usize),
}

/// A clickable sign at the left end of the bar: something is in effect, a click ends it.
struct Sign<'a> {
    id: &'static str,
    icon: Option<Icon>,
    label: &'a str,
    /// Locale key of the hover text.
    tip: &'static str,
}

impl Sign<'_> {
    /// Draws it `left` points from the left end. Returns its width and whether it was
    /// clicked.
    #[allow(clippy::too_many_arguments)]
    fn show(
        &self,
        ui: &egui::Ui,
        painter: &egui::Painter,
        bar: Rect,
        left: f32,
        font: &FontId,
        alpha: f32,
        accent: Color32,
    ) -> (f32, bool) {
        let fade = |c: Color32| c.gamma_multiply(alpha);
        let text =
            painter.layout_no_wrap(self.label.to_owned(), font.clone(), Color32::PLACEHOLDER);
        let icon_width = if self.icon.is_some() { 12.0 + 6.0 } else { 0.0 };
        let size = Vec2::new(8.0 + icon_width + text.size().x + 8.0, 20.0);
        let rect = Rect::from_min_size(egui::pos2(bar.left() + left, bar.center().y - 10.0), size);
        let response = ui
            .interact(rect, egui::Id::unique(self.id), egui::Sense::click())
            .on_hover_text(i18n::t(self.tip))
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let color = fade(if response.hovered() {
            accent
        } else {
            Color32::from_gray(0xe8)
        });
        painter.rect_stroke(
            rect,
            6.0,
            egui::Stroke::new(1.0, fade(Color32::from_white_alpha(70))),
            egui::StrokeKind::Inside,
        );
        if let Some(icon) = self.icon {
            let place = Rect::from_center_size(
                egui::pos2(rect.left() + 14.0, rect.center().y),
                Vec2::splat(12.0),
            );
            icons::paint(painter, place, icon, color);
        }
        painter.galley(
            egui::pos2(
                rect.left() + 8.0 + icon_width,
                rect.center().y - text.size().y / 2.0,
            ),
            text,
            color,
        );
        (size.x, response.clicked())
    }
}

/// Full screen with a filter on: a small funnel in the top left corner of the picture.
pub fn paint_filter_sign(painter: &egui::Painter, area: Rect) {
    let centre = area.min + Vec2::splat(22.0);
    painter.circle_filled(centre, 12.0, Color32::from_black_alpha(130));
    let rect = Rect::from_center_size(centre, Vec2::splat(14.0));
    icons::paint(painter, rect, Icon::Filter, Color32::from_white_alpha(200));
}

const SEPARATOR: &str = "   ·   ";

/// What the bar says about an animation that is too large.
pub fn limit_text(limit: AnimationLimit) -> String {
    match limit {
        AnimationLimit::FirstFrames(count) => t_args(
            "viewer.animation_first_frames",
            &[("count", &count.to_string())],
        ),
        AnimationLimit::StillOnly => i18n::t("viewer.animation_still"),
    }
}

/// `text` followed by the notice, the whole at most `max_width` wide: the notice is cut
/// short with "…", or left out when hardly anything of it would fit.
fn with_notice(
    painter: &egui::Painter,
    font: &FontId,
    text: String,
    notice: &str,
    max_width: f32,
) -> String {
    let width = |s: &str| {
        painter
            .layout_no_wrap(s.to_owned(), font.clone(), Color32::PLACEHOLDER)
            .size()
            .x
    };
    let head = if text.is_empty() {
        text.clone()
    } else {
        format!("{text}{SEPARATOR}")
    };
    let full = format!("{head}{notice}");
    if width(&full) <= max_width {
        return full;
    }
    let mut short: Vec<char> = notice.chars().collect();
    while short.len() > 8 {
        short.pop();
        let candidate = format!("{head}{}…", short.iter().collect::<String>().trim_end());
        if width(&candidate) <= max_width {
            return candidate;
        }
    }
    text
}

/// `name` cut in the middle with "…" until `width` says it fits.
pub fn elide_middle(name: &str, max: f32, width: impl Fn(&str) -> f32) -> String {
    if width(name) <= max {
        return name.to_owned();
    }
    let chars: Vec<char> = name.chars().collect();
    let short = |keep: usize| {
        let tail = keep / 2;
        let head: String = chars[..keep - tail].iter().collect();
        let end: String = chars[chars.len() - tail..].iter().collect();
        format!("{head}…{end}")
    };
    let (mut fits, mut too_long) = (0, chars.len());
    while too_long - fits > 1 {
        let keep = (fits + too_long) / 2;
        if width(&short(keep)) <= max {
            fits = keep;
        } else {
            too_long = keep;
        }
    }
    short(fits)
}

fn label_galley(painter: &egui::Painter, font: &FontId) -> std::sync::Arc<egui::Galley> {
    painter.layout_no_wrap(
        crate::i18n::t("viewer.edit_button"),
        font.clone(),
        Color32::PLACEHOLDER,
    )
}

fn key_galley(painter: &egui::Painter) -> std::sync::Arc<egui::Galley> {
    painter.layout_no_wrap(
        "E".to_owned(),
        FontId::proportional(11.0),
        Color32::PLACEHOLDER,
    )
}

/// The key cap of the E.
fn key_size(painter: &egui::Painter) -> Vec2 {
    Vec2::new(key_galley(painter).size().x.max(8.0) + 8.0, 16.0)
}

fn button_size(painter: &egui::Painter, font: &FontId) -> Vec2 {
    let label = label_galley(painter, font).size().x;
    Vec2::new(
        8.0 + 12.0 + 6.0 + label + 8.0 + key_size(painter).x + 5.0,
        20.0,
    )
}

/// Where the Edit button sits: at the right end of the bar.
fn button_rect(painter: &egui::Painter, bar: Rect, font: &FontId) -> Rect {
    let size = button_size(painter, font);
    Rect::from_center_size(
        egui::pos2(bar.right() - 8.0 - size.x / 2.0, bar.center().y),
        size,
    )
}

/// The "✎ Edit  E" button: a faint outline, the E in a small key cap; the accent colour on
/// hover.
fn edit_button(
    ui: &egui::Ui,
    painter: &egui::Painter,
    rect: Rect,
    font: FontId,
    alpha: f32,
    accent: Color32,
) -> bool {
    let fade = |c: Color32| c.gamma_multiply(alpha);
    let label = label_galley(painter, &font);
    let key = key_galley(painter);
    let key_size = key_size(painter);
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
    // The same pencil as in the editor's panel.
    icons::paint(
        painter,
        Rect::from_center_size(
            egui::pos2(rect.left() + 14.0, rect.center().y),
            Vec2::splat(14.0),
        ),
        Icon::Brush,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bar_leaves_four_seconds_after_the_mouse_stops() {
        let ctx = egui::Context::default();
        let mut bar = InfoBar::default();
        let mut at = |time: f64, mouse: Option<f32>| {
            let input = egui::RawInput {
                time: Some(time),
                events: mouse
                    .map(|x| egui::Event::PointerMoved(egui::pos2(x, 5.0)))
                    .into_iter()
                    .collect(),
                ..Default::default()
            };
            let mut alpha = 0.0;
            let mut output = ctx.run_ui(input, |ui| alpha = bar.visibility(ui.ctx(), false));
            output.textures_delta.clear();
            alpha
        };
        at(10.0, Some(5.0));
        at(10.1, Some(50.0));
        assert_eq!(at(11.0, None), 1.0);
        assert_eq!(at(14.0, None), 1.0);
        at(14.2, None);
        assert_eq!(at(15.0, None), 0.0);
        // The next movement brings it back.
        at(20.0, Some(90.0));
        assert_eq!(at(21.0, None), 1.0);
    }

    #[test]
    fn a_long_notice_is_cut_to_the_room_left() {
        crate::i18n::test_language::set("de");
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let painter = ui.painter();
            let font = FontId::proportional(13.0);
            let notice = limit_text(AnimationLimit::FirstFrames(320));
            assert!(notice.contains("320"), "{notice}");
            let data = "320 × 240   ·   9 KB".to_owned();
            let width = |s: &str| {
                painter
                    .layout_no_wrap(s.to_owned(), font.clone(), Color32::WHITE)
                    .size()
                    .x
            };
            let full = with_notice(painter, &font, data.clone(), &notice, 2000.0);
            assert_eq!(full, format!("{data}{SEPARATOR}{notice}"));
            let cut = with_notice(painter, &font, data.clone(), &notice, 300.0);
            assert!(cut.starts_with(&data) && cut.ends_with('…'), "{cut}");
            assert!(width(&cut) <= 300.0);
            // No room: the data stays, the notice goes.
            let none = with_notice(painter, &font, data.clone(), &notice, 140.0);
            assert_eq!(none, data);
        });
        output.textures_delta.clear();
    }
}
