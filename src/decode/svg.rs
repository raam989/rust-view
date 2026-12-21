//! SVG and SVGZ through `resvg`. A vector image has no pixels of its own: it is drawn at the
//! size the screen needs, and drawn again, larger, when zooming in.

use eframe::egui::ColorImage;
use resvg::{tiny_skia, usvg};

use super::{DecodeError, DecodedImage, Orientation};

/// Largest side of the drawing for a zoomed-in ("full") request (and at most the maximum zoom).
const FULL_SIDE: f32 = 8192.0;
/// Largest side drawn at all (memory guard against huge declared sizes).
const MAX_SIDE: f32 = 16384.0;

/// Looks like SVG text (or gzip-compressed SVGZ)?
pub fn is_svg(bytes: &[u8]) -> bool {
    if bytes.starts_with(&[0x1f, 0x8b]) {
        return true; // gzip: only SVGZ among our formats
    }
    let head = &bytes[..bytes.len().min(4096)];
    let text = String::from_utf8_lossy(head);
    let trimmed = text.trim_start_matches('\u{feff}').trim_start();
    trimmed.starts_with('<') && text.contains("<svg")
}

/// SVG by content, or by the file extension: a `.svg` / `.svgz` file that starts like XML
/// (or gzip) is SVG even if `<svg` comes after more than 4 KB of comments or a DOCTYPE.
pub fn is_svg_file(bytes: &[u8], path: &std::path::Path) -> bool {
    if is_svg(bytes) {
        return true;
    }
    let named = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("svg") || e.eq_ignore_ascii_case("svgz"));
    let head = &bytes[..bytes.len().min(64)];
    let text = String::from_utf8_lossy(head);
    named
        && text
            .trim_start_matches('\u{feff}')
            .trim_start()
            .starts_with('<')
}

/// Draws the SVG at the size it appears on a `target`-sized screen when fitted (small images
/// stay 1:1, like every other format); `None` draws it large for zooming in.
pub fn decode(bytes: &[u8], target: Option<[usize; 2]>) -> Result<DecodedImage, DecodeError> {
    let resolvers = usvg::Resolvers {
        font: &*crate::fonts::RESOLVER,
        ..usvg::Resolvers::default()
    };
    let tree = usvg::Tree::from_data(bytes, &usvg::Options::default(), &resolvers)
        .map_err(|e| DecodeError::Corrupt(e.to_string()))?;
    let size = tree.size();
    let (w, h) = (size.width(), size.height());
    let scale = render_scale(w, h, target);
    let pw = (w * scale).round().max(1.0) as u32;
    let ph = (h * scale).round().max(1.0) as u32;
    let mut pixmap = tiny_skia::Pixmap::new(pw, ph).ok_or(DecodeError::TooLarge)?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(pw as f32 / w, ph as f32 / h),
        &mut pixmap.as_mut(),
    );
    let image = ColorImage::from_rgba_premultiplied([pw as usize, ph as usize], pixmap.data());
    Ok(DecodedImage {
        image,
        original_size: [w.round().max(1.0) as usize, h.round().max(1.0) as usize],
        orientation: Orientation::Normal,
        format: "SVG",
        has_alpha: true,
        file_size: 0,
        decode_ms: 0.0,
        animation_source: None,
        // A screen-sized drawing can be redrawn sharper; the large one is final.
        refinable: target.is_some(),
        high_depth: false,
    })
}

/// Drawing scale (pixels per SVG unit) for an image of `w` x `h` units.
fn render_scale(w: f32, h: f32, target: Option<[usize; 2]>) -> f32 {
    let wanted = match target {
        Some([tw, th]) => (tw as f32 / w).min(th as f32 / h).min(1.0),
        None => (crate::viewer::view::MAX_PHYSICAL_ZOOM.min(FULL_SIDE / w.max(h))).max(1.0),
    };
    wanted.min(MAX_SIDE / w.max(h))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drawn_at_screen_size_and_large_for_zoom() {
        assert_eq!(render_scale(100.0, 50.0, Some([1000, 1000])), 1.0);
        assert_eq!(render_scale(4000.0, 2000.0, Some([1000, 1000])), 0.25);
        assert_eq!(render_scale(100.0, 50.0, None), 32.0);
        assert_eq!(render_scale(1000.0, 500.0, None), 8.192);
        assert_eq!(render_scale(10_000.0, 10.0, None), 1.0);
        // Never above the memory guard.
        assert_eq!(render_scale(100_000.0, 10.0, None), 0.16384);
    }

    #[test]
    fn detects_svg_text_and_rejects_other_text() {
        assert!(is_svg(
            b"<?xml version=\"1.0\"?>\n<svg xmlns=\"...\"></svg>"
        ));
        assert!(is_svg("\u{feff}  <svg></svg>".as_bytes()));
        assert!(!is_svg(b"hello <svg"));
        assert!(!is_svg(b"\x89PNG\r\n"));
    }

    #[test]
    fn the_extension_rescues_svgs_with_a_long_preamble() {
        let mut long = b"<?xml version=\"1.0\"?><!-- ".to_vec();
        long.extend(std::iter::repeat_n(b'x', 5000));
        long.extend_from_slice(b" --><svg xmlns=\"http://www.w3.org/2000/svg\"/>");
        assert!(!is_svg(&long), "the 4 KB sniff misses it");
        assert!(is_svg_file(&long, std::path::Path::new("a.SVG")));
        assert!(!is_svg_file(&long, std::path::Path::new("a.txt")));
        assert!(!is_svg_file(b"\x89PNG....", std::path::Path::new("a.svg")));
    }
}
