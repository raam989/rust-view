//! HEIC/HEIF and AVIF through macOS ImageIO, the system decoder (what Photos and Preview use).

use std::ffi::c_void;

use eframe::egui::ColorImage;
use objc2_core_foundation::{
    CFBoolean, CFData, CFDictionary, CFNumber, CFRetained, CFString, CFType,
};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGColorSpace, CGContext, CGImage, CGImageAlphaInfo,
    CGImageByteOrderInfo, kCGColorSpaceSRGB,
};
use objc2_image_io::{
    CGImageSource, kCGImagePropertyOrientation, kCGImagePropertyPixelHeight,
    kCGImagePropertyPixelWidth, kCGImageSourceCreateThumbnailFromImageAlways,
    kCGImageSourceCreateThumbnailWithTransform, kCGImageSourceShouldCacheImmediately,
    kCGImageSourceThumbnailMaxPixelSize,
};

use crate::decode::{DecodeError, DecodedImage, Orientation};

/// Decodes `bytes`, reduced so it still covers `target` when fitted (`None`: full size).
/// The result is upright (orientation applied) and in sRGB.
pub fn decode(
    bytes: &[u8],
    target: Option<[usize; 2]>,
    format: &'static str,
) -> Result<DecodedImage, DecodeError> {
    let data = CFData::from_bytes(bytes);
    let source =
        unsafe { CGImageSource::with_data(&data, None) }.ok_or(DecodeError::Unsupported)?;
    if unsafe { source.count() } == 0 {
        return Err(DecodeError::Corrupt("no image in file".into()));
    }

    let props = unsafe { source.properties_at_index(0, None) }
        .ok_or_else(|| DecodeError::Corrupt("no image properties".into()))?;
    let props: CFRetained<CFDictionary<CFString, CFType>> =
        unsafe { CFRetained::cast_unchecked(props) };
    let number = |key: &CFString| {
        props
            .get(key)
            .and_then(|v| v.downcast::<CFNumber>().ok())
            .and_then(|n| n.as_i64())
    };
    let width = number(unsafe { kCGImagePropertyPixelWidth }).unwrap_or(0) as usize;
    let height = number(unsafe { kCGImagePropertyPixelHeight }).unwrap_or(0) as usize;
    if width == 0 || height == 0 {
        return Err(DecodeError::Corrupt("no image size".into()));
    }
    if width.saturating_mul(height) > crate::decode::MAX_PIXELS {
        return Err(DecodeError::TooLarge);
    }
    let orientation = number(unsafe { kCGImagePropertyOrientation }).unwrap_or(1);
    // Orientations 5-8 turn the image by 90 degrees: the upright size is swapped.
    let upright = if (5..=8).contains(&orientation) {
        [height, width]
    } else {
        [width, height]
    };

    let longest = upright[0].max(upright[1]);
    let max_side = match target {
        Some([tw, th]) => {
            let scale = (tw as f64 / upright[0] as f64)
                .min(th as f64 / upright[1] as f64)
                .min(1.0);
            ((longest as f64 * scale).ceil() as usize).max(1)
        }
        None => longest,
    };

    let yes = CFBoolean::new(true);
    let size = CFNumber::new_i64(max_side as i64);
    let keys: [&CFString; 4] = unsafe {
        [
            kCGImageSourceCreateThumbnailFromImageAlways,
            kCGImageSourceCreateThumbnailWithTransform,
            kCGImageSourceShouldCacheImmediately,
            kCGImageSourceThumbnailMaxPixelSize,
        ]
    };
    let values: [&CFType; 4] = [yes.as_ref(), yes.as_ref(), yes.as_ref(), size.as_ref()];
    let options = CFDictionary::from_slices(&keys, &values);
    let image = unsafe { source.thumbnail_at_index(0, Some(options.as_opaque())) }
        .ok_or_else(|| DecodeError::Corrupt("ImageIO could not decode".into()))?;

    let has_alpha = !matches!(
        CGImage::alpha_info(Some(&image)),
        CGImageAlphaInfo::None | CGImageAlphaInfo::NoneSkipLast | CGImageAlphaInfo::NoneSkipFirst
    );
    let high_depth = CGImage::bits_per_component(Some(&image)) > 8;
    let pixels = draw_srgb(&image)?;
    Ok(DecodedImage {
        image: pixels,
        original_size: upright,
        orientation: Orientation::Normal,
        format,
        has_alpha,
        file_size: 0,
        decode_ms: 0.0,
        animation_source: None,
        refinable: max_side < longest,
        high_depth,
    })
}

/// Draws `image` into premultiplied 8-bit RGBA in sRGB (converting e.g. Display P3).
fn draw_srgb(image: &CGImage) -> Result<ColorImage, DecodeError> {
    let w = CGImage::width(Some(image));
    let h = CGImage::height(Some(image));
    let mut buffer = vec![0u8; w * h * 4];
    let space = CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB }))
        .ok_or_else(|| DecodeError::Io("no sRGB color space".into()))?;
    let info = CGImageAlphaInfo::PremultipliedLast.0 | CGImageByteOrderInfo::Order32Big.0;
    // SAFETY: `buffer` is w * h * 4 bytes and outlives the context (dropped at the end).
    let context: CFRetained<CGContext> = unsafe {
        CGBitmapContextCreate(
            buffer.as_mut_ptr().cast::<c_void>(),
            w,
            h,
            8,
            w * 4,
            Some(&space),
            info,
        )
    }
    .ok_or(DecodeError::TooLarge)?;
    let rect = CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(w as f64, h as f64));
    CGContext::draw_image(Some(&context), rect, Some(image));
    drop(context);
    Ok(ColorImage::from_rgba_premultiplied([w, h], &buffer))
}
