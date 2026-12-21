//! Every non-JPEG format, through the `image` crate.

use std::path::Path;

use eframe::egui::{Color32, ColorImage};
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader};
use std::io::Cursor;

use super::color::{self, Layout};
use super::{DecodeError, DecodedImage, Orientation};

/// `path` is only used when the content does not tell the format (TGA has no signature).
pub fn decode(bytes: &[u8], path: &Path) -> Result<DecodedImage, DecodeError> {
    let format = image::guess_format(bytes)
        .or_else(|_| ImageFormat::from_path(path))
        .map_err(|_| DecodeError::Unsupported)?;
    let error = |e: image::ImageError| match e {
        image::ImageError::Unsupported(_) => DecodeError::Unsupported,
        image::ImageError::Limits(_) => DecodeError::TooLarge,
        other => DecodeError::Corrupt(other.to_string()),
    };
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    reader.limits(limits());
    let mut decoder = reader.into_decoder().map_err(error)?;
    let (w, h) = decoder.dimensions();
    super::check_pixels(w as usize, h as usize)?;
    let icc = decoder.icc_profile().ok().flatten();
    let img = DynamicImage::from_decoder(decoder).map_err(error)?;
    let original_size = [img.width() as usize, img.height() as usize];
    let has_alpha = img.color().has_alpha();
    let color = img.color();
    let high_depth = color.bits_per_pixel() / u16::from(color.channel_count()) > 8;
    Ok(DecodedImage {
        image: to_color_image(img, icc.as_deref()),
        original_size,
        orientation: Orientation::Normal,
        format: format_name(format),
        has_alpha,
        file_size: 0,
        decode_ms: 0.0,
        animation_source: None,
        refinable: false,
        high_depth,
    })
}

/// One deliberate allocation cap for every format: `MAX_PIXELS` at 16-bit RGBA (8 bytes a
/// pixel). Without it the crate falls back to its 512 MB default, which rejects legitimate
/// 16-bit TIFFs of 90 MP, and some formats have no cap at all.
fn limits() -> image::Limits {
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(super::MAX_PIXELS as u64 * 8);
    limits
}

/// `icc`: embedded color profile; the pixels are converted from it to sRGB.
pub(super) fn to_color_image(img: DynamicImage, icc: Option<&[u8]>) -> ColorImage {
    let size = [img.width() as usize, img.height() as usize];
    if matches!(
        img,
        DynamicImage::ImageRgb32F(_) | DynamicImage::ImageRgba32F(_)
    ) {
        return float_to_color_image(img);
    }
    if img.color().has_alpha() {
        let mut rgba = img.into_rgba8();
        if let Some(icc) = icc {
            color::to_srgb(icc, &mut rgba, Layout::Rgba8);
        }
        ColorImage::from_rgba_unmultiplied(size, rgba.as_raw())
    } else {
        let mut rgb = img.into_rgb8();
        if let Some(icc) = icc {
            color::to_srgb(icc, &mut rgb, Layout::Rgb8);
        }
        let pixels = rgb
            .as_raw()
            .as_chunks::<3>()
            .0
            .iter()
            .map(|&[r, g, b]| Color32::from_rgb(r, g, b))
            .collect();
        ColorImage::new(size, pixels)
    }
}

/// HDR and EXR store linear light as floats: clip to 0..1 and encode to sRGB.
fn float_to_color_image(img: DynamicImage) -> ColorImage {
    let size = [img.width() as usize, img.height() as usize];
    let has_alpha = img.color().has_alpha();
    let rgba = img.into_rgba32f();
    let pixels = rgba
        .as_raw()
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&[r, g, b, a]| {
            let [r, g, b] = [r, g, b].map(linear_to_srgb);
            if has_alpha {
                Color32::from_rgba_unmultiplied(r, g, b, (a.clamp(0.0, 1.0) * 255.0).round() as u8)
            } else {
                Color32::from_rgb(r, g, b)
            }
        })
        .collect();
    ColorImage::new(size, pixels)
}

fn linear_to_srgb(x: f32) -> u8 {
    let x = if x.is_nan() { 0.0 } else { x.clamp(0.0, 1.0) };
    let s = if x <= 0.003_130_8 {
        12.92 * x
    } else {
        1.055 * x.powf(1.0 / 2.4) - 0.055
    };
    (s * 255.0).round() as u8
}

fn format_name(format: ImageFormat) -> &'static str {
    match format {
        ImageFormat::Png => "PNG",
        ImageFormat::Gif => "GIF",
        ImageFormat::Bmp => "BMP",
        ImageFormat::WebP => "WebP",
        ImageFormat::Tiff => "TIFF",
        ImageFormat::Ico => "ICO",
        ImageFormat::Tga => "TGA",
        ImageFormat::Pnm => "PNM",
        ImageFormat::Qoi => "QOI",
        ImageFormat::Hdr => "HDR",
        ImageFormat::OpenExr => "EXR",
        ImageFormat::Dds => "DDS",
        _ => "?",
    }
}
