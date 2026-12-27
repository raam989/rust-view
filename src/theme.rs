//! Colors and visuals: the Vid-Ripper palette (four styles, dark and light), applied to egui.
//! The only place where colors are defined.

use eframe::egui::{self, Color32, CornerRadius, Stroke};

use crate::settings::Background;

/// The named colors of one theme (the full Vid-Ripper set; some are for upcoming UI).
#[derive(Debug, Clone, Copy)]
#[allow(dead_code)]
pub struct Palette {
    pub bg: Color32,
    pub panel: Color32,
    pub border: Color32,
    pub control: Color32,
    pub control_hover: Color32,
    pub text: Color32,
    pub grey: Color32,
    pub danger: Color32,
    pub disabled_bg: Color32,
    pub disabled_fg: Color32,
    pub seg_track: Color32,
    pub seg_sel: Color32,
    pub accent: Color32,
    pub accent_hover: Color32,
    pub accent_fg: Color32,
    pub accent_text: Color32,
}

/// A complete theme: palette, corner radius (of buttons) and dark or light.
#[derive(Debug, Clone, Copy)]
pub struct Theme {
    pub palette: Palette,
    pub radius: u8,
    pub dark: bool,
}

const fn hex(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

type Row = [u32; 13];

fn row(key: &str, dark: bool) -> Row {
    match (key, dark) {
        ("PH", true) => [
            0x1c1c1e, 0x2a2a2d, 0x3d3d41, 0x38383c, 0x47474c, 0xf2f2f4, 0x9d9da3, 0xff6961,
            0x313134, 0x737378, 0x222225, 0x5a5a60, 0xff9001,
        ],
        ("PH", false) => [
            0xf4f4f6, 0xffffff, 0xdddde2, 0xfbfbfc, 0xe8e8ed, 0x1d1d1f, 0x6e6e73, 0xd70015,
            0xe6e6eb, 0xa3a3a8, 0xe3e3e9, 0xfdfdfe, 0xe67e00,
        ],
        ("YT", true) => [
            0x0f0f0f, 0x1e1e1e, 0x333333, 0x272727, 0x3a3a3a, 0xf1f1f1, 0xaaaaaa, 0xff4e45,
            0x222222, 0x717171, 0x181818, 0x505050, 0xff0033,
        ],
        ("YT", false) => [
            0xf9f9f9, 0xffffff, 0xe5e5e5, 0xf2f2f2, 0xe4e4e6, 0x0f0f0f, 0x606060, 0xc00010,
            0xececec, 0xa0a0a0, 0xe9e9e9, 0xfefefe, 0xe5002d,
        ],
        ("TV", true) => [
            0x0e0e10, 0x18181b, 0x2f2f35, 0x26262c, 0x35353b, 0xefeff1, 0xadadb8, 0xff6b6b,
            0x1f1f23, 0x6e6e78, 0x131315, 0x4a4a52, 0x9146ff,
        ],
        ("TV", false) => [
            0xf7f7f8, 0xffffff, 0xdedee3, 0xf2f2f4, 0xe6e6ea, 0x0e0e10, 0x53535f, 0xd4152e,
            0xececef, 0xa3a3ad, 0xe8e8ec, 0xfdfdfe, 0x772ce8,
        ],
        ("VD-win", true) => [
            0x202020, 0x2b2b2b, 0x3b3b3b, 0x2d2d2d, 0x383838, 0xfefefe, 0xa6a6a6, 0xff99a4,
            0x262626, 0x6d6d6d, 0x1c1c1c, 0x454545, 0x4cc2ff,
        ],
        ("VD-win", false) => [
            0xf3f3f3, 0xfbfbfb, 0xe5e5e5, 0xfdfdfd, 0xefefef, 0x1b1b1b, 0x5f5f5f, 0xc42b1c,
            0xebebeb, 0xa0a0a0, 0xe8e8e8, 0xfffffe, 0x005fb8,
        ],
        ("VD-linux", true) => [
            0x222226, 0x2e2e32, 0x3f3f44, 0x38383d, 0x45454b, 0xfdfdfd, 0x9a9a9f, 0xff7b63,
            0x2a2a2e, 0x6f6f74, 0x1d1d20, 0x55555b, 0x3584e4,
        ],
        ("VD-linux", false) => [
            0xfafafb, 0xffffff, 0xdedee2, 0xf6f6f7, 0xe8e8eb, 0x323233, 0x77767b, 0xc01c28,
            0xececee, 0xa6a6aa, 0xe6e6e9, 0xfefefe, 0x3584e4,
        ],
        (_, true) => [
            0x1e1e1e, 0x2c2c2e, 0x414144, 0x3a3a3c, 0x4a4a4d, 0xf5f5f7, 0xa1a1a6, 0xff6961,
            0x343437, 0x76767b, 0x2d2d30, 0x636366, 0x0a84ff,
        ], // VD-mac
        (_, false) => [
            0xf2f2f7, 0xffffff, 0xdcdce1, 0xfcfcfd, 0xe9e9ee, 0x1d1d1f, 0x6e6e73, 0xd70015,
            0xe5e5ea, 0xa1a1a6, 0xe4e4ea, 0xfdfdfe, 0x007aff,
        ],
    }
}

fn radius_of(key: &str) -> u8 {
    match key {
        "PH" => 10,
        "YT" | "VD-win" => 5,
        "TV" => 6,
        _ => 9,
    }
}

/// a + (b - a) * t, per channel.
fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(m(a.r(), b.r()), m(a.g(), b.g()), m(a.b(), b.b()))
}

fn luma(c: Color32) -> f32 {
    (0.2126 * c.r() as f32 + 0.7152 * c.g() as f32 + 0.0722 * c.b() as f32) / 255.0
}

/// The theme for a style ("VD", "PH", "YT", "TV") and mode ("system", "dark", "light").
pub fn theme_for(style: &str, mode: &str, system_dark: bool) -> Theme {
    let dark = match mode {
        "dark" => true,
        "light" => false,
        _ => system_dark,
    };
    let key = match style {
        "PH" | "YT" | "TV" => style,
        _ => crate::platform::native_theme_key(),
    };
    let r = row(key, dark).map(hex);
    let accent = r[12];
    let palette = Palette {
        bg: r[0],
        panel: r[1],
        border: r[2],
        control: r[3],
        control_hover: r[4],
        text: r[5],
        grey: r[6],
        danger: r[7],
        disabled_bg: r[8],
        disabled_fg: r[9],
        seg_track: r[10],
        seg_sel: r[11],
        accent,
        accent_hover: if dark {
            mix(accent, Color32::WHITE, 0.14)
        } else {
            mix(accent, Color32::BLACK, 0.1)
        },
        accent_fg: if luma(accent) < 0.55 {
            Color32::WHITE
        } else {
            hex(0x1b1b1e)
        },
        accent_text: if dark {
            mix(accent, Color32::WHITE, 0.25)
        } else {
            mix(accent, Color32::BLACK, 0.12)
        },
    };
    Theme {
        palette,
        radius: radius_of(key),
        dark,
    }
}

impl Theme {
    /// Applies the theme to egui (all widgets, windows, text).
    pub fn apply(&self, ctx: &egui::Context) {
        let p = &self.palette;
        let mut v = if self.dark {
            egui::Visuals::dark()
        } else {
            egui::Visuals::light()
        };
        let radius = CornerRadius::same(self.radius);
        v.panel_fill = p.panel;
        v.window_fill = p.panel;
        v.window_stroke = Stroke::new(1.0, p.border);
        v.window_corner_radius = CornerRadius::same(self.radius + 4);
        v.window_shadow = egui::Shadow {
            offset: [0, 4],
            blur: 16,
            spread: 0,
            color: Color32::from_black_alpha(60),
        };
        v.popup_shadow = v.window_shadow;
        v.extreme_bg_color = p.control;
        v.faint_bg_color = p.control;
        v.hyperlink_color = p.accent_text;
        v.error_fg_color = p.danger;
        v.warn_fg_color = p.danger;
        v.selection.bg_fill = p.accent;
        v.selection.stroke = Stroke::new(1.0, p.accent_fg);

        let w = &mut v.widgets;
        w.noninteractive.bg_fill = p.panel;
        w.noninteractive.weak_bg_fill = p.panel;
        w.noninteractive.bg_stroke = Stroke::new(1.0, p.border);
        w.noninteractive.fg_stroke = Stroke::new(1.0, p.text);
        for (state, fill) in [
            (&mut w.inactive, p.control),
            (&mut w.hovered, p.control_hover),
            (&mut w.open, p.control_hover),
        ] {
            state.bg_fill = fill;
            state.weak_bg_fill = fill;
            state.bg_stroke = Stroke::new(1.0, p.border);
            state.fg_stroke = Stroke::new(1.0, p.text);
            state.expansion = 0.0;
        }
        w.active.bg_fill = p.accent;
        w.active.weak_bg_fill = p.accent;
        w.active.bg_stroke = Stroke::new(1.0, p.accent);
        w.active.fg_stroke = Stroke::new(1.0, p.text);
        w.active.expansion = 0.0;
        for state in [
            &mut w.noninteractive,
            &mut w.inactive,
            &mut w.hovered,
            &mut w.active,
            &mut w.open,
        ] {
            state.corner_radius = radius;
        }
        // Keyboard focus: accent outline.
        w.hovered.bg_stroke = Stroke::new(1.0, p.border);
        ctx.set_visuals(v);
    }

    /// Background behind the image, for the GL clear: sRGB (gamma space) 0..1, as eframe expects.
    pub fn viewer_bg(&self, background: Background) -> [f32; 4] {
        let c = match background {
            Background::Theme => self.palette.bg,
            Background::Black => Color32::BLACK,
            Background::Gray => Color32::from_gray(0x80),
            Background::White => Color32::WHITE,
        };
        c.to_normalized_gamma_f32()
    }

    /// Text and icon color on top of the viewer background.
    pub fn on_viewer(&self, background: Background) -> Color32 {
        match background {
            Background::Theme => self.palette.grey,
            Background::Black | Background::Gray => Color32::from_gray(0xc8),
            Background::White => Color32::from_gray(0x50),
        }
    }
}

/// The colour of slider rails and of the outline of colour swatches: visible on the panel.
pub fn rail_color(v: &egui::Visuals) -> Color32 {
    let w = &v.widgets;
    if v.dark_mode {
        w.inactive.bg_fill
    } else {
        mix(w.noninteractive.bg_stroke.color, v.text_color(), 0.15)
    }
}

/// Adds sliders or colour buttons with a visible rail / outline (`rail_color`).
pub fn with_rails<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let rail = rail_color(ui.visuals());
    let before = ui.visuals().widgets.clone();
    let w = &mut ui.visuals_mut().widgets;
    for state in [&mut w.inactive, &mut w.hovered, &mut w.open] {
        state.bg_fill = rail;
    }
    let out = add(ui);
    ui.visuals_mut().widgets = before;
    out
}

/// The two squares of the transparency checkerboard.
pub const CHECKER: (Color32, Color32) = (Color32::from_gray(0x60), Color32::from_gray(0x48));

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn styles_and_modes_resolve() {
        let orange = theme_for("PH", "dark", false);
        assert_eq!(orange.palette.accent, hex(0xff9001));
        assert_eq!(orange.radius, 10);
        assert!(orange.dark);
        let light = theme_for("PH", "system", false);
        assert!(!light.dark);
        // Accent text color: light accents get dark text, dark accents white.
        assert_eq!(
            theme_for("TV", "dark", true).palette.accent_fg,
            Color32::WHITE
        );
    }

    /// WCAG contrast ratio of two colours.
    fn contrast(a: Color32, b: Color32) -> f32 {
        let l = |c: Color32| {
            let [r, g, b, _] = egui::Rgba::from(c).to_array();
            0.2126 * r + 0.7152 * g + 0.0722 * b + 0.05
        };
        (l(a) / l(b)).max(l(b) / l(a))
    }

    #[test]
    fn rails_and_selected_labels_are_visible_in_every_light_theme() {
        for style in ["VD", "PH", "YT", "TV"] {
            let theme = theme_for(style, "light", false);
            let ctx = egui::Context::default();
            ctx.set_theme(egui::Theme::Light);
            theme.apply(&ctx);
            let style_now = ctx.global_style();
            let v = &style_now.visuals;
            let p = &theme.palette;
            assert!(contrast(rail_color(v), p.panel) > 1.5, "{style}");
            // A selected label takes the selection's colour, any other the text colour.
            assert_eq!(v.override_text_color, None);
            assert_eq!(v.selection.stroke.color, p.accent_fg);
            assert_eq!(v.text_color(), p.text);
            assert_eq!(v.strong_text_color(), p.text);
        }
    }
}
