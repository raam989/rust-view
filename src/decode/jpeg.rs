//! JPEG via libjpeg-turbo, with reduced-size decoding (DCT scaling).

use eframe::egui::{Color32, ColorImage};
use turbojpeg::{Colorspace, Decompressor, Image, PixelFormat, ScalingFactor};

use super::{DecodeError, DecodedImage, Orientation};

pub fn is_jpeg(bytes: &[u8]) -> bool {
    bytes.starts_with(&[0xFF, 0xD8, 0xFF])
}

/// Picks the strongest reduction (1/8, 1/4, 1/2) whose result is still at least as large
/// as the image appears on a `target`-sized screen when fitted. `None` = full size.
pub fn choose_scale(width: usize, height: usize, target: Option<[usize; 2]>) -> ScalingFactor {
    let Some([tw, th]) = target else {
        return ScalingFactor::ONE;
    };
    let (w, h, tw, th) = (width as f32, height as f32, tw as f32, th as f32);
    let fit = (tw / w).min(th / h);
    let fit_rotated = (th / w).min(tw / h);
    let needed = fit.max(fit_rotated);
    [
        ScalingFactor::ONE_EIGHTH,
        ScalingFactor::ONE_QUARTER,
        ScalingFactor::ONE_HALF,
    ]
    .into_iter()
    .find(|f| f.num() as f32 / f.denom() as f32 >= needed)
    .unwrap_or(ScalingFactor::ONE)
}

/// `base`, or if its result has more than `max_pixels` pixels, the largest multiple of 1/8
/// below it that fits (1/8 if none does).
pub fn factor_within(
    width: usize,
    height: usize,
    base: ScalingFactor,
    max_pixels: usize,
) -> ScalingFactor {
    let pixels = |f: ScalingFactor| f.scale(width).saturating_mul(f.scale(height));
    if pixels(base) <= max_pixels {
        return base;
    }
    (1..8)
        .rev()
        .map(|n| ScalingFactor::new(n, 8))
        .find(|&f| pixels(f) <= max_pixels)
        .unwrap_or(ScalingFactor::ONE_EIGHTH)
}

/// `max_pixels`: a limit on the decoded size, see `factor_within`.
pub fn decode(
    bytes: &[u8],
    target: Option<[usize; 2]>,
    max_pixels: Option<usize>,
) -> Result<DecodedImage, DecodeError> {
    let corrupt = |e: turbojpeg::Error| DecodeError::Corrupt(e.to_string());
    let mut decompressor = Decompressor::new().map_err(corrupt)?;
    let header = decompressor.read_header(bytes).map_err(corrupt)?;
    let original_size = [header.width, header.height];
    let mut factor = choose_scale(header.width, header.height, target);
    if let Some(max) = max_pixels {
        factor = factor_within(header.width, header.height, factor, max);
    }
    decompressor.set_scaling_factor(factor).map_err(corrupt)?;
    let scaled = header.scaled(factor);
    let (w, h) = (scaled.width, scaled.height);
    if w == 0 || h == 0 {
        return Err(DecodeError::Corrupt("zero size".into()));
    }
    super::check_pixels(w, h)?;

    let cmyk = matches!(header.colorspace, Colorspace::CMYK | Colorspace::YCCK);
    let format = if cmyk {
        PixelFormat::CMYK
    } else {
        PixelFormat::RGBA
    };

    let mut pixels = vec![Color32::BLACK; w * h];
    {
        let buf = color32_as_bytes_mut(&mut pixels);
        let image = Image {
            pixels: buf,
            width: w,
            pitch: w * 4,
            height: h,
            format,
        };
        decompressor.decompress(bytes, image).map_err(corrupt)?;
    }
    if cmyk {
        cmyk_to_rgb_in_place(&mut pixels);
    } else if let Some(icc) = super::color::jpeg_icc(bytes) {
        super::color::to_srgb(
            &icc,
            color32_as_bytes_mut(&mut pixels),
            super::color::Layout::Rgba8,
        );
    }

    Ok(DecodedImage {
        image: ColorImage::new([w, h], pixels),
        original_size,
        orientation: Orientation::Normal,
        format: "JPEG",
        has_alpha: false,
        file_size: 0,
        decode_ms: 0.0,
        animation_source: None,
        refinable: false,
        high_depth: false,
    })
}

/// Views the pixel buffer as raw bytes (Color32 is four `u8`s, `repr(C)`).
fn color32_as_bytes_mut(pixels: &mut [Color32]) -> &mut [u8] {
    // SAFETY: Color32 is `#[repr(C)] struct Color32([u8; 4])`: size 4, alignment 1,
    // every bit pattern is valid. The length is multiplied accordingly.
    unsafe { std::slice::from_raw_parts_mut(pixels.as_mut_ptr().cast::<u8>(), pixels.len() * 4) }
}

/// Converts Adobe-style (inverted) CMYK to opaque RGB. Approximate: no ICC profile is used.
fn cmyk_to_rgb_in_place(pixels: &mut [Color32]) {
    for p in pixels.iter_mut() {
        let [c, m, y, k] = p.to_array();
        let conv = |v: u8| ((v as u16 * k as u16) / 255) as u8;
        *p = Color32::from_rgb(conv(c), conv(m), conv(y));
    }
}
