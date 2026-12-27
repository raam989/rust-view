//! Image decoding. Runs on background threads only, never on the UI thread.
//!
//! Errors are returned as codes (`DecodeError::code`), the UI translates them.

pub mod animation;
mod color;
pub mod exe_icons;
mod generic;
mod heif;
mod jpeg;
pub mod orientation;
mod svg;

use std::path::Path;
use std::time::Instant;

use eframe::egui::ColorImage;

pub use orientation::Orientation;

/// File extensions the viewer pages through (lower case). Detection itself uses the file
/// content, so a wrong extension still opens.
pub const IMAGE_EXTENSIONS: &[&str] = &[
    "jpg", "jpeg", "jpe", "jfif", "png", "gif", "bmp", "webp", "tif", "tiff", "ico", "apng", "svg",
    "svgz", "tga", "pbm", "pgm", "ppm", "pnm", "pam", "qoi", "hdr", "exr", "dds", "heic", "heif",
    "hif", "avif",
];

/// The largest image (in pixels) we open or create: 250 MP is 1 GB as RGBA.
pub const MAX_PIXELS: usize = 250_000_000;

/// Rejects a declared size over `MAX_PIXELS`. Call it with the size from the file header,
/// before allocating anything for the pixels.
pub(crate) fn check_pixels(width: usize, height: usize) -> Result<(), DecodeError> {
    if width.saturating_mul(height) > MAX_PIXELS {
        return Err(DecodeError::TooLarge);
    }
    Ok(())
}

/// A decoded image, ready for texture upload.
pub struct DecodedImage {
    /// Premultiplied RGBA pixels, possibly reduced in size (see `scale`).
    pub image: ColorImage,
    /// Pixel size of the original file, before reduced decoding and before orientation.
    pub original_size: [usize; 2],
    /// EXIF orientation, applied when drawing (the pixels are stored as in the file).
    pub orientation: Orientation,
    /// Short format name, e.g. "JPEG".
    pub format: &'static str,
    /// True if some pixels may be transparent (a checkerboard is drawn behind).
    pub has_alpha: bool,
    pub file_size: u64,
    /// Time spent reading + decoding, in milliseconds.
    pub decode_ms: f64,
    /// The file bytes, kept when the file may be animated: the frames are decoded next
    /// (`animation::decode_frames`), after the first frame is already on screen.
    pub animation_source: Option<Vec<u8>>,
    /// A sharper version can be decoded for zooming in (reduced JPEG, screen-sized SVG).
    pub refinable: bool,
    /// The file has more than 8 bits per channel (16-bit PNG / TIFF, HDR, EXR): shown
    /// and edited at 8 bits.
    pub high_depth: bool,
}

/// Why an image could not be shown. `code()` gives a stable key for the UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecodeError {
    NotFound,
    Io(String),
    Unsupported,
    Corrupt(String),
    TooLarge,
}

impl DecodeError {
    pub fn code(&self) -> &'static str {
        match self {
            DecodeError::NotFound => "ERR_FILE_NOT_FOUND",
            DecodeError::Io(_) => "ERR_READ_FAILED",
            DecodeError::Unsupported => "ERR_UNSUPPORTED_FORMAT",
            DecodeError::Corrupt(_) => "ERR_CORRUPT_IMAGE",
            DecodeError::TooLarge => "ERR_IMAGE_TOO_LARGE",
        }
    }
}

/// Decodes `path`. `target` is the largest size the image needs on screen (physical pixels):
/// JPEGs are then decoded at a reduced size that still covers it.
pub fn decode(path: &Path, target: Option<[usize; 2]>) -> Result<DecodedImage, DecodeError> {
    decode_within(path, target, None).map(|(image, _)| image)
}

/// Like `decode`, but the result has at most `max_pixels` pixels: a JPEG is decoded at a
/// smaller scale, anything else is decoded and then shrunk. The flag says that the limit
/// made it smaller. Animations are left whole (their frames must fit the first one).
pub fn decode_within(
    path: &Path,
    target: Option<[usize; 2]>,
    max_pixels: Option<usize>,
) -> Result<(DecodedImage, bool), DecodeError> {
    let start = Instant::now();
    if exe_icons::is_exe_path(path) {
        return exe_icons::decode_file(path).map(|image| (image, false));
    }
    let bytes = std::fs::read(path).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => DecodeError::NotFound,
        _ => DecodeError::Io(e.to_string()),
    })?;
    let mut decoded = decode_content(bytes, path, target, max_pixels, start)?;
    let Some(max) = max_pixels else {
        return Ok((decoded, false));
    };
    // A JPEG may have been held back by the decoder already.
    let mut held = decoded.format == "JPEG" && {
        let [w, h] = decoded.original_size;
        let factor = jpeg::choose_scale(w, h, target);
        factor.scale(w).saturating_mul(factor.scale(h)) > max
    };
    let [w, h] = decoded.image.resolution();
    if w * h > max && decoded.animation_source.is_none() {
        decoded.image = shrink(std::mem::take(&mut decoded.image), max);
        decoded.decode_ms = start.elapsed().as_secs_f64() * 1000.0;
        held = true;
    }
    Ok((decoded, held))
}

/// `image` scaled down (keeping its shape) to at most `max_pixels`; the large one is freed.
fn shrink(image: ColorImage, max_pixels: usize) -> ColorImage {
    let [w, h] = image.resolution();
    let scale = (max_pixels as f64 / (w * h) as f64).sqrt();
    let side = |s: usize| ((s as f64 * scale) as u32).max(1);
    let bytes: &[u8] = image.as_raw();
    let view = image::ImageBuffer::<image::Rgba<u8>, &[u8]>::from_raw(w as u32, h as u32, bytes)
        .expect("four bytes per pixel");
    let small = image::imageops::thumbnail(&view, side(w), side(h));
    ColorImage::from_rgba_premultiplied(
        [small.width() as usize, small.height() as usize],
        small.as_raw(),
    )
}

/// How many pixels a full resolution decode of an image of `format` and `original` size can
/// have at most under `max_pixels`.
pub fn largest_within(format: &str, original: [usize; 2], max_pixels: usize) -> usize {
    let [w, h] = original;
    match format {
        "JPEG" => {
            let factor = jpeg::factor_within(w, h, turbojpeg::ScalingFactor::ONE, max_pixels);
            factor.scale(w) * factor.scale(h)
        }
        // A drawing has no pixels of its own: it can be drawn larger than its stated size.
        "SVG" => max_pixels,
        _ => max_pixels.min(w.saturating_mul(h)),
    }
}

/// Decodes an image that is only in memory (the clipboard): like `decode` for a file with
/// this content. Without a file name a format with no signature (TGA) is not recognised.
pub fn decode_bytes(
    bytes: Vec<u8>,
    target: Option<[usize; 2]>,
) -> Result<DecodedImage, DecodeError> {
    decode_content(bytes, Path::new(""), target, None, Instant::now())
}

/// The part of `decode` after reading. `path` only helps where the content does not tell
/// the format; `start` is when the work began (for `decode_ms`).
fn decode_content(
    bytes: Vec<u8>,
    path: &Path,
    target: Option<[usize; 2]>,
    max_pixels: Option<usize>,
    start: Instant,
) -> Result<DecodedImage, DecodeError> {
    if bytes.is_empty() {
        return Err(DecodeError::Corrupt("empty file".into()));
    }

    if let Some(format) = heif::format(&bytes) {
        let mut decoded = crate::platform::decode_with_system(&bytes, target, format)?;
        decoded.file_size = bytes.len() as u64;
        decoded.decode_ms = start.elapsed().as_secs_f64() * 1000.0;
        return Ok(decoded);
    }
    let mut decoded = if jpeg::is_jpeg(&bytes) {
        let mut d = jpeg::decode(&bytes, target, max_pixels)?;
        d.refinable = d.image.width() < d.original_size[0];
        d
    } else if svg::is_svg_file(&bytes, path) {
        svg::decode(&bytes, target)?
    } else {
        generic::decode(&bytes, path)?
    };
    decoded.orientation = orientation::read(&bytes);
    decoded.file_size = bytes.len() as u64;
    decoded.decode_ms = start.elapsed().as_secs_f64() * 1000.0;
    if animation::may_be_animated(&bytes) {
        decoded.animation_source = Some(bytes);
    }
    Ok(decoded)
}

#[cfg(test)]
mod tests;
