//! The text tool's drawing: the text becomes a small SVG, drawn by resvg with the system
//! fonts (no font code of our own).

use resvg::tiny_skia::{self, Rect};
use resvg::usvg;

/// What to write and how.
#[derive(Debug, Clone, PartialEq)]
pub struct TextSpec {
    pub text: String,
    pub family: String,
    /// Font size in image pixels.
    pub size: f32,
    pub bold: bool,
    pub color: [u8; 3],
    /// 0..1
    pub opacity: f32,
    /// A filled box behind the text.
    pub background: Option<[u8; 3]>,
}

/// Line distance, in font sizes.
const LINE: f32 = 1.25;

/// A laid out text: the drawing and its bounds, relative to the text's top left corner.
pub struct Layout {
    tree: usvg::Tree,
    pub bounds: Rect,
}

impl Layout {
    /// Draws at `transform` (the text's top left corner is at 0, 0 before it).
    pub fn draw(&self, pixmap: &mut tiny_skia::PixmapMut, transform: tiny_skia::Transform) {
        resvg::render(&self.tree, transform, pixmap);
    }
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn hex([r, g, b]: [u8; 3]) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}

fn text_svg(spec: &TextSpec, background: Option<Rect>) -> String {
    let s = spec.size;
    let mut svg = String::from(r#"<svg xmlns="http://www.w3.org/2000/svg" width="1" height="1">"#);
    if let (Some(bg), Some(color)) = (background, spec.background) {
        svg += &format!(
            r#"<rect x="{}" y="{}" width="{}" height="{}" rx="{}" fill="{}" fill-opacity="{}"/>"#,
            bg.x(),
            bg.y(),
            bg.width(),
            bg.height(),
            s * 0.12,
            hex(color),
            spec.opacity
        );
    }
    svg += &format!(
        r#"<text font-family="'{}', sans-serif" font-size="{s}" font-weight="{}" fill="{}" fill-opacity="{}" xml:space="preserve">"#,
        escape(&spec.family).replace('\'', ""),
        if spec.bold { "bold" } else { "normal" },
        hex(spec.color),
        spec.opacity
    );
    for (i, line) in spec.text.lines().enumerate() {
        let y = s * (0.9 + i as f32 * LINE);
        svg += &format!(r#"<tspan x="0" y="{y}">{}</tspan>"#, escape(line));
    }
    svg += "</text></svg>";
    svg
}

fn parse(svg: &str) -> Option<usvg::Tree> {
    let resolvers = usvg::Resolvers {
        font: &*crate::fonts::RESOLVER,
        ..usvg::Resolvers::default()
    };
    usvg::Tree::from_str(svg, &usvg::Options::default(), &resolvers)
        .map_err(|e| log::warn!("text layout failed: {e}"))
        .ok()
}

/// Lays out the text. None if there is nothing to draw.
pub fn layout(spec: &TextSpec) -> Option<Layout> {
    if spec.text.trim().is_empty() || spec.size <= 0.0 {
        return None;
    }
    let tree = parse(&text_svg(spec, None))?;
    let glyphs = tree.root().abs_bounding_box()?;
    if spec.background.is_none() {
        let bounds = glyphs.outset(1.0, 1.0)?;
        return Some(Layout { tree, bounds });
    }
    let pad = spec.size * 0.25;
    let lines = spec.text.lines().count().max(1) as f32;
    let box_rect = Rect::from_ltrb(
        glyphs.left().min(0.0) - pad,
        -pad * 0.5,
        glyphs.right() + pad,
        spec.size * (lines - 1.0) * LINE + spec.size * 1.15 + pad * 0.5,
    )?;
    let tree = parse(&text_svg(spec, Some(box_rect)))?;
    let bounds = box_rect.outset(1.0, 1.0)?;
    Some(Layout { tree, bounds })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(text: &str) -> TextSpec {
        TextSpec {
            text: text.into(),
            family: crate::fonts::default_family(),
            size: 40.0,
            bold: false,
            color: [255, 0, 0],
            opacity: 1.0,
            background: None,
        }
    }

    #[test]
    fn text_has_size_and_lines_grow_downwards() {
        let one = layout(&spec("Hello <&>")).unwrap();
        assert!(one.bounds.width() > 60.0 && one.bounds.height() > 20.0);
        let two = layout(&spec("Hello\nworld")).unwrap();
        assert!(two.bounds.height() > one.bounds.height() + 30.0);
        assert!(layout(&spec("  ")).is_none());
    }

    #[test]
    fn background_covers_the_glyphs() {
        let plain = layout(&spec("Ág")).unwrap();
        let mut with_bg = spec("Ág");
        with_bg.background = Some([0, 0, 0]);
        let boxed = layout(&with_bg).unwrap();
        let (p, b) = (plain.bounds, boxed.bounds);
        assert!(b.left() <= p.left() && b.right() >= p.right());
        assert!(b.top() <= p.top() + 1.0 && b.bottom() >= p.bottom() - 1.0);
    }
}
