//! Every slider of the tool options: its label, its range and the widest value it can show.
//! Both layouts add the same slider; only the arrangement around it differs.

use eframe::egui::{self, Slider};

use super::Toolbar;
use crate::editor::Tool;
use crate::editor::effects::watermark::Placement;
use crate::i18n::t;

/// A value set with a slider.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Param {
    Angle,
    Opacity,
    Width,
    BrushSize,
    Block,
    Blur,
    Brightness,
    Contrast,
    Gamma,
    Saturation,
    Amount,
    SharpenRadius,
    BlurRadius,
    WmSize,
    WmOpacity,
    WmMargin,
    WmRotation,
}

impl Param {
    pub(super) fn label_key(self) -> &'static str {
        match self {
            Self::Angle => "edit.angle",
            Self::Opacity | Self::WmOpacity => "edit.opacity",
            Self::Width => "edit.line_width",
            Self::BrushSize => "edit.brush_size",
            Self::Block => "edit.block",
            Self::Blur => "edit.strength",
            Self::Brightness => "edit.brightness",
            Self::Contrast => "edit.contrast",
            Self::Gamma => "edit.gamma",
            Self::Saturation => "edit.saturation",
            Self::Amount => "edit.amount",
            Self::SharpenRadius | Self::BlurRadius => "edit.radius",
            Self::WmSize => "edit.wm_size",
            Self::WmMargin => "edit.wm_margin",
            Self::WmRotation => "edit.wm_rotation",
        }
    }

    /// The longest text the number box can show (the row reserves this much).
    pub(super) fn widest(self) -> &'static str {
        match self {
            Self::Angle => "-45.0°",
            Self::Opacity | Self::WmOpacity => "100 %",
            Self::Width | Self::BrushSize => "400 px",
            Self::Block | Self::Blur => "200 px",
            Self::Brightness | Self::Contrast | Self::Saturation => "-100",
            Self::Gamma => "0.00",
            Self::Amount => "500%",
            Self::SharpenRadius => "10.0 px",
            Self::BlurRadius => "50.0 px",
            Self::WmSize => "100.0 %",
            Self::WmMargin => "20.0 %",
            Self::WmRotation => "-180°",
        }
    }

    /// Whether the slider can be used now (the margin only counts for the nine places).
    pub(super) fn enabled(self, bar: &Toolbar) -> bool {
        match self {
            Self::WmMargin => matches!(bar.effects.wm_placement, Placement::Anchor(_)),
            // A filled shape has no outline.
            Self::Width => !(bar.draw.fill && bar.shape_tool()),
            _ => true,
        }
    }

    /// Adds the slider alone, with its number box.
    pub(super) fn add(self, ui: &mut egui::Ui, bar: &mut Toolbar) {
        crate::theme::with_rails(ui, |ui| self.slider(ui, bar));
    }

    fn slider(self, ui: &mut egui::Ui, bar: &mut Toolbar) {
        let draw = &mut *bar.draw;
        let fx = &mut *bar.effects;
        match self {
            Self::Angle => {
                if let Tool::Straighten { degrees, .. } = &mut bar.editor.tool {
                    ui.add(
                        Slider::new(degrees, -45.0..=45.0)
                            .step_by(0.1)
                            .fixed_decimals(1)
                            .suffix("°"),
                    );
                }
            }
            Self::Opacity => {
                let mut percent = (draw.opacity * 100.0).round();
                let slider = Slider::new(&mut percent, 1.0..=100.0)
                    .suffix(" %")
                    .fixed_decimals(0);
                if ui.add(slider).changed() {
                    draw.opacity = percent / 100.0;
                }
            }
            Self::Width => width_slider(ui, &mut draw.width),
            Self::BrushSize => width_slider(ui, &mut draw.retouch_width),
            Self::Block => {
                ui.add(
                    Slider::new(&mut draw.block, 2..=200)
                        .logarithmic(true)
                        .suffix(" px"),
                );
            }
            Self::Blur => {
                ui.add(
                    Slider::new(&mut draw.blur, 1..=200)
                        .logarithmic(true)
                        .suffix(" px"),
                );
            }
            Self::Brightness => {
                ui.add(Slider::new(&mut fx.brightness, -100..=100));
            }
            Self::Contrast => {
                ui.add(Slider::new(&mut fx.contrast, -100..=100));
            }
            Self::Gamma => {
                let slider = Slider::new(&mut fx.gamma, 0.1..=5.0)
                    .logarithmic(true)
                    .fixed_decimals(2);
                ui.add(slider);
            }
            Self::Saturation => {
                ui.add(Slider::new(&mut fx.saturation, -100..=100));
            }
            Self::Amount => {
                ui.add(Slider::new(&mut fx.sharpen_amount, 0..=500).suffix("%"));
            }
            Self::SharpenRadius => {
                let slider = Slider::new(&mut fx.sharpen_radius, 0.5..=10.0)
                    .fixed_decimals(1)
                    .suffix(" px");
                ui.add(slider);
            }
            Self::BlurRadius => {
                let slider = Slider::new(&mut fx.blur_radius, 0.5..=50.0)
                    .logarithmic(true)
                    .fixed_decimals(1)
                    .suffix(" px");
                ui.add(slider);
            }
            Self::WmSize => {
                let slider = if fx.wm_image {
                    Slider::new(&mut fx.wm_image_size, 1.0..=100.0).fixed_decimals(0)
                } else {
                    Slider::new(&mut fx.wm_text_size, 1.0..=50.0).fixed_decimals(1)
                };
                ui.add(slider.suffix(" %"));
            }
            Self::WmOpacity => {
                ui.add(Slider::new(&mut fx.wm_opacity, 1..=100).suffix(" %"));
            }
            Self::WmMargin => {
                let slider = Slider::new(&mut fx.wm_margin, 0.0..=20.0)
                    .fixed_decimals(1)
                    .suffix(" %");
                ui.add(slider);
            }
            Self::WmRotation => {
                let slider = Slider::new(&mut fx.wm_rotation, -180.0..=180.0)
                    .step_by(1.0)
                    .fixed_decimals(0)
                    .suffix("°");
                ui.add(slider);
            }
        }
    }

    /// Label above, slider below (the left panel and the More window).
    pub(super) fn stacked(self, ui: &mut egui::Ui, bar: &mut Toolbar) {
        ui.label(t(self.label_key()));
        self.add(ui, bar);
    }
}

/// A brush / line width in image pixels.
fn width_slider(ui: &mut egui::Ui, width: &mut f32) {
    ui.add(
        Slider::new(width, 1.0..=400.0)
            .logarithmic(true)
            .fixed_decimals(0)
            .suffix(" px"),
    );
}
