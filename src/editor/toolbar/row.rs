//! The second row of the panel across the top: the name of the tool, its options side by
//! side, and a little further its actions. What does not fit is in the More window.

use eframe::egui::{self, Align, Layout, RichText, TextStyle, Vec2, vec2};

use super::fit::{Item, fit};
use super::param::Param;
use super::top::ROW;
use super::{Toolbar, effects, more, options};
use crate::editor::Tool;
use crate::editor::draw_tool::PaintTool;
use crate::editor::effects::EffectKind;
use crate::i18n::t;

/// Width of the rail of a slider in the row.
const SLIDER: f32 = 90.0;
const FONT: f32 = 160.0;
const WM_CONTENT: f32 = 200.0;
/// The most recent colours that are remembered (see `DrawSettings`).
const RECENT: f32 = 8.0;
/// Room for the spinner, kept also while nothing runs so that nothing moves.
const SPINNER: f32 = 16.0;
/// Narrower than this the hint says nothing.
const HINT_MIN: f32 = 60.0;

/// One option of a tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Control {
    Aspect,
    CropValues,
    Lossless,
    Slider(Param),
    AutoCrop,
    Color,
    Fill,
    Recent,
    Font,
    SizeBold,
    Background,
    Shape,
    Colors,
    Dither,
    WmKind,
    WmContent,
    WmFont,
    WmStyle,
    WmPlace,
}

/// The options of the active tool in display order, each with its priority in the row
/// (higher stays longer). `None`: it never fits a row, only the More window has it.
pub(super) fn controls(bar: &Toolbar) -> Vec<(Control, Option<u8>)> {
    use Control as C;
    let mut list: Vec<(Control, u8)> = match bar.editor.tool {
        Tool::Crop => vec![(C::Aspect, 9), (C::CropValues, 5), (C::Lossless, 4)],
        Tool::Straighten { .. } => vec![(C::Slider(Param::Angle), 9), (C::AutoCrop, 5)],
        Tool::Effect(EffectKind::Adjust) => vec![
            (C::Slider(Param::Brightness), 9),
            (C::Slider(Param::Contrast), 8),
            (C::Slider(Param::Gamma), 7),
            (C::Slider(Param::Saturation), 6),
        ],
        Tool::Effect(EffectKind::Sharpen) => vec![
            (C::Slider(Param::Amount), 9),
            (C::Slider(Param::SharpenRadius), 8),
        ],
        Tool::Effect(EffectKind::Blur) => vec![(C::Slider(Param::BlurRadius), 9)],
        Tool::Effect(EffectKind::ColorDepth) => vec![(C::Colors, 9), (C::Dither, 8)],
        Tool::Effect(EffectKind::Watermark) => vec![
            (C::WmKind, 9),
            (C::WmContent, 8),
            (C::Slider(Param::WmSize), 7),
            (C::Slider(Param::WmOpacity), 6),
            (C::WmFont, 5),
            (C::WmStyle, 4),
            (C::Slider(Param::WmRotation), 3),
            (C::Slider(Param::WmMargin), 2),
        ],
        Tool::Paint(tool) => match tool {
            PaintTool::Brush | PaintTool::Line | PaintTool::Arrow => vec![
                (C::Color, 9),
                (C::Slider(Param::Opacity), 6),
                (C::Slider(Param::Width), 8),
                (C::Recent, 2),
            ],
            PaintTool::Rect | PaintTool::Ellipse => vec![
                (C::Color, 9),
                (C::Slider(Param::Opacity), 6),
                (C::Slider(Param::Width), 8),
                (C::Fill, 7),
                (C::Recent, 2),
            ],
            PaintTool::Text => vec![
                (C::Font, 9),
                (C::SizeBold, 8),
                (C::Color, 7),
                (C::Slider(Param::Opacity), 4),
                (C::Background, 3),
                (C::Recent, 2),
            ],
            PaintTool::Pixelate => vec![(C::Shape, 6), (C::Slider(Param::Block), 9)],
            PaintTool::Blur => vec![(C::Shape, 6), (C::Slider(Param::Blur), 9)],
            PaintTool::Clone | PaintTool::Heal | PaintTool::Erase => {
                vec![(C::Slider(Param::BrushSize), 9)]
            }
        },
    };
    let grid = bar.editor.plan().is_some();
    list.retain(|(c, _)| match c {
        C::Lossless => grid,
        C::Recent => !bar.draw.recent.is_empty(),
        C::WmFont | C::WmStyle => !bar.effects.wm_image,
        _ => true,
    });
    let mut list: Vec<_> = list.into_iter().map(|(c, p)| (c, Some(p))).collect();
    if bar.editor.tool == Tool::Effect(EffectKind::Watermark) {
        list.push((C::WmPlace, None));
    }
    list
}

/// Widths of texts in the current style, for measuring controls before they are drawn.
struct Measure<'a>(&'a egui::Ui);

impl Measure<'_> {
    fn text(&self, text: &str, style: TextStyle) -> f32 {
        let ui = self.0;
        let font = style.resolve(ui.style());
        ui.fonts_mut(|f| f.layout_no_wrap(text.to_owned(), font, egui::Color32::WHITE))
            .size()
            .x
            .ceil()
    }

    fn label(&self, key: &str) -> f32 {
        self.text(&t(key), TextStyle::Body)
    }

    fn button(&self, text: &str) -> f32 {
        let spacing = self.0.spacing();
        (self.text(text, TextStyle::Button) + 2.0 * spacing.button_padding.x).max(0.0)
    }

    fn checkbox(&self, key: &str) -> f32 {
        let spacing = self.0.spacing();
        spacing.icon_width + spacing.icon_spacing + self.text(&t(key), TextStyle::Button) + 2.0
    }

    /// A number box that shows `widest` without growing.
    fn number(&self, widest: &str) -> f32 {
        self.button(widest).max(self.0.spacing().interact_size.x)
    }
}

impl Control {
    /// The room this control takes in the row: its widest state, so that no value can move
    /// its neighbours or change what fits.
    pub(super) fn width(self, ui: &egui::Ui, bar: &Toolbar) -> f32 {
        let m = Measure(ui);
        let gap = ui.spacing().item_spacing.x;
        let color = ui.spacing().interact_size.x;
        match self {
            Self::Aspect => m.label("edit.aspect") + 90.0 + 28.0 + 2.0 * gap + 2.0,
            Self::CropValues => {
                let image = bar.image();
                let number = m.number(&image[0].max(image[1]).to_string());
                let letters: f32 = ["X", "Y", "W", "H"]
                    .iter()
                    .map(|l| m.text(l, TextStyle::Body))
                    .sum();
                letters + 4.0 * number + 7.0 * gap
            }
            Self::Lossless => m.checkbox("edit.lossless_crop"),
            Self::Slider(p) => {
                let extra = match p {
                    Param::Angle | Param::WmRotation => m.button("0") + gap,
                    _ => 0.0,
                };
                m.label(p.label_key()) + SLIDER + m.number(p.widest()) + 2.0 * gap + extra
            }
            Self::AutoCrop => m.checkbox("edit.auto_crop"),
            Self::Color => m.label("edit.color") + color + 22.0 + 2.0 * gap,
            Self::Fill => m.checkbox("edit.fill"),
            Self::Recent => RECENT * 16.0 + (RECENT - 1.0) * gap,
            Self::Font => m.label("edit.font") + gap + FONT,
            Self::SizeBold => m.number("2000 px") + gap + m.button("B"),
            Self::Background => m.checkbox("edit.background") + gap + color,
            Self::Shape => m.label("edit.region_shape") + 2.0 * (28.0 + gap),
            Self::Colors => m.label("edit.colors") + gap + 120.0,
            Self::Dither => m.checkbox("edit.dither"),
            Self::WmKind => m.button(&t("edit.wm_text")) + m.button(&t("edit.wm_image")) + gap,
            Self::WmContent => WM_CONTENT.max(m.button(&t("edit.wm_choose")) + gap + 60.0),
            Self::WmFont => FONT,
            Self::WmStyle => m.button("B") + gap + color,
            Self::WmPlace => 0.0,
        }
    }

    /// The control on one line.
    pub(super) fn row(self, ui: &mut egui::Ui, bar: &mut Toolbar, width: f32) {
        let ready = bar.ready();
        match self {
            Self::Aspect => {
                ui.add_enabled_ui(ready, |ui| {
                    ui.label(t("edit.aspect"));
                    options::aspect(ui, bar);
                });
            }
            Self::CropValues => {
                let widest = bar.image().into_iter().max().unwrap_or(1).to_string();
                ui.spacing_mut().interact_size.x = Measure(ui).number(&widest);
                ui.add_enabled_ui(ready, |ui| options::crop_values(ui, bar, false));
            }
            Self::Lossless => {
                ui.add_enabled_ui(ready, |ui| options::lossless_checkbox(ui, bar));
            }
            Self::Slider(p) => {
                ui.spacing_mut().slider_width = SLIDER;
                ui.spacing_mut().interact_size.x = Measure(ui).number(p.widest());
                ui.add_enabled_ui(p.enabled(bar), |ui| {
                    p.stacked(ui, bar);
                    match p {
                        Param::Angle => options::zero_angle(ui, bar),
                        Param::WmRotation => effects::wm_zero_rotation(ui, bar),
                        _ => {}
                    }
                });
            }
            Self::AutoCrop => options::auto_crop(ui, bar),
            Self::Color => {
                ui.label(t("edit.color"));
                options::color_and_eyedropper(ui, bar);
            }
            Self::Fill => options::fill_checkbox(ui, bar),
            Self::Recent => options::recent_colors(ui, bar),
            Self::Font => {
                ui.label(t("edit.font"));
                options::font_combo(ui, bar, FONT, true);
            }
            Self::SizeBold => {
                ui.spacing_mut().interact_size.x = Measure(ui).number("2000 px");
                options::size_and_bold(ui, bar);
            }
            Self::Background => options::text_background(ui, bar),
            Self::Shape => {
                ui.label(t("edit.region_shape"));
                options::region_shapes(ui, bar);
            }
            Self::Colors => {
                ui.label(t("edit.colors"));
                effects::depth_colors(ui, bar);
            }
            Self::Dither => effects::dither(ui, bar),
            Self::WmKind => effects::wm_kind(ui, bar),
            Self::WmContent => {
                if bar.effects.wm_image {
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                    effects::wm_image(ui, bar);
                } else {
                    effects::wm_text(ui, bar, width - 8.0);
                }
            }
            Self::WmFont => effects::wm_font(ui, bar, FONT, true),
            Self::WmStyle => effects::wm_style(ui, bar),
            Self::WmPlace => effects::wm_place(ui, bar),
        }
    }
}

/// The room `actions` takes; 0 for a tool without any.
fn actions_width(ui: &egui::Ui, bar: &Toolbar) -> f32 {
    let m = Measure(ui);
    let gap = ui.spacing().item_spacing.x;
    let button = |key: &str| m.button(&t(key));
    let finish = button("edit.apply") + gap + button("files.cancel");
    match bar.editor.tool {
        Tool::Crop => button("edit.crop"),
        Tool::Straighten { .. } => finish,
        Tool::Effect(_) => effects::RESET_WIDTH + gap + button("edit.original") + gap + finish,
        Tool::Paint(PaintTool::Pixelate | PaintTool::Blur) => button("edit.apply"),
        Tool::Paint(_) => 0.0,
    }
}

/// The buttons that finish the tool (they never leave the row).
fn actions(ui: &mut egui::Ui, bar: &mut Toolbar) {
    match bar.editor.tool {
        Tool::Crop => {
            ui.add_enabled_ui(bar.ready(), |ui| options::crop_button(ui, bar));
        }
        Tool::Straighten { .. } => {
            options::apply_straighten(ui, bar);
            options::cancel_button(ui, bar);
        }
        Tool::Effect(kind) => {
            effects::reset_button(ui, kind, bar);
            effects::original_button(ui, bar);
            effects::apply_effect(ui, kind, bar);
            options::cancel_button(ui, bar);
        }
        Tool::Paint(PaintTool::Pixelate | PaintTool::Blur) => options::apply_region(ui, bar),
        Tool::Paint(_) => {}
    }
}

fn name_key(tool: Tool) -> &'static str {
    match tool {
        Tool::Crop => "edit.tool_crop",
        Tool::Straighten { .. } => "edit.straighten",
        Tool::Effect(kind) => kind.label_key(),
        Tool::Paint(tool) => tool.name_key(),
    }
}

/// Fills the row from the left.
pub(super) fn show(ui: &mut egui::Ui, bar: &mut Toolbar) {
    ui.spacing_mut().item_spacing.x = 4.0;

    let list = controls(bar);
    let widths: Vec<f32> = list.iter().map(|(c, _)| c.width(ui, bar)).collect();
    let items: Vec<Item> = list
        .iter()
        .zip(&widths)
        .filter_map(|(&(_, priority), &width)| priority.map(|priority| Item { width, priority }))
        .collect();
    let extra = items.len() < list.len();

    let m = Measure(ui);
    let gap = ui.spacing().item_spacing.x;
    // The effects' names come from their menu items, which end in an ellipsis.
    let mut name = t(name_key(bar.editor.tool));
    name.truncate(name.trim_end_matches('…').len());
    let name_width = m.text(&name, TextStyle::Body);
    let more_width = m.button(&t("edit.more"));
    let actions_width = actions_width(ui, bar);
    let end = ACTIONS_GAP + actions_width + SPINNER + 3.0 * gap;
    let room = ui.available_width() - name_width - end - 2.0 * gap - SEPARATION;
    let plan = fit(&items, room, gap + SEPARATION, more_width, extra);

    let mut shown = plan.shown.iter();
    let mut in_row = Vec::new();
    let mut hidden = Vec::new();
    for (&(control, priority), &width) in list.iter().zip(&widths) {
        if priority.is_some() && shown.next() == Some(&true) {
            in_row.push((control, width));
        } else {
            hidden.push(control);
        }
    }

    let name = RichText::new(name).color(bar.palette.text);
    ui.add(egui::Label::new(name).extend());
    for (control, width) in in_row {
        ui.add_space(SEPARATION);
        item(ui, bar, control, width);
    }
    let button = plan.more.then(|| {
        ui.add_space(SEPARATION);
        more::button(ui, bar)
    });
    if actions_width > 0.0 {
        ui.add_space(ACTIONS_GAP);
        actions(ui, bar);
    }
    let (spinner, _) = ui.allocate_exact_size(Vec2::splat(SPINNER), egui::Sense::hover());
    if bar.editor.busy() {
        egui::Spinner::new().paint_at(ui, spinner);
    }
    // The hint gives way before any control does.
    if let Some(key) = options::hint_key(bar.editor)
        && hidden.is_empty()
        && ui.available_width() - SEPARATION >= HINT_MIN
    {
        ui.add_space(SEPARATION);
        let text = RichText::new(t(key)).color(bar.palette.grey);
        ui.add(egui::Label::new(text).truncate());
    }

    more::window(ui.ctx(), bar, button, &hidden);
}

/// One control in its place of `width` points.
pub(super) fn item(
    ui: &mut egui::Ui,
    bar: &mut Toolbar,
    control: Control,
    width: f32,
) -> egui::Response {
    let size = vec2(width, ROW);
    ui.allocate_ui_with_layout(size, Layout::left_to_right(Align::Center), |ui| {
        // The colour swatches are last: they take only what they need.
        if control != Control::Recent {
            ui.set_min_width(width);
        }
        control.row(ui, bar, width);
    })
    .response
}

/// Extra space between two controls.
const SEPARATION: f32 = 8.0;
/// Extra space between the options and the buttons that finish the tool.
const ACTIONS_GAP: f32 = 24.0;
