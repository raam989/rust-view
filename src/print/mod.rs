//! Printing (⌘P), UI-free parts: the picture to print and its resolution.
//!
//! The paper is white, so transparent pixels are composited over white here, and the picture
//! goes to the system printing code as plain RGB.

pub mod layout;

use std::io::Cursor;

use eframe::egui::ColorImage;

use crate::decode::Orientation;
use crate::editor::pixels::Pixels;

/// A picture ready to print: RGB, no alpha.
pub struct PrintImage {
    pub width: u32,
    pub height: u32,
    pub rgb: Vec<u8>,
    /// Resolution in dots per inch, if the file says so.
    pub dpi: Option<f32>,
}

impl PrintImage {
    /// From egui pixels (premultiplied alpha): over white, `c' + (255 - a)`.
    pub fn from_color_image(image: &ColorImage, dpi: Option<f32>) -> Self {
        let mut rgb = Vec::with_capacity(image.pixels().len() * 3);
        for p in image.pixels() {
            let [r, g, b, a] = p.to_array();
            let back = 255 - a;
            rgb.extend([
                r.saturating_add(back),
                g.saturating_add(back),
                b.saturating_add(back),
            ]);
        }
        Self {
            width: image.resolution()[0] as u32,
            height: image.resolution()[1] as u32,
            rgb,
            dpi,
        }
    }

    /// From the editor's pixels (straight alpha): `c * a + 255 * (1 - a)`.
    pub fn from_pixels(pixels: &Pixels, dpi: Option<f32>) -> Self {
        let mut rgb = Vec::with_capacity(pixels.data.len() * 3);
        for &[r, g, b, a] in &pixels.data {
            let a = u32::from(a);
            let mix = |c: u8| ((u32::from(c) * a + 255 * (255 - a) + 127) / 255) as u8;
            rgb.extend([mix(r), mix(g), mix(b)]);
        }
        Self {
            width: pixels.width as u32,
            height: pixels.height as u32,
            rgb,
            dpi,
        }
    }

    /// PNG bytes (fast compression: printing is rare, waiting is not welcome).
    pub fn to_png(&self) -> Result<Vec<u8>, String> {
        use image::ImageEncoder;
        use image::codecs::png::{CompressionType, FilterType, PngEncoder};
        let mut out = Vec::new();
        PngEncoder::new_with_quality(&mut out, CompressionType::Fast, FilterType::Adaptive)
            .write_image(
                &self.rgb,
                self.width,
                self.height,
                image::ExtendedColorType::Rgb8,
            )
            .map_err(|e| e.to_string())?;
        Ok(out)
    }
}

/// Decodes `path` at full size, upright (file orientation + the on-screen turn).
pub fn load(path: &std::path::Path, turn: Orientation) -> Result<PrintImage, String> {
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let dpi = dpi_from_exif(&bytes);
    let decoded = crate::decode::decode(path, None).map_err(|e| format!("{e:?}"))?;
    let image = decoded.image;
    let (pixels, size) = decoded
        .orientation
        .then(turn)
        .apply(image.pixels(), image.resolution());
    Ok(PrintImage::from_color_image(
        &ColorImage::new(size, pixels),
        dpi,
    ))
}

/// The resolution an EXIF block names (XResolution + ResolutionUnit), in dpi.
pub fn dpi_from_exif(bytes: &[u8]) -> Option<f32> {
    use exif::{In, Tag, Value};
    let exif = exif::Reader::new()
        .read_from_container(&mut Cursor::new(bytes))
        .ok()?;
    let x = exif.get_field(Tag::XResolution, In::PRIMARY)?;
    let Value::Rational(v) = &x.value else {
        return None;
    };
    let mut dpi = v.first()?.to_f64() as f32;
    // 2 = inch (the default), 3 = centimetre.
    let unit = exif
        .get_field(Tag::ResolutionUnit, In::PRIMARY)
        .and_then(|f| f.value.get_uint(0))
        .unwrap_or(2);
    if unit == 3 {
        dpi *= 2.54;
    }
    (dpi.is_finite() && (1.0..=10_000.0).contains(&dpi)).then_some(dpi)
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::Color32;

    #[test]
    fn transparent_pixels_become_white() {
        let img = ColorImage::new(
            [2, 1],
            vec![Color32::TRANSPARENT, Color32::from_rgb(10, 20, 30)],
        );
        let p = PrintImage::from_color_image(&img, None);
        assert_eq!(p.rgb, [255, 255, 255, 10, 20, 30]);
    }

    #[test]
    fn straight_alpha_is_mixed_with_white() {
        let px = Pixels::new(2, 1, vec![[0, 0, 0, 0], [0, 0, 0, 255]]);
        let p = PrintImage::from_pixels(&px, Some(72.0));
        assert_eq!(p.rgb, [255, 255, 255, 0, 0, 0]);
        let half = Pixels::new(1, 1, vec![[0, 0, 0, 128]]);
        let v = PrintImage::from_pixels(&half, None).rgb[0];
        assert!((126..=128).contains(&v));
    }

    #[test]
    fn png_roundtrip_has_the_size() {
        let p = PrintImage {
            width: 3,
            height: 2,
            rgb: vec![200; 18],
            dpi: None,
        };
        let png = p.to_png().unwrap();
        let back = image::load_from_memory(&png).unwrap();
        assert_eq!((back.width(), back.height()), (3, 2));
    }

    #[test]
    fn no_exif_no_dpi() {
        assert_eq!(dpi_from_exif(b"not an image"), None);
    }
}
