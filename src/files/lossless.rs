//! Lossless JPEG rotation and flipping (R / L / H / V): the compressed 8x8 blocks are
//! rearranged, the image is not decoded and compressed again.

use turbojpeg::{Colorspace, Image, PixelFormat, Transform, TransformCrop, TransformOp};

use crate::decode::Orientation;
use crate::decode::orientation;
use crate::editor::pixels::PxRect;

/// What to do when the image size is not a multiple of the block size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Only a perfect lossless transform; otherwise `Error::NotPerfect`.
    Perfect,
    /// Cut the partial blocks at the edge (a few pixels), stays lossless.
    Trim,
    /// Decode, turn and compress again (slight quality loss, nothing cut).
    Reencode,
}

#[derive(Debug)]
pub enum Error {
    /// Width or height is not a multiple of 8 or 16: ask whether to trim or re-encode.
    NotPerfect,
    /// CMYK images are not re-encoded (their colours would change).
    CmykReencode,
    /// The orientation tag could not be updated: nothing was written.
    Exif,
    /// The crop does not start on the block grid (cannot be done without re-encoding).
    Unaligned,
    Jpeg(String),
}

impl From<turbojpeg::Error> for Error {
    fn from(e: turbojpeg::Error) -> Self {
        Error::Jpeg(e.to_string())
    }
}

/// Turns the JPEG `bytes` by `op` (as seen on screen) and returns the new file content.
/// The EXIF orientation is taken into account and set to "normal" afterwards, so every
/// program shows the result the same way.
pub fn transform(bytes: &[u8], op: Orientation, mode: Mode) -> Result<Vec<u8>, Error> {
    let current = orientation::read(bytes);
    let total = current.then(op);
    let mut out = if total == Orientation::Normal {
        bytes.to_vec()
    } else {
        match mode {
            Mode::Perfect => match block_transform(bytes, total, false, true) {
                Ok(out) => out,
                Err(e) => match block_transform(bytes, total, false, false) {
                    Ok(_) => return Err(Error::NotPerfect),
                    Err(_) => return Err(e),
                },
            },
            Mode::Trim => block_transform(bytes, total, true, false)?,
            Mode::Reencode => reencode(bytes, total)?,
        }
    };
    if total != Orientation::Normal {
        drop_exif_thumbnail(&mut out);
    }
    let patched = set_exif_orientation(&mut out, 1);
    if current != Orientation::Normal && !patched {
        return Err(Error::Exif);
    }
    Ok(out)
}

fn tj_op(o: Orientation) -> TransformOp {
    match o {
        Orientation::Normal => TransformOp::None,
        Orientation::FlipH => TransformOp::Hflip,
        Orientation::Rotate180 => TransformOp::Rot180,
        Orientation::FlipV => TransformOp::Vflip,
        Orientation::Transpose => TransformOp::Transpose,
        Orientation::Rotate90 => TransformOp::Rot90,
        Orientation::Transverse => TransformOp::Transverse,
        Orientation::Rotate270 => TransformOp::Rot270,
    }
}

fn block_transform(
    bytes: &[u8],
    o: Orientation,
    trim: bool,
    perfect: bool,
) -> Result<Vec<u8>, Error> {
    let header = turbojpeg::read_header(bytes)?;
    let mut transform = Transform::op(tj_op(o));
    transform.trim = trim;
    transform.perfect = perfect;
    transform.progressive = header.is_progressive;
    Ok(turbojpeg::transform(&transform, bytes)?.to_vec())
}

/// Decodes, turns the pixels and compresses again at about the original quality. The
/// metadata segments (EXIF, ICC profile...) are carried over.
fn reencode(bytes: &[u8], o: Orientation) -> Result<Vec<u8>, Error> {
    let header = turbojpeg::read_header(bytes)?;
    if matches!(header.colorspace, Colorspace::CMYK | Colorspace::YCCK) {
        return Err(Error::CmykReencode);
    }
    let image = turbojpeg::decompress(bytes, PixelFormat::RGB)?;
    let (w, h) = (image.width, image.height);
    let pixels: Vec<[u8; 3]> = (0..h)
        .flat_map(|y| {
            let row = &image.pixels[y * image.pitch..y * image.pitch + w * 3];
            row.as_chunks::<3>().0.iter().copied()
        })
        .collect();
    let (turned, [tw, th]) = o.apply(&pixels, [w, h]);
    let flat = turned.into_flattened();
    let quality = estimate_quality(bytes);
    let subsamp = match header.subsamp {
        turbojpeg::Subsamp::Unknown => turbojpeg::Subsamp::Sub2x2,
        s => s,
    };
    log::info!("re-encoding JPEG at quality {quality}");
    let new = turbojpeg::compress(
        Image {
            pixels: flat.as_slice(),
            width: tw,
            pitch: tw * 3,
            height: th,
            format: PixelFormat::RGB,
        },
        quality,
        subsamp,
    )?;
    Ok(with_metadata_of(bytes, &new))
}

/// The JPEG segments (marker, whole segment bytes) before the image data.
pub(crate) fn segments(bytes: &[u8]) -> Vec<(u8, &[u8])> {
    let mut list = Vec::new();
    let mut i = 2; // after SOI
    while i + 4 <= bytes.len() && bytes[i] == 0xFF {
        let marker = bytes[i + 1];
        if marker == 0xDA {
            break; // start of scan: image data follows
        }
        let len = u16::from_be_bytes([bytes[i + 2], bytes[i + 3]]) as usize;
        let end = (i + 2 + len).min(bytes.len());
        list.push((marker, &bytes[i..end]));
        i = end;
    }
    list
}

/// `new` (a freshly compressed JPEG) with the APPn and comment segments of `original`.
fn with_metadata_of(original: &[u8], new: &[u8]) -> Vec<u8> {
    let is_meta = |m: u8| (0xE0..=0xEF).contains(&m) || m == 0xFE;
    let mut out = Vec::with_capacity(new.len() + 64 * 1024);
    out.extend_from_slice(&[0xFF, 0xD8]);
    for (marker, seg) in segments(original) {
        if is_meta(marker) {
            out.extend_from_slice(seg);
        }
    }
    // The new file's own segments, without its metadata (the original's replaced it).
    let new_segments = segments(new);
    let data_start = new_segments.last().map_or(2, |(_, s)| {
        s.as_ptr() as usize - new.as_ptr() as usize + s.len()
    });
    for (marker, seg) in new_segments {
        if !is_meta(marker) {
            out.extend_from_slice(seg);
        }
    }
    out.extend_from_slice(&new[data_start..]);
    out
}

/// The block grid of a JPEG after turning it by `turn` (as seen on screen): a lossless crop
/// must start on it. Partial blocks that a turn moves to the left or top edge cannot stay
/// (they are trimmed): the grid then starts after them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JpegGrid {
    pub origin: [usize; 2],
    pub step: [usize; 2],
    /// Size of the turned image on screen (before trimming).
    pub size: [usize; 2],
}

impl JpegGrid {
    /// The part that survives trimming.
    pub fn kept(&self) -> PxRect {
        PxRect {
            x: self.origin[0],
            y: self.origin[1],
            w: self.size[0] - self.origin[0],
            h: self.size[1] - self.origin[1],
        }
    }

    pub fn aligned(&self, r: &PxRect) -> bool {
        r.x >= self.origin[0]
            && r.y >= self.origin[1]
            && (r.x - self.origin[0]).is_multiple_of(self.step[0])
            && (r.y - self.origin[1]).is_multiple_of(self.step[1])
    }
}

pub fn grid(bytes: &[u8], turn: Orientation) -> Option<JpegGrid> {
    let header = turbojpeg::read_header(bytes).ok()?;
    let (mw, mh) = mcu(header.subsamp)?;
    let total = orientation::read(bytes).then(turn);
    let (w, h) = (header.width, header.height);
    let mut origin = [0, 0];
    for (uv, partial) in [((1.0, 0.5), w % mw), ((0.5, 1.0), h % mh)] {
        let (u, v) = total.display_uv(uv.0, uv.1);
        if u < 0.25 {
            origin[0] = partial;
        } else if v < 0.25 {
            origin[1] = partial;
        }
    }
    let step = if total.swaps_sides() {
        [mh, mw]
    } else {
        [mw, mh]
    };
    Some(JpegGrid {
        origin,
        step,
        size: total.display_size([w, h]),
    })
}

/// MCU (block group) size of a subsampling, in stored pixels.
fn mcu(subsamp: turbojpeg::Subsamp) -> Option<(usize, usize)> {
    use turbojpeg::Subsamp::*;
    Some(match subsamp {
        None | Gray => (8, 8),
        Sub2x1 => (16, 8),
        Sub2x2 => (16, 16),
        Sub1x2 => (8, 16),
        Sub4x1 => (32, 8),
        Sub1x4 => (8, 32),
        _ => return Option::None,
    })
}

/// Turns the JPEG by `turn` and then cuts out `crop` (in the turned image), without
/// re-encoding. With `trim`, partial edge blocks that cannot be turned are dropped.
/// `Error::NotPerfect`: the turn needs trimming and the crop (or the whole image) reaches
/// into the trimmed edge; `Error::Unaligned`: the crop is not on the block grid.
pub fn turn_and_crop(
    bytes: &[u8],
    turn: Orientation,
    crop: Option<PxRect>,
    trim: bool,
) -> Result<Vec<u8>, Error> {
    let g = grid(bytes, turn).ok_or(Error::Unaligned)?;
    let needs_trim = g.origin != [0, 0];
    let crop = crop.filter(|c| {
        *c != PxRect {
            x: 0,
            y: 0,
            w: g.size[0],
            h: g.size[1],
        }
    });
    let mode = if needs_trim {
        let inside = crop.is_some_and(|c| g.kept().contains_rect(&c));
        if !inside && !trim {
            return Err(Error::NotPerfect);
        }
        Mode::Trim
    } else {
        Mode::Perfect
    };
    let turned = transform(bytes, turn, mode)?;
    let Some(c) = crop else { return Ok(turned) };
    // In the trimmed image the grid starts at 0.
    let kept = g.kept();
    let c = if needs_trim {
        let x = c.x.max(kept.x);
        let y = c.y.max(kept.y);
        PxRect {
            x: x - kept.x,
            y: y - kept.y,
            w: c.right().min(kept.right()).saturating_sub(x),
            h: c.bottom().min(kept.bottom()).saturating_sub(y),
        }
    } else {
        c
    };
    if c.w == 0 || c.h == 0 || c.x % g.step[0] != 0 || c.y % g.step[1] != 0 {
        return Err(Error::Unaligned);
    }
    let header = turbojpeg::read_header(&turned)?;
    let mut t = Transform::op(TransformOp::None);
    t.crop = Some(TransformCrop {
        x: c.x,
        y: c.y,
        width: Some(c.w.min(header.width - c.x)),
        height: Some(c.h.min(header.height - c.y)),
    });
    t.progressive = header.is_progressive;
    let mut out = turbojpeg::transform(&t, &turned)?.to_vec();
    drop_exif_thumbnail(&mut out);
    Ok(out)
}

/// `new` (a freshly compressed JPEG of edited, sRGB pixels) with the EXIF, XMP, IPTC and
/// comment segments of `original`; the orientation is set to normal.
pub fn with_exif_of(original: &[u8], new: &[u8]) -> Vec<u8> {
    let keep = |m: u8| m == 0xE1 || m == 0xED || m == 0xFE;
    let mut out = Vec::with_capacity(new.len() + 64 * 1024);
    let new_segments = segments(new);
    let data_start = new_segments.last().map_or(2, |(_, s)| {
        s.as_ptr() as usize - new.as_ptr() as usize + s.len()
    });
    out.extend_from_slice(&[0xFF, 0xD8]);
    // JFIF (APP0) of the new file first, as the standard wants.
    for (marker, seg) in &new_segments {
        if *marker == 0xE0 {
            out.extend_from_slice(seg);
        }
    }
    for (marker, seg) in segments(original) {
        if keep(marker) {
            out.extend_from_slice(seg);
        }
    }
    for (marker, seg) in new_segments {
        if !(0xE0..=0xEF).contains(&marker) && marker != 0xFE {
            out.extend_from_slice(seg);
        }
    }
    out.extend_from_slice(&new[data_start..]);
    set_exif_orientation(&mut out, 1);
    drop_exif_thumbnail(&mut out);
    out
}

/// The EXIF of the JPEG `original` as a bare TIFF block (what PNG's eXIf and WebP's EXIF
/// chunks hold), prepared as `with_exif_of` does for a JPEG: orientation normal, the small
/// preview image unlinked. None if the file has no EXIF.
pub fn exif_block_for_save(original: &[u8]) -> Option<Vec<u8>> {
    let (tiff, end) = exif_tiff(original)?;
    let tiff_bytes = original.get(tiff..end)?;
    let mut jpeg = vec![0xFF, 0xD8, 0xFF, 0xE1];
    jpeg.extend_from_slice(&((tiff_bytes.len() + 8) as u16).to_be_bytes());
    jpeg.extend_from_slice(b"Exif\0\0");
    jpeg.extend_from_slice(tiff_bytes);
    set_exif_orientation(&mut jpeg, 1);
    drop_exif_thumbnail(&mut jpeg);
    Some(jpeg[12..].to_vec())
}

/// The subsampling of a JPEG (for re-encoding the same way).
pub fn subsampling(bytes: &[u8]) -> Option<turbojpeg::Subsamp> {
    turbojpeg::read_header(bytes)
        .ok()
        .map(|h| h.subsamp)
        .filter(|s| !matches!(s, turbojpeg::Subsamp::Unknown))
}

/// Estimates the JPEG quality (1-100) from the luminance quantization table, the way
/// libjpeg scales its standard table.
pub fn estimate_quality(bytes: &[u8]) -> i32 {
    const STANDARD_SUM: u32 = 3_688; // sum of the libjpeg standard luminance table
    let table = segments(bytes).into_iter().find_map(|(m, seg)| {
        // DQT; first table must be 8-bit precision, id 0.
        (m == 0xDB && seg.len() >= 5 + 64 && seg[4] == 0).then(|| &seg[5..5 + 64])
    });
    let Some(table) = table else { return 90 };
    let sum: u32 = table.iter().map(|&v| u32::from(v)).sum();
    let scale = (sum * 100 + STANDARD_SUM / 2) / STANDARD_SUM;
    let quality = if scale <= 100 {
        (200 - scale as i32) / 2
    } else {
        5000 / scale as i32
    };
    quality.clamp(1, 100)
}

/// `bytes` without the EXIF, XMP, IPTC and comment segments (the colour profile stays).
pub fn strip_exif(bytes: &[u8]) -> Vec<u8> {
    let segs = segments(bytes);
    let data_start = segs.last().map_or(2, |(_, s)| {
        s.as_ptr() as usize - bytes.as_ptr() as usize + s.len()
    });
    let mut out = Vec::with_capacity(bytes.len());
    out.extend_from_slice(&[0xFF, 0xD8]);
    for (marker, seg) in segs {
        if !matches!(marker, 0xE1 | 0xED | 0xFE) {
            out.extend_from_slice(seg);
        }
    }
    out.extend_from_slice(&bytes[data_start..]);
    out
}

/// Position of the TIFF header inside the EXIF segment and the segment's end.
pub(crate) fn exif_tiff(bytes: &[u8]) -> Option<(usize, usize)> {
    let pos = segments(bytes).into_iter().find_map(|(m, seg)| {
        (m == 0xE1 && seg.len() > 18 && &seg[4..10] == b"Exif\0\0")
            .then(|| seg.as_ptr() as usize - bytes.as_ptr() as usize)
    })?;
    let seg_len = u16::from_be_bytes([bytes[pos + 2], bytes[pos + 3]]) as usize;
    Some((pos + 10, (pos + 2 + seg_len).min(bytes.len())))
}

/// Unlinks the small preview image stored in the EXIF (it would show the old picture
/// after an edit). Returns false if there was none.
pub fn drop_exif_thumbnail(bytes: &mut [u8]) -> bool {
    let Some((tiff, end)) = exif_tiff(bytes) else {
        return false;
    };
    let little = bytes[tiff] == b'I';
    let read = |b: &[u8], at: usize, n: usize| -> Option<usize> {
        let s = b.get(at..at + n).filter(|_| at + n <= end)?;
        Some(match (n, little) {
            (2, true) => u16::from_le_bytes([s[0], s[1]]) as usize,
            (2, false) => u16::from_be_bytes([s[0], s[1]]) as usize,
            (_, true) => u32::from_le_bytes([s[0], s[1], s[2], s[3]]) as usize,
            (_, false) => u32::from_be_bytes([s[0], s[1], s[2], s[3]]) as usize,
        })
    };
    let Some(ifd0) = read(bytes, tiff + 4, 4).map(|o| tiff + o) else {
        return false;
    };
    let Some(count) = read(bytes, ifd0, 2) else {
        return false;
    };
    let next_at = ifd0 + 2 + count * 12;
    match read(bytes, next_at, 4) {
        Some(0) | None => false,
        Some(_) => {
            bytes[next_at..next_at + 4].fill(0);
            true
        }
    }
}

/// Sets the EXIF orientation tag in place. Returns false if there is no such tag.
pub fn set_exif_orientation(bytes: &mut [u8], value: u16) -> bool {
    let Some(pos) = segments(bytes).into_iter().find_map(|(m, seg)| {
        (m == 0xE1 && seg.len() > 10 && &seg[4..10] == b"Exif\0\0")
            .then(|| seg.as_ptr() as usize - bytes.as_ptr() as usize)
    }) else {
        return false;
    };
    let tiff = pos + 10;
    let seg_len = u16::from_be_bytes([bytes[pos + 2], bytes[pos + 3]]) as usize;
    let end = (pos + 2 + seg_len).min(bytes.len());
    let get = |b: &[u8], at: usize, n: usize| -> Option<u32> {
        let s = b.get(at..at + n).filter(|_| at + n <= end)?;
        let little = b[tiff] == b'I';
        Some(match (n, little) {
            (2, true) => u32::from(u16::from_le_bytes([s[0], s[1]])),
            (2, false) => u32::from(u16::from_be_bytes([s[0], s[1]])),
            (4, true) => u32::from_le_bytes([s[0], s[1], s[2], s[3]]),
            _ => u32::from_be_bytes([s[0], s[1], s[2], s[3]]),
        })
    };
    let little = bytes[tiff] == b'I';
    let Some(ifd) = get(bytes, tiff + 4, 4) else {
        return false;
    };
    let ifd = tiff + ifd as usize;
    let Some(count) = get(bytes, ifd, 2) else {
        return false;
    };
    for i in 0..count as usize {
        let entry = ifd + 2 + i * 12;
        if get(bytes, entry, 2) == Some(0x0112) {
            let value_at = entry + 8;
            if value_at + 2 > end {
                return false;
            }
            let v = if little {
                value.to_le_bytes()
            } else {
                value.to_be_bytes()
            };
            bytes[value_at..value_at + 2].copy_from_slice(&v);
            return true;
        }
    }
    false
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A JPEG of `w` x `h` with four coloured quadrants: red top left, green top right,
    /// blue bottom left, white bottom right. With `orientation`, an EXIF segment is added.
    pub(crate) fn quadrants(w: usize, h: usize, orientation: Option<u16>) -> Vec<u8> {
        let mut px = Vec::with_capacity(w * h * 3);
        for y in 0..h {
            for x in 0..w {
                px.extend_from_slice(match (x < w / 2, y < h / 2) {
                    (true, true) => &[255, 0, 0],
                    (false, true) => &[0, 255, 0],
                    (true, false) => &[0, 0, 255],
                    (false, false) => &[255, 255, 255],
                });
            }
        }
        let image = Image {
            pixels: px.as_slice(),
            width: w,
            pitch: w * 3,
            height: h,
            format: PixelFormat::RGB,
        };
        let jpeg = turbojpeg::compress(image, 95, turbojpeg::Subsamp::Sub2x2)
            .unwrap()
            .to_vec();
        match orientation {
            None => jpeg,
            Some(o) => {
                // Big-endian TIFF with one IFD entry: Orientation (SHORT, 1 value).
                let mut tiff = b"MM\0\x2a\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01".to_vec();
                tiff.extend_from_slice(&o.to_be_bytes());
                tiff.extend_from_slice(&[0, 0, 0, 0, 0, 0]);
                let mut app1 = vec![0xFF, 0xE1];
                app1.extend_from_slice(&((2 + 6 + tiff.len()) as u16).to_be_bytes());
                app1.extend_from_slice(b"Exif\0\0");
                app1.extend_from_slice(&tiff);
                let mut out = jpeg[..2].to_vec();
                out.extend_from_slice(&app1);
                out.extend_from_slice(&jpeg[2..]);
                out
            }
        }
    }

    /// The upright picture as the viewer shows it: (width, height, colours of the
    /// top left and bottom right corners).
    fn upright(bytes: &[u8]) -> (usize, usize, [u8; 3], [u8; 3]) {
        let o = orientation::read(bytes);
        let img = turbojpeg::decompress(bytes, PixelFormat::RGB).unwrap();
        let px: Vec<[u8; 3]> = img.pixels.as_chunks::<3>().0.to_vec();
        let (px, [w, h]) = o.apply(&px, [img.width, img.height]);
        let round = |c: [u8; 3]| c.map(|v| if v > 128 { 255 } else { 0 });
        (w, h, round(px[w + 1]), round(px[(h - 2) * w + w - 2]))
    }

    const RED: [u8; 3] = [255, 0, 0];
    const GREEN: [u8; 3] = [0, 255, 0];
    const BLUE: [u8; 3] = [0, 0, 255];
    const WHITE: [u8; 3] = [255, 255, 255];

    #[test]
    fn rotates_and_flips_perfectly() {
        let jpeg = quadrants(64, 32, None);
        let right = transform(&jpeg, Orientation::Rotate90, Mode::Perfect).unwrap();
        // Turned right: the bottom left (blue) goes to the top left.
        assert_eq!(upright(&right), (32, 64, BLUE, GREEN));
        let left = transform(&jpeg, Orientation::Rotate270, Mode::Perfect).unwrap();
        assert_eq!(upright(&left), (32, 64, GREEN, BLUE));
        let flipped = transform(&jpeg, Orientation::FlipH, Mode::Perfect).unwrap();
        assert_eq!(upright(&flipped), (64, 32, GREEN, BLUE));
        let back = transform(&right, Orientation::Rotate270, Mode::Perfect).unwrap();
        assert_eq!(upright(&back), (64, 32, RED, WHITE));
    }

    #[test]
    fn exif_orientation_is_included_and_reset() {
        // Stored upright, but tagged "turn right" (6): on screen blue is top left.
        let jpeg = quadrants(64, 32, Some(6));
        assert_eq!(upright(&jpeg), (32, 64, BLUE, GREEN));
        let turned = transform(&jpeg, Orientation::Rotate90, Mode::Perfect).unwrap();
        assert_eq!(orientation::read(&turned), Orientation::Normal);
        // Turning right once more on screen: 180 degrees from the stored image.
        assert_eq!(upright(&turned), (64, 32, WHITE, RED));
        // Turning left undoes the tag only: no pixel change needed.
        let left = transform(&jpeg, Orientation::Rotate270, Mode::Perfect).unwrap();
        assert_eq!(upright(&left), (64, 32, RED, WHITE));
    }

    #[test]
    fn odd_size_asks_then_trims_or_reencodes() {
        let jpeg = quadrants(70, 36, Some(1));
        assert!(matches!(
            transform(&jpeg, Orientation::Rotate90, Mode::Perfect),
            Err(Error::NotPerfect)
        ));
        let trimmed = transform(&jpeg, Orientation::Rotate90, Mode::Trim).unwrap();
        let (w, h, ..) = upright(&trimmed);
        assert!(w <= 36 && h <= 70 && w >= 32 && h >= 64, "{w}x{h}");
        let reencoded = transform(&jpeg, Orientation::Rotate90, Mode::Reencode).unwrap();
        assert_eq!(upright(&reencoded), (36, 70, BLUE, GREEN));
        // The EXIF segment survived re-encoding.
        assert!(set_exif_orientation(&mut reencoded.clone(), 1));
    }

    fn crop_of(x: usize, y: usize, w: usize, h: usize) -> Option<PxRect> {
        Some(PxRect { x, y, w, h })
    }

    #[test]
    fn grid_follows_the_turn_and_partial_blocks() {
        // 70x36, 2x2 subsampling (16 px blocks): 6 and 4 px partial blocks.
        let jpeg = quadrants(70, 36, None);
        let g = grid(&jpeg, Orientation::Normal).unwrap();
        assert_eq!((g.origin, g.step, g.size), ([0, 0], [16, 16], [70, 36]));
        // Turned right: the bottom edge (4 px partial) goes to the left.
        let g = grid(&jpeg, Orientation::Rotate90).unwrap();
        assert_eq!((g.origin, g.size), ([4, 0], [36, 70]));
        // Flipped: the right edge (6 px) goes to the left.
        assert_eq!(grid(&jpeg, Orientation::FlipH).unwrap().origin, [6, 0]);
    }

    #[test]
    fn crop_alone_is_lossless_and_exact() {
        let jpeg = quadrants(64, 64, None);
        let out = turn_and_crop(&jpeg, Orientation::Normal, crop_of(32, 0, 32, 32), false).unwrap();
        // The top right quadrant: green everywhere.
        assert_eq!(upright(&out), (32, 32, GREEN, GREEN));
        assert!(matches!(
            turn_and_crop(&jpeg, Orientation::Normal, crop_of(5, 0, 20, 20), false),
            Err(Error::Unaligned)
        ));
    }

    #[test]
    fn turn_then_crop_inside_the_kept_part_needs_no_question() {
        let jpeg = quadrants(70, 36, None);
        // Turned right the image is 36x70 with the 4 px strip at the left; crop the bottom
        // half of the kept part (the turned top right quadrant is green, bottom right white...).
        let out =
            turn_and_crop(&jpeg, Orientation::Rotate90, crop_of(20, 48, 16, 22), false).unwrap();
        let (w, h, tl, br) = upright(&out);
        assert_eq!((w, h), (16, 22));
        // Bottom right on screen after a right turn = stored top right = green.
        assert_eq!((tl, br), (GREEN, GREEN));
        // Reaching into the trimmed strip asks.
        assert!(matches!(
            turn_and_crop(&jpeg, Orientation::Rotate90, crop_of(0, 0, 16, 16), false),
            Err(Error::NotPerfect)
        ));
        assert!(turn_and_crop(&jpeg, Orientation::Rotate90, crop_of(0, 0, 16, 16), true).is_ok());
    }

    #[test]
    fn exif_is_carried_without_icc() {
        let original = quadrants(32, 32, Some(6));
        let mut with_icc = original[..2].to_vec();
        with_icc.extend_from_slice(&[0xFF, 0xE2, 0, 6, b'I', b'C', b'C', 0]);
        with_icc.extend_from_slice(&original[2..]);
        let fresh = quadrants(16, 16, None);
        let out = with_exif_of(&with_icc, &fresh);
        let markers: Vec<u8> = segments(&out).into_iter().map(|(m, _)| m).collect();
        assert!(markers.contains(&0xE1));
        assert!(!markers.contains(&0xE2));
        assert_eq!(orientation::read(&out), Orientation::Normal);
        assert_eq!(upright(&out).0, 16);
    }

    #[test]
    fn quality_estimate_is_close() {
        for q in [50, 75, 90, 95] {
            let img = Image {
                pixels: &[0u8; 16 * 16 * 3][..],
                width: 16,
                pitch: 48,
                height: 16,
                format: PixelFormat::RGB,
            };
            let jpeg = turbojpeg::compress(img, q, turbojpeg::Subsamp::Sub2x2).unwrap();
            let est = estimate_quality(&jpeg);
            assert!((est - q).abs() <= 2, "{q} -> {est}");
        }
    }

    /// Where IFD0's "next IFD" pointer (the thumbnail link) sits in a `quadrants` JPEG.
    fn next_ifd_at(jpeg: &[u8]) -> usize {
        let exif = jpeg.windows(6).position(|w| w == b"Exif\0\0").unwrap();
        exif + 6 + 22
    }

    #[test]
    fn turning_unlinks_the_exif_thumbnail() {
        let mut jpeg = quadrants(32, 32, Some(1));
        let at = next_ifd_at(&jpeg);
        jpeg[at..at + 4].copy_from_slice(&[0, 0, 0, 26]);
        let turned = transform(&jpeg, Orientation::Rotate90, Mode::Perfect).unwrap();
        let at = next_ifd_at(&turned);
        assert_eq!(&turned[at..at + 4], &[0, 0, 0, 0]);
        // Nothing turned: the file is left as it was.
        let same = transform(&jpeg, Orientation::Normal, Mode::Perfect).unwrap();
        assert_eq!(same, jpeg);
    }

    #[test]
    fn strip_exif_keeps_the_image_and_the_profile() {
        let original = quadrants(32, 32, Some(1));
        let mut with_icc = original[..2].to_vec();
        with_icc.extend_from_slice(&[0xFF, 0xE2, 0, 6, b'I', b'C', b'C', 0]);
        with_icc.extend_from_slice(&original[2..]);
        let out = strip_exif(&with_icc);
        let markers: Vec<u8> = segments(&out).into_iter().map(|(m, _)| m).collect();
        assert!(!markers.contains(&0xE1));
        assert!(markers.contains(&0xE2));
        assert_eq!(upright(&out).0, 32);
    }
}
