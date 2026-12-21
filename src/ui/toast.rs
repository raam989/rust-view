//! A short message at the top of the window, optionally with an Undo button.
//! No confirmation dialogs: the action happens, and it can be taken back from here.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use eframe::egui::{self, RichText};

use crate::i18n::t;
use crate::theme::Palette;

pub struct Toast {
    text: String,
    error: bool,
    /// Shows the Undo button.
    undo: bool,
    /// Which undo entry the button takes back (set by the app when the toast is shown).
    undo_id: Option<u64>,
    /// Shows a "Show in Finder" button for this file.
    reveal: Option<PathBuf>,
    /// Shows a button that opens the screen recording settings.
    screen_settings: bool,
    since: Instant,
}

/// What the user clicked on a toast.
#[derive(Debug, PartialEq)]
pub enum Clicked {
    Nothing,
    Undo,
    Reveal(PathBuf),
    ScreenSettings,
}

/// Fade in and fade out time (medium fast).
const FADE_IN: Duration = Duration::from_millis(200);
const FADE_OUT: Duration = Duration::from_millis(250);
/// The toast slides down this far while it fades in.
const SLIDE: f32 = 6.0;

/// Smooth start and end (0..1 -> 0..1).
fn ease(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Opacity (0..1) at `age` for a toast living `life`, and when the next change is due
/// (None: it is changing now, draw every frame).
fn opacity(age: Duration, life: Duration) -> (f32, Option<Duration>) {
    let fade_out_at = life.saturating_sub(FADE_OUT);
    if age < FADE_IN {
        (ease(age.as_secs_f32() / FADE_IN.as_secs_f32()), None)
    } else if age < fade_out_at {
        (1.0, Some(fade_out_at - age))
    } else {
        let left = life.saturating_sub(age);
        (ease(left.as_secs_f32() / FADE_OUT.as_secs_f32()), None)
    }
}

/// How long a message stays: longer when it can be undone.
fn lifetime(long: bool) -> Duration {
    Duration::from_secs(if long { 8 } else { 4 })
}

impl Toast {
    pub fn info(text: String) -> Self {
        Self {
            text,
            error: false,
            undo: false,
            undo_id: None,
            reveal: None,
            screen_settings: false,
            since: Instant::now(),
        }
    }

    pub fn error(text: String) -> Self {
        Self {
            text,
            error: true,
            undo: false,
            undo_id: None,
            reveal: None,
            screen_settings: false,
            since: Instant::now(),
        }
    }

    pub fn with_undo(mut self, undo: bool) -> Self {
        self.undo = undo;
        self
    }

    /// The undo entry this toast belongs to (None if it has no Undo button).
    pub fn undo_id(&self) -> Option<u64> {
        self.undo.then_some(self.undo_id).flatten()
    }

    pub fn set_undo_id(&mut self, id: u64) {
        self.undo_id = Some(id);
    }

    /// The entry was taken back or buried under newer ones: the button goes.
    pub fn drop_undo(&mut self) {
        self.undo = false;
    }

    pub fn has_undo(&self) -> bool {
        self.undo
    }

    pub fn with_reveal(mut self, path: Option<PathBuf>) -> Self {
        self.reveal = path;
        self
    }

    pub fn with_screen_settings(mut self) -> Self {
        self.screen_settings = true;
        self
    }

    fn long(&self) -> bool {
        self.undo || self.reveal.is_some() || self.screen_settings
    }

    pub fn expired(&self) -> bool {
        self.since.elapsed() > lifetime(self.long())
    }

    /// Draws the toast and tells what was clicked.
    pub fn show(&self, ctx: &egui::Context, palette: &Palette) -> Clicked {
        let (alpha, next) = opacity(self.since.elapsed(), lifetime(self.long()));
        match next {
            Some(wait) => ctx.request_repaint_after(wait),
            None => ctx.request_repaint(),
        }
        let entering = self.since.elapsed() < FADE_IN;
        let offset = if entering { (1.0 - alpha) * SLIDE } else { 0.0 };
        let mut clicked = Clicked::Nothing;
        egui::Area::new(egui::Id::unique("toast"))
            .anchor(egui::Align2::CENTER_TOP, [0.0, 14.0 - offset])
            .order(egui::Order::Foreground)
            .interactable(alpha > 0.5)
            .show(ctx, |ui| {
                ui.multiply_opacity(alpha);
                egui::Frame::new()
                    .fill(palette.panel)
                    .stroke(egui::Stroke::new(
                        1.0,
                        if self.error {
                            palette.danger
                        } else {
                            palette.border
                        },
                    ))
                    .corner_radius(ui.visuals().widgets.inactive.corner_radius)
                    .inner_margin(egui::Margin::symmetric(14, 8))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let color = if self.error {
                                palette.danger
                            } else {
                                palette.text
                            };
                            ui.label(RichText::new(&self.text).color(color));
                            if self.undo {
                                ui.add_space(8.0);
                                let button = egui::Button::new(
                                    RichText::new(t("files.undo")).color(palette.accent_fg),
                                )
                                .fill(palette.accent);
                                if ui.add(button).clicked() {
                                    clicked = Clicked::Undo;
                                }
                            }
                            if self.screen_settings {
                                ui.add_space(8.0);
                                let button = egui::Button::new(
                                    RichText::new(t("screenshot.open_settings"))
                                        .color(palette.accent_fg),
                                )
                                .fill(palette.accent);
                                if ui.add(button).clicked() {
                                    clicked = Clicked::ScreenSettings;
                                }
                            }
                            if let Some(path) = &self.reveal {
                                ui.add_space(8.0);
                                let button = egui::Button::new(
                                    RichText::new(t(crate::platform::reveal_key()))
                                        .color(palette.accent_fg),
                                )
                                .fill(palette.accent);
                                if ui.add(button).clicked() {
                                    clicked = Clicked::Reveal(path.clone());
                                }
                            }
                        });
                    });
            });
        clicked
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fades_in_stays_and_fades_out() {
        let life = Duration::from_secs(4);
        let ms = Duration::from_millis;
        assert_eq!(opacity(ms(0), life).0, 0.0);
        let (mid_in, next) = opacity(ms(100), life);
        assert!(mid_in > 0.3 && mid_in < 0.7 && next.is_none());
        // Fully visible: no repaint until the fade out starts.
        assert_eq!(opacity(ms(1000), life), (1.0, Some(ms(2750))));
        let (mid_out, next) = opacity(ms(3875), life);
        assert!(mid_out > 0.3 && mid_out < 0.7 && next.is_none());
        assert_eq!(opacity(life, life).0, 0.0);
    }
}
