//! Making one thumbnail: from the disk cache, or decoded and shrunk (then cached).
//! Runs on the generator threads only.

use std::path::Path;
use std::sync::Arc;

use eframe::egui::{Color32, ColorImage};

use super::store::{self, DiskCache};

/// A finished thumbnail, ready for texture upload (premultiplied pixels, upright).
pub struct Thumb {
    pub image: ColorImage,
    /// Some pixel is transparent (a checkerboard is drawn behind it).
    pub has_alpha: bool,
}

/// Where a thumbnail came from (for the timing log).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Disk,
    Generated,
}

/// JPEG quality of cached thumbnails.
const JPEG_QUALITY: i32 = 85;

/// Thumbnail of `path` with the long side `tier` (or smaller if the image is smaller).
pub fn make(disk: &Arc<DiskCache>, path: &Path, tier: u32) -> Result<(Thumb, Source), String> {
    let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
    let key = store::key(path, meta.len(), store::mtime_nanos(&meta), tier);
    if let Some(bytes) = disk.read(key) {
        match decode_cached(&bytes) {
            Some(thumb) => return Ok((thumb, Source::Disk)),
            None => {
                log::warn!(
                    "damaged thumbnail cache file, regenerating: {}",
                    path.display()
                );
                disk.remove(key);
            }
        }
    }
    let thumb = render(path, tier)?;
    match encode(&thumb) {
        Some(bytes) => disk.write(key, &bytes),
        None => log::warn!("thumbnail not cached (encoding failed): {}", path.display()),
    }
    Ok((thumb, Source::Generated))
}

/// Decodes the file with the normal decoder (reduced where it can), shrinks it to `tier`
/// and turns it upright.
fn render(path: &Path, tier: u32) -> Result<Thumb, String> {
    let tier = tier as usize;
    let decoded =
        crate::decode::decode(path, Some([tier, tier])).map_err(|e| e.code().to_owned())?;
    let image = decoded.image;
    let [w, h] = image.resolution();
    let scale = (tier as f32 / w.max(h) as f32).min(1.0);
    let (nw, nh) = (
        ((w as f32 * scale).round() as usize).max(1),
        ((h as f32 * scale).round() as usize).max(1),
    );
    let pixels = if (nw, nh) == (w, h) {
        image.pixels().to_vec()
    } else {
        let src = image::RgbaImage::from_raw(w as u32, h as u32, image.as_raw().to_vec())
            .ok_or("bad pixel buffer")?;
        let small = image::imageops::thumbnail(&src, nw as u32, nh as u32);
        small
            .as_raw()
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| Color32::from_rgba_premultiplied(p[0], p[1], p[2], p[3]))
            .collect()
    };
    let (pixels, size) = decoded.orientation.apply(&pixels, [nw, nh]);
    let has_alpha = pixels.iter().any(|p| p.a() != 255);
    Ok(Thumb {
        image: ColorImage::new(size, pixels),
        has_alpha,
    })
}

/// JPEG for opaque thumbnails, QOI (lossless, keeps alpha) for transparent ones.
fn encode(thumb: &Thumb) -> Option<Vec<u8>> {
    let [w, h] = thumb.image.resolution();
    if !thumb.has_alpha {
        let rgb: Vec<u8> = thumb
            .image
            .pixels()
            .iter()
            .flat_map(|p| [p.r(), p.g(), p.b()])
            .collect();
        let image = turbojpeg::Image {
            pixels: rgb.as_slice(),
            width: w,
            pitch: w * 3,
            height: h,
            format: turbojpeg::PixelFormat::RGB,
        };
        let jpeg = turbojpeg::compress(image, JPEG_QUALITY, turbojpeg::Subsamp::Sub2x2).ok()?;
        return Some(jpeg.to_vec());
    }
    use image::ImageEncoder;
    let straight: Vec<u8> = thumb
        .image
        .pixels()
        .iter()
        .flat_map(|p| p.to_srgba_unmultiplied())
        .collect();
    let mut out = Vec::new();
    image::codecs::qoi::QoiEncoder::new(&mut out)
        .write_image(
            &straight,
            w as u32,
            h as u32,
            image::ExtendedColorType::Rgba8,
        )
        .ok()?;
    Some(out)
}

/// Reads a cached thumbnail back (JPEG or QOI, told apart by the first bytes).
fn decode_cached(bytes: &[u8]) -> Option<Thumb> {
    if bytes.starts_with(&[0xFF, 0xD8]) {
        let img = turbojpeg::decompress(bytes, turbojpeg::PixelFormat::RGBA).ok()?;
        let image = ColorImage::from_rgba_unmultiplied([img.width, img.height], &img.pixels);
        return Some(Thumb {
            image,
            has_alpha: false,
        });
    }
    if bytes.starts_with(b"qoif") {
        let img = image::load_from_memory_with_format(bytes, image::ImageFormat::Qoi)
            .ok()?
            .to_rgba8();
        let size = [img.width() as usize, img.height() as usize];
        let image = ColorImage::from_rgba_unmultiplied(size, img.as_raw());
        let has_alpha = image.pixels().iter().any(|p| p.a() != 255);
        return Some(Thumb { image, has_alpha });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("rv-gen-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn gradient(w: usize, h: usize, alpha: bool) -> Thumb {
        let pixels = (0..w * h)
            .map(|i| {
                let (x, y) = (i % w, i / w);
                let a = if alpha && x < w / 2 { 128 } else { 255 };
                Color32::from_rgba_unmultiplied((x * 255 / w) as u8, (y * 255 / h) as u8, 90, a)
            })
            .collect();
        Thumb {
            image: ColorImage::new([w, h], pixels),
            has_alpha: alpha,
        }
    }

    #[test]
    fn opaque_round_trip_through_jpeg() {
        let thumb = gradient(64, 48, false);
        let bytes = encode(&thumb).unwrap();
        assert!(bytes.starts_with(&[0xFF, 0xD8]), "JPEG");
        let back = decode_cached(&bytes).unwrap();
        assert_eq!(back.image.resolution(), [64, 48]);
        assert!(!back.has_alpha);
        let (a, b) = (thumb.image.pixels()[100], back.image.pixels()[100]);
        assert!(
            (i32::from(a.g()) - i32::from(b.g())).abs() < 12,
            "{a:?} {b:?}"
        );
    }

    #[test]
    fn transparent_round_trip_through_qoi_is_exact_enough() {
        let thumb = gradient(40, 30, true);
        let bytes = encode(&thumb).unwrap();
        assert!(bytes.starts_with(b"qoif"), "QOI");
        let back = decode_cached(&bytes).unwrap();
        assert!(back.has_alpha);
        assert_eq!(back.image.resolution(), [40, 30]);
        let (a, b) = (thumb.image.pixels()[5], back.image.pixels()[5]);
        assert_eq!(a.a(), b.a());
        assert!(
            (i32::from(a.r()) - i32::from(b.r())).abs() <= 2,
            "{a:?} {b:?}"
        );
    }

    #[test]
    fn garbage_is_not_a_thumbnail() {
        assert!(decode_cached(b"nonsense").is_none());
        assert!(decode_cached(&[0xFF, 0xD8, 1, 2, 3]).is_none());
    }

    #[test]
    fn make_caches_and_reads_back_and_regenerates_a_damaged_file() {
        let dir = temp_dir("make");
        let root = dir.join("cache");
        let disk = DiskCache::new(root.clone(), 1 << 30);
        let src = dir.join("pic.png");
        image::RgbaImage::from_fn(300, 200, |x, y| image::Rgba([x as u8, y as u8, 7, 255]))
            .save(&src)
            .unwrap();
        let (t1, s1) = make(&disk, &src, 192).unwrap();
        assert_eq!(s1, Source::Generated);
        assert_eq!(
            t1.image.resolution(),
            [192, 128],
            "long side = tier, aspect kept"
        );
        let (t2, s2) = make(&disk, &src, 192).unwrap();
        assert_eq!(s2, Source::Disk);
        assert_eq!(t2.image.resolution(), [192, 128]);
        // another tier is another file
        let (_, s3) = make(&disk, &src, 384).unwrap();
        assert_eq!(s3, Source::Generated);
        // damage the cached file: it is generated again
        let meta = std::fs::metadata(&src).unwrap();
        let mtime = meta
            .modified()
            .unwrap()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap();
        let file = store::file_of(&root, store::key(&src, meta.len(), mtime.as_nanos(), 192));
        std::fs::write(&file, b"broken").unwrap();
        let (_, s4) = make(&disk, &src, 192).unwrap();
        assert_eq!(s4, Source::Generated);
        let (_, s5) = make(&disk, &src, 192).unwrap();
        assert_eq!(s5, Source::Disk);
        // a missing file is an error, not a panic
        assert!(make(&disk, &dir.join("none.png"), 192).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
