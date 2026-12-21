//! Color management: pixels described by an embedded ICC profile (Adobe RGB, Display P3, ...)
//! are converted to sRGB, the color space the window is drawn in.

use qcms::{DataType, Intent, Profile, Transform};

/// Pixel layout of a buffer to convert.
#[derive(Clone, Copy)]
pub enum Layout {
    Rgb8,
    /// Not premultiplied; alpha is left as it is.
    Rgba8,
}

/// Converts `pixels` from the color space of `icc` to sRGB, in place.
/// Does nothing for sRGB, non-RGB (gray, CMYK) or unreadable profiles.
pub fn to_srgb(icc: &[u8], pixels: &mut [u8], layout: Layout) {
    if !needs_conversion(icc) {
        return;
    }
    let ty = match layout {
        Layout::Rgb8 => DataType::RGB8,
        Layout::Rgba8 => DataType::RGBA8,
    };
    let Some(input) = Profile::new_from_slice(icc, false) else {
        log::warn!(
            "unreadable ICC profile ({} bytes), shown without conversion",
            icc.len()
        );
        return;
    };
    let mut output = Profile::new_sRGB();
    output.precache_output_transform();
    match Transform::new(&input, &output, ty, Intent::Perceptual) {
        Some(transform) => apply_parallel(&transform, pixels, ty.bytes_per_pixel()),
        None => log::warn!("ICC transform not possible, shown without conversion"),
    }
}

/// Applies `transform` on several threads for large images.
fn apply_parallel(transform: &Transform, pixels: &mut [u8], bytes_per_pixel: usize) {
    const MIN_SLICE_PIXELS: usize = 512 * 1024;
    let count = pixels.len() / bytes_per_pixel;
    let threads = std::thread::available_parallelism()
        .map_or(1, |n| n.get())
        .min(count / MIN_SLICE_PIXELS)
        .max(1);
    if threads == 1 {
        transform.apply(pixels);
        return;
    }
    let slice = count.div_ceil(threads) * bytes_per_pixel;
    std::thread::scope(|s| {
        for part in pixels.chunks_mut(slice) {
            s.spawn(|| transform.apply(part));
        }
    });
}

/// True for an RGB profile that is not sRGB itself.
fn needs_conversion(icc: &[u8]) -> bool {
    if icc.len() < 132 || &icc[16..20] != b"RGB " {
        return false;
    }
    !is_srgb_profile(icc)
}

/// Embedded sRGB profiles (most camera JPEGs) need no work: skip them by their description.
fn is_srgb_profile(icc: &[u8]) -> bool {
    let Some(desc) = tag(icc, b"desc") else {
        return false;
    };
    let ascii = desc.windows(4).any(|w| w == b"sRGB");
    let utf16 = desc.windows(8).any(|w| w == b"\0s\0R\0G\0B");
    ascii || utf16
}

/// The data of the tag `sig` of an ICC profile.
fn tag<'a>(icc: &'a [u8], sig: &[u8; 4]) -> Option<&'a [u8]> {
    let be = |at: usize| -> Option<usize> {
        Some(u32::from_be_bytes(icc.get(at..at + 4)?.try_into().ok()?) as usize)
    };
    let count = be(128)?.min(1000);
    (0..count).find_map(|i| {
        let entry = 132 + i * 12;
        if icc.get(entry..entry + 4)? != sig {
            return None;
        }
        let (start, len) = (be(entry + 4)?, be(entry + 8)?);
        icc.get(start..start.checked_add(len)?)
    })
}

/// The ICC profile stored in a JPEG's APP2 segments (it may be split into several), if any.
pub fn jpeg_icc(bytes: &[u8]) -> Option<Vec<u8>> {
    const TAG: &[u8] = b"ICC_PROFILE\0";
    let mut chunks: Vec<(u8, &[u8])> = Vec::new();
    let mut pos = 2; // after SOI
    while pos + 4 <= bytes.len() && bytes[pos] == 0xFF {
        let marker = bytes[pos + 1];
        if marker == 0xDA || marker == 0xD9 {
            break;
        }
        if marker == 0xFF {
            pos += 1; // fill byte
            continue;
        }
        let len = u16::from_be_bytes([bytes[pos + 2], bytes[pos + 3]]) as usize;
        let end = (pos + 2 + len).min(bytes.len());
        let segment = &bytes[(pos + 4).min(end)..end];
        if marker == 0xE2 && segment.len() > TAG.len() + 2 && segment.starts_with(TAG) {
            let seq = segment[TAG.len()];
            chunks.push((seq, &segment[TAG.len() + 2..]));
        }
        pos = end;
    }
    if chunks.is_empty() {
        return None;
    }
    chunks.sort_by_key(|(seq, _)| *seq);
    Some(
        chunks
            .into_iter()
            .flat_map(|(_, data)| data.iter().copied())
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn segment(marker: u8, payload: &[u8]) -> Vec<u8> {
        let mut v = vec![0xFF, marker];
        v.extend_from_slice(&((payload.len() + 2) as u16).to_be_bytes());
        v.extend_from_slice(payload);
        v
    }

    #[test]
    fn jpeg_icc_chunks_are_joined_in_order() {
        let mut jpeg = vec![0xFF, 0xD8];
        jpeg.extend(segment(0xE0, b"JFIF\0......"));
        jpeg.extend(segment(0xE2, b"ICC_PROFILE\0\x02\x02world"));
        jpeg.extend(segment(0xE2, b"ICC_PROFILE\0\x01\x02hello "));
        jpeg.extend(segment(0xDA, b"\0\0"));
        jpeg.extend(segment(0xE2, b"ICC_PROFILE\0\x03\x03after scan"));
        assert_eq!(jpeg_icc(&jpeg).as_deref(), Some(&b"hello world"[..]));
    }

    #[test]
    fn jpeg_without_icc() {
        let mut jpeg = vec![0xFF, 0xD8];
        jpeg.extend(segment(0xE1, b"Exif\0\0...."));
        jpeg.extend(segment(0xDA, b"\0\0"));
        assert_eq!(jpeg_icc(&jpeg), None);
        assert_eq!(jpeg_icc(&[0xFF, 0xD8]), None);
    }

    #[test]
    fn only_non_srgb_rgb_profiles_are_converted() {
        // Header, a tag table with one 'desc' tag at 200..220.
        let mut icc = vec![0u8; 220];
        icc[16..20].copy_from_slice(b"RGB ");
        icc[128..132].copy_from_slice(&1u32.to_be_bytes());
        icc[132..136].copy_from_slice(b"desc");
        icc[136..140].copy_from_slice(&200u32.to_be_bytes());
        icc[140..144].copy_from_slice(&20u32.to_be_bytes());
        icc[200..215].copy_from_slice(b"descAdobe RGB  ");
        assert!(needs_conversion(&icc));
        // "sRGB" outside the description does not count.
        icc[150..154].copy_from_slice(b"sRGB");
        assert!(needs_conversion(&icc));
        icc[208..212].copy_from_slice(b"sRGB");
        assert!(!needs_conversion(&icc));
        icc[16..20].copy_from_slice(b"GRAY");
        icc[208..212].copy_from_slice(b"xxxx");
        assert!(!needs_conversion(&icc));
        assert!(!needs_conversion(b"short"));
    }
}
