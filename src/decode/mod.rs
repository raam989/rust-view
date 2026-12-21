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
    let start = Instant::now();
    if exe_icons::is_exe_path(path) {
        return exe_icons::decode_file(path);
    }
    let bytes = std::fs::read(path).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => DecodeError::NotFound,
        _ => DecodeError::Io(e.to_string()),
    })?;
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
        let mut d = jpeg::decode(&bytes, target)?;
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
