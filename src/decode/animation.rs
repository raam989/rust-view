//! Animated GIF, WebP and APNG: every frame, fully composited, with its delay.

use std::io::Cursor;
use std::sync::Arc;

use eframe::egui::ColorImage;
use image::codecs::gif::GifDecoder;
use image::codecs::png::PngDecoder;
use image::codecs::webp::WebPDecoder;
use image::{AnimationDecoder, ImageDecoder, ImageFormat};

use super::DecodeError;

/// Delays at or below this are treated as `DEFAULT_DELAY_MS`, like the web browsers do.
const MIN_DELAY_MS: u32 = 10;
const DEFAULT_DELAY_MS: u32 = 100;

/// One frame of an animation.
pub struct Frame {
    /// Premultiplied RGBA, the full canvas (not just the changed part).
    pub image: Arc<ColorImage>,
    pub delay_ms: u32,
}

/// The decoded frames of an animation.
pub struct Animation {
    pub frames: Vec<Frame>,
    /// The memory limit was reached: the file has more frames than these (possibly not even
    /// two fit).
    pub cut: bool,
}

/// Cheap check: can this file have more than one frame? (No frame is decoded.)
pub fn may_be_animated(bytes: &[u8]) -> bool {
    match image::guess_format(bytes) {
        Ok(ImageFormat::Gif) => true,
        Ok(ImageFormat::Png) => PngDecoder::new(Cursor::new(bytes))
            .and_then(|d| d.is_apng())
            .unwrap_or(false),
        Ok(ImageFormat::WebP) => WebPDecoder::new(Cursor::new(bytes))
            .map(|d| d.has_animation())
            .unwrap_or(false),
        _ => false,
    }
}

/// The frame iterator of an animated GIF / APNG / WebP.
fn frame_iter(bytes: &[u8]) -> Result<image::Frames<'_>, DecodeError> {
    let corrupt = |e: image::ImageError| DecodeError::Corrupt(e.to_string());
    let checked = |d: &dyn ImageDecoder| {
        let (w, h) = d.dimensions();
        super::check_pixels(w as usize, h as usize)
    };
    Ok(match image::guess_format(bytes) {
        Ok(ImageFormat::Gif) => {
            let d = GifDecoder::new(Cursor::new(bytes)).map_err(corrupt)?;
            checked(&d)?;
            d.into_frames()
        }
        Ok(ImageFormat::Png) => {
            let d = PngDecoder::new(Cursor::new(bytes)).map_err(corrupt)?;
            checked(&d)?;
            d.apng().map_err(corrupt)?.into_frames()
        }
        Ok(ImageFormat::WebP) => {
            let d = WebPDecoder::new(Cursor::new(bytes)).map_err(corrupt)?;
            checked(&d)?;
            d.into_frames()
        }
        _ => return Err(DecodeError::Unsupported),
    })
}

/// True if the file really has two or more frames. Only the first two are decoded, not the
/// whole animation.
pub fn has_several_frames(bytes: &[u8]) -> bool {
    frame_iter(bytes).is_ok_and(|frames| frames.take(2).filter(Result::is_ok).count() > 1)
}

/// Decodes every frame (up to `max_bytes` of pixels; the caller ties it to the cache budget).
pub fn decode_frames(bytes: &[u8], max_bytes: usize) -> Result<Animation, DecodeError> {
    let corrupt = |e: image::ImageError| DecodeError::Corrupt(e.to_string());
    let mut frames = frame_iter(bytes)?;

    let mut out = Vec::new();
    let mut used = 0;
    let mut cut = false;
    while let Some(frame) = frames.next() {
        let frame = match frame {
            Ok(f) => f,
            Err(e) if !out.is_empty() => {
                log::warn!("animation: frame {} failed: {e}", out.len());
                break;
            }
            Err(e) => return Err(corrupt(e)),
        };
        let (numer, denom) = frame.delay().numer_denom_ms();
        let delay = numer / denom.max(1);
        let buffer = frame.into_buffer();
        let size = [buffer.width() as usize, buffer.height() as usize];
        used += size[0] * size[1] * 4;
        if used > max_bytes {
            log::warn!("animation: memory limit reached after {} frames", out.len());
            cut = !out.is_empty() || frames.next().is_some_and(|f| f.is_ok());
            break;
        }
        out.push(Frame {
            image: Arc::new(ColorImage::from_rgba_unmultiplied(size, buffer.as_raw())),
            delay_ms: if delay <= MIN_DELAY_MS {
                DEFAULT_DELAY_MS
            } else {
                delay
            },
        });
    }
    Ok(Animation { frames: out, cut })
}

/// True if the decoded file has more than one frame (animation) or page (TIFF): a decode
/// shows only the first, so writing the pixels back would lose the rest.
pub fn is_multi_frame(decoded: &super::DecodedImage, path: &std::path::Path) -> bool {
    decoded
        .animation_source
        .as_deref()
        .is_some_and(has_several_frames)
        || (decoded.format == "TIFF" && tiff_file_pages(path).is_some_and(|n| n > 1))
}

/// How many pages a TIFF file has, reading only the headers (no whole-file read).
pub fn tiff_file_pages(path: &std::path::Path) -> Option<usize> {
    let file = std::fs::File::open(path).ok()?;
    tiff_page_count_from(&mut std::io::BufReader::new(file))
}

/// `tiff_page_count_from` for bytes in memory.
pub fn tiff_page_count(bytes: &[u8]) -> Option<usize> {
    tiff_page_count_from(&mut Cursor::new(bytes))
}

/// How many pages (IFDs) a TIFF has: follows the next-IFD offsets, reading each IFD header
/// on demand. A loop (an offset seen twice), a read past the end or a broken chain ends the
/// walk. Classic TIFF and BigTIFF. None if the data is not a TIFF.
pub fn tiff_page_count_from<R: std::io::Read + std::io::Seek>(r: &mut R) -> Option<usize> {
    use std::io::SeekFrom;
    /// More pages than any real file; also bounds the work on a hostile file.
    const MAX_PAGES: usize = 100_000;
    let mut head = [0u8; 16];
    let got = {
        let mut n = 0;
        while n < head.len() {
            match r.read(&mut head[n..]) {
                Ok(0) | Err(_) => break,
                Ok(k) => n += k,
            }
        }
        n
    };
    let little = match head.get(..2).filter(|_| got >= 8)? {
        b"II" => true,
        b"MM" => false,
        _ => return None,
    };
    let num = |b: &[u8]| -> u64 {
        b.iter().enumerate().fold(0u64, |acc, (i, &v)| {
            let shift = if little { i } else { b.len() - 1 - i } * 8;
            acc | u64::from(v) << shift
        })
    };
    // (offset of the first IFD, bytes of the entry count, bytes per entry, bytes of an offset)
    let (mut ifd, count_size, entry_size, offset_size) = match num(&head[2..4]) {
        42 => (num(&head[4..8]), 2u64, 12u64, 4u64),
        43 if got >= 16 => (num(&head[8..16]), 8, 20, 8),
        _ => return None,
    };
    let mut read_at = |at: u64, size: u64| -> Option<u64> {
        let mut buf = [0u8; 8];
        let buf = &mut buf[..size as usize];
        r.seek(SeekFrom::Start(at)).ok()?;
        r.read_exact(buf).ok()?;
        Some(num(buf))
    };
    let mut seen = std::collections::HashSet::new();
    let mut pages = 0;
    while ifd != 0 && pages < MAX_PAGES && seen.insert(ifd) {
        let Some(entries) = read_at(ifd, count_size) else {
            break;
        };
        let Some(next_at) = entries
            .checked_mul(entry_size)
            .and_then(|n| n.checked_add(ifd.checked_add(count_size)?))
        else {
            break;
        };
        pages += 1;
        match read_at(next_at, offset_size) {
            Some(n) => ifd = n,
            None => break,
        }
    }
    Some(pages.max(1))
}

#[cfg(test)]
mod tiff_tests {
    use super::*;

    /// A classic TIFF with `pages` empty IFDs (no entries), little or big endian.
    fn tiff(pages: u32, little: bool) -> Vec<u8> {
        let w32 = |v: u32| {
            if little {
                v.to_le_bytes()
            } else {
                v.to_be_bytes()
            }
        };
        let mut b = Vec::new();
        b.extend(if little { b"II" } else { b"MM" });
        b.extend(if little {
            42u16.to_le_bytes()
        } else {
            42u16.to_be_bytes()
        });
        b.extend(w32(8));
        for i in 0..pages {
            b.extend([0u8, 0]); // no entries
            let next = if i + 1 < pages { 8 + 6 * (i + 1) } else { 0 };
            b.extend(w32(next));
        }
        b
    }

    #[test]
    fn counts_pages_in_both_byte_orders() {
        assert_eq!(tiff_page_count(&tiff(1, true)), Some(1));
        assert_eq!(tiff_page_count(&tiff(3, true)), Some(3));
        assert_eq!(tiff_page_count(&tiff(2, false)), Some(2));
        assert_eq!(tiff_page_count(b"not a tiff"), None);
    }

    #[test]
    fn broken_chains_stop_safely() {
        // A loop: the only IFD points back to itself.
        let mut looped = tiff(1, true);
        looped[10..14].copy_from_slice(&8u32.to_le_bytes());
        assert_eq!(tiff_page_count(&looped), Some(1));
        // The next offset points past the end.
        let mut cut = tiff(2, true);
        cut[10..14].copy_from_slice(&9999u32.to_le_bytes());
        assert_eq!(tiff_page_count(&cut), Some(1));
        // Truncated in the middle of the header.
        assert_eq!(tiff_page_count(&tiff(2, true)[..6]), None);
        // Huge entry count does not overflow.
        let mut huge = tiff(1, true);
        huge[8..10].copy_from_slice(&u16::MAX.to_le_bytes());
        assert_eq!(tiff_page_count(&huge), Some(1));
    }

    fn gif(frames: usize) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut enc = image::codecs::gif::GifEncoder::new(&mut out);
            for i in 0..frames {
                let img =
                    image::RgbaImage::from_pixel(4, 4, image::Rgba([i as u8 * 60, 0, 0, 255]));
                enc.encode_frame(image::Frame::new(img)).unwrap();
            }
        }
        out
    }

    #[test]
    fn the_memory_limit_is_reported() {
        // 4x4 frames: 64 bytes each.
        let decode = |frames: usize, max: usize| {
            let a = decode_frames(&gif(frames), max).unwrap();
            (a.frames.len(), a.cut)
        };
        assert_eq!(decode(3, 1000), (3, false));
        assert_eq!(decode(3, 3 * 64), (3, false));
        assert_eq!(decode(3, 2 * 64), (2, true));
        assert_eq!(decode(3, 64), (1, true));
        assert_eq!(decode(3, 10), (0, true));
        // One frame is no animation, however small the limit.
        assert_eq!(decode(1, 10), (0, false));
        assert_eq!(decode(1, 1000), (1, false));
    }

    #[test]
    fn counts_two_frames_without_decoding_everything() {
        assert!(has_several_frames(&gif(3)));
        assert!(!has_several_frames(&gif(1)));
        assert!(!has_several_frames(b"not an image"));
    }
}
