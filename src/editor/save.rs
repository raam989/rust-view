//! Saving: choosing the file format, encoding, and the lossless JPEG path.

use crate::files::{WriteMode, WriteOptions, write_atomic_bytes};
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use image::ImageEncoder;

use super::ops::Op;
use super::pixels::{Pixels, PxRect};
use crate::decode::Orientation;
use crate::files::lossless;
use crate::files::marks::SaveMark;

/// Formats we can write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Jpeg,
    Png,
    WebP,
    Tiff,
    Bmp,
}

impl Format {
    pub const ALL: [Format; 5] = [
        Format::Jpeg,
        Format::Png,
        Format::WebP,
        Format::Tiff,
        Format::Bmp,
    ];

    /// By the file extension.
    pub fn from_path(path: &Path) -> Option<Self> {
        let ext = path.extension()?.to_string_lossy().to_lowercase();
        Some(match ext.as_str() {
            "jpg" | "jpeg" | "jpe" | "jfif" => Format::Jpeg,
            "png" => Format::Png,
            "webp" => Format::WebP,
            "tif" | "tiff" => Format::Tiff,
            "bmp" => Format::Bmp,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Format::Jpeg => "JPEG",
            Format::Png => "PNG",
            Format::WebP => "WebP",
            Format::Tiff => "TIFF",
            Format::Bmp => "BMP",
        }
    }

    pub fn extensions(self) -> &'static [&'static str] {
        match self {
            Format::Jpeg => &["jpg", "jpeg"],
            Format::Png => &["png"],
            Format::WebP => &["webp"],
            Format::Tiff => &["tif", "tiff"],
            Format::Bmp => &["bmp"],
        }
    }
}

/// The edit steps as one turn and one crop, if they can all be done losslessly on a JPEG.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Plan {
    /// Turn of the image as first shown (EXIF already applied).
    pub turn: Orientation,
    /// Crop in the turned image; None = whole image.
    pub crop: Option<PxRect>,
}

/// Where `r` (in an image of `size`) ends up after turning the image by `o`.
fn turn_rect(o: Orientation, r: PxRect, size: [usize; 2]) -> PxRect {
    let [w, h] = size.map(|v| v as f64);
    let (a, b) = (
        o.display_uv(r.x as f32 / w as f32, r.y as f32 / h as f32),
        o.display_uv(r.right() as f32 / w as f32, r.bottom() as f32 / h as f32),
    );
    let [nw, nh] = o.display_size(size).map(|v| v as f64);
    let x0 = (a.0.min(b.0) as f64 * nw).round() as usize;
    let x1 = (a.0.max(b.0) as f64 * nw).round() as usize;
    let y0 = (a.1.min(b.1) as f64 * nh).round() as usize;
    let y1 = (a.1.max(b.1) as f64 * nh).round() as usize;
    PxRect {
        x: x0,
        y: y0,
        w: x1 - x0,
        h: y1 - y0,
    }
}

/// Folds `ops` (applied to an image of `size`) into one turn and one crop.
pub fn fold(ops: &[Op], size: [usize; 2]) -> Option<Plan> {
    let mut turn = Orientation::Normal;
    let mut full = size;
    let mut crop = PxRect {
        x: 0,
        y: 0,
        w: size[0],
        h: size[1],
    };
    for op in ops {
        match *op {
            Op::Turn(o) => {
                crop = turn_rect(o, crop, full);
                full = o.display_size(full);
                turn = turn.then(o);
            }
            Op::Crop(r) => {
                crop = PxRect {
                    x: crop.x + r.x,
                    y: crop.y + r.y,
                    w: r.w.min(crop.w.saturating_sub(r.x)),
                    h: r.h.min(crop.h.saturating_sub(r.y)),
                };
            }
            _ => return None,
        }
    }
    let whole = crop
        == PxRect {
            x: 0,
            y: 0,
            w: full[0],
            h: full[1],
        };
    Some(Plan {
        turn,
        crop: (!whole).then_some(crop),
    })
}

/// Encodes `p` as `format`. `quality`: JPEG quality 1-100. `exif_from`: the original JPEG
/// whose EXIF (and XMP, IPTC, comment) is carried over.
pub fn encode(
    p: &Pixels,
    format: Format,
    quality: u8,
    subsamp: Option<turbojpeg::Subsamp>,
    exif_from: Option<&[u8]>,
) -> Result<Vec<u8>, String> {
    let alpha = p.has_alpha();
    if format == Format::Jpeg {
        let rgb: Vec<u8> = p
            .data
            .iter()
            .flat_map(|&[r, g, b, a]| {
                let over =
                    |c: u8| ((c as u32 * a as u32 + 255 * (255 - a as u32) + 127) / 255) as u8;
                [over(r), over(g), over(b)]
            })
            .collect();
        let image = turbojpeg::Image {
            pixels: rgb.as_slice(),
            width: p.width,
            pitch: p.width * 3,
            height: p.height,
            format: turbojpeg::PixelFormat::RGB,
        };
        let subsamp = match subsamp {
            Some(turbojpeg::Subsamp::Gray) if !is_gray(&rgb) => turbojpeg::Subsamp::Sub2x2,
            Some(s) => s,
            None => turbojpeg::Subsamp::Sub2x2,
        };
        let jpeg = turbojpeg::compress(image, quality.clamp(1, 100) as i32, subsamp)
            .map_err(|e| e.to_string())?;
        return Ok(match exif_from {
            Some(original) => lossless::with_exif_of(original, &jpeg),
            None => jpeg.to_vec(),
        });
    }
    let image_format = match format {
        Format::Png => image::ImageFormat::Png,
        Format::WebP => image::ImageFormat::WebP,
        Format::Tiff => image::ImageFormat::Tiff,
        Format::Bmp => image::ImageFormat::Bmp,
        Format::Jpeg => unreachable!(),
    };
    let (buf, color) = if alpha {
        (
            p.data.as_flattened().to_vec(),
            image::ExtendedColorType::Rgba8,
        )
    } else {
        let rgb = p.data.iter().flat_map(|&[r, g, b, _]| [r, g, b]).collect();
        (rgb, image::ExtendedColorType::Rgb8)
    };
    let (w, h) = (p.width as u32, p.height as u32);
    let exif = exif_from
        .and_then(lossless::exif_block_for_save)
        .filter(|_| matches!(format, Format::Png | Format::WebP));
    let mut out = Cursor::new(Vec::new());
    match (format, exif) {
        (Format::Png, Some(exif)) => {
            let mut enc = image::codecs::png::PngEncoder::new(&mut out);
            enc.set_exif_metadata(exif).map_err(|e| e.to_string())?;
            enc.write_image(&buf, w, h, color)
                .map_err(|e| e.to_string())?;
        }
        (Format::WebP, Some(exif)) => {
            let mut enc = image::codecs::webp::WebPEncoder::new_lossless(&mut out);
            enc.set_exif_metadata(exif).map_err(|e| e.to_string())?;
            enc.write_image(&buf, w, h, color)
                .map_err(|e| e.to_string())?;
        }
        _ => image::write_buffer_with_format(&mut out, &buf, w, h, color, image_format)
            .map_err(|e| e.to_string())?,
    }
    Ok(out.into_inner())
}

/// True if every pixel of the RGB bytes is grey (R = G = B).
fn is_gray(rgb: &[u8]) -> bool {
    rgb.as_chunks::<3>()
        .0
        .iter()
        .all(|&[r, g, b]| r == g && g == b)
}

/// Where the pixels to save come from.
pub enum Source {
    /// The editor's current image; `high_depth`: the file had more than 8 bits per channel.
    Edited {
        pixels: Arc<Pixels>,
        high_depth: bool,
    },
    /// A file as shown in the viewer (with its on-screen turn): decoded when needed.
    File { path: PathBuf, turn: Orientation },
}

impl Source {
    /// The pixels, and whether the file had more than 8 bits per channel.
    fn pixels(&self) -> Result<(Arc<Pixels>, bool), String> {
        match self {
            Source::Edited { pixels, high_depth } => Ok((Arc::clone(pixels), *high_depth)),
            Source::File { path, turn } => {
                let d = crate::decode::decode(path, None).map_err(|e| e.code().to_owned())?;
                let p = Pixels::from_decoded(&d.image, d.orientation.then(*turn));
                Ok((Arc::new(p), d.high_depth))
            }
        }
    }
}

/// The lossless JPEG path: try it, trim the edge if needed, or not at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lossless {
    Try,
    Trim,
    Off,
}

/// The file to write for a name picked in the save dialog, its format, and `new_file`:
/// a name without a known extension gets that of `default`, and the dialog has not asked
/// about that name, so it must not replace a file.
pub fn target_for(mut chosen: PathBuf, default: Format) -> (PathBuf, Format, bool) {
    match Format::from_path(&chosen) {
        Some(format) => (chosen, format, false),
        None => {
            chosen.set_extension(default.extensions()[0]);
            (chosen, default, true)
        }
    }
}

/// Everything a save needs; runs on a background thread (`run`).
pub struct Request {
    pub target: PathBuf,
    /// The file the picture was opened from (none for a pasted picture); decides what
    /// happens to its favourite / rejected mark.
    pub source_path: Option<PathBuf>,
    /// Never replace a file: the user has not been asked about this name.
    pub new_file: bool,
    pub format: Format,
    pub quality: u8,
    pub keep_exif: bool,
    /// Copy the old file to "name.orig.ext" first (only if no such copy exists).
    pub backup: bool,
    pub keep_date: bool,
    pub lossless: Lossless,
    pub source: Source,
    /// The original JPEG file content (lossless path, EXIF), if the original is a JPEG.
    pub original: Option<Arc<Vec<u8>>>,
    /// The edit steps folded, if they can be done losslessly.
    pub plan: Option<Plan>,
}

#[derive(Debug)]
pub enum SaveError {
    /// The lossless turn would cut the edge: ask (trim or re-encode).
    NotPerfect,
    /// `new_file` is set and there is a file of that name.
    Exists,
    Failed(String),
}

/// The result of a successful save.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Saved {
    pub lossless: bool,
    /// The file had more than 8 bits per channel; it was written with 8.
    pub reduced_depth: bool,
    /// EXIF was wanted and the file has some, but TIFF / BMP cannot carry it here.
    pub exif_dropped: bool,
}

impl Request {
    pub fn run(&self) -> Result<Saved, SaveError> {
        let lossless_bytes = match (&self.original, self.plan) {
            (Some(original), Some(plan))
                if self.format == Format::Jpeg && self.lossless != Lossless::Off =>
            {
                match lossless::turn_and_crop(
                    original,
                    plan.turn,
                    plan.crop,
                    self.lossless == Lossless::Trim,
                ) {
                    Ok(bytes) if !self.keep_exif => Some(lossless::strip_exif(&bytes)),
                    Ok(bytes) => Some(bytes),
                    Err(lossless::Error::NotPerfect) => return Err(SaveError::NotPerfect),
                    Err(e) => {
                        log::info!("lossless save not possible ({e:?}), re-encoding");
                        None
                    }
                }
            }
            _ => None,
        };
        let lossless = lossless_bytes.is_some();
        let mut reduced_depth = false;
        let mut bytes = match lossless_bytes {
            Some(b) => b,
            None if matches!(self.source, Source::File { .. })
                && self.format == Format::Jpeg
                && self.original.is_some()
                && self.plan.is_some() =>
            {
                let (Some(original), Some(plan)) = (&self.original, self.plan) else {
                    unreachable!()
                };
                let bytes = lossless::transform(original, plan.turn, lossless::Mode::Reencode)
                    .map_err(|e| {
                        SaveError::Failed(match e {
                            lossless::Error::Jpeg(m) => m,
                            other => format!("{other:?}"),
                        })
                    })?;
                if self.keep_exif {
                    bytes
                } else {
                    lossless::strip_exif(&bytes)
                }
            }
            None => {
                let (pixels, high_depth) = self.source.pixels().map_err(SaveError::Failed)?;
                reduced_depth = high_depth;
                let original = self.original.as_deref().map(Vec::as_slice);
                encode(
                    &pixels,
                    self.format,
                    self.quality,
                    original.and_then(lossless::subsampling),
                    original.filter(|_| self.keep_exif),
                )
                .map_err(SaveError::Failed)?
            }
        };
        let jpeg = self.format == Format::Jpeg;
        let mark = SaveMark::new(
            self.source_path.as_deref(),
            Some(&self.target),
            jpeg,
            jpeg && self.keep_exif && self.original.is_some(),
        );
        mark.apply(&mut bytes);
        if self.new_file {
            let options = WriteOptions::new(WriteMode::NoReplace);
            write_atomic_bytes(&self.target, &bytes, &options)
        } else {
            crate::files::write_file(&self.target, &bytes, self.backup, self.keep_date)
        }
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::AlreadyExists if self.new_file => SaveError::Exists,
            _ => SaveError::Failed(e.to_string()),
        })?;
        mark.finish(&self.target);
        log::info!(
            "saved {} ({} bytes, lossless: {lossless})",
            self.target.display(),
            bytes.len()
        );
        let exif_dropped = self.keep_exif
            && matches!(self.format, Format::Tiff | Format::Bmp)
            && self
                .original
                .as_deref()
                .is_some_and(|o| lossless::exif_tiff(o).is_some());
        Ok(Saved {
            lossless,
            reduced_depth,
            exif_dropped,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::pixels::tests::numbered;

    fn r(x: usize, y: usize, w: usize, h: usize) -> PxRect {
        PxRect { x, y, w, h }
    }

    #[test]
    fn fold_gives_the_same_result_as_the_steps() {
        let img = numbered(40, 30);
        let ops = [
            Op::Crop(r(4, 2, 20, 16)),
            Op::Turn(Orientation::Rotate90),
            Op::Crop(r(2, 3, 10, 8)),
            Op::Turn(Orientation::FlipH),
        ];
        let mut stepwise = img.clone();
        for op in &ops {
            stepwise = op.apply(&stepwise);
        }
        let plan = fold(&ops, img.size()).unwrap();
        let folded = img.turn(plan.turn).crop(plan.crop.unwrap());
        assert_eq!(folded, stepwise);
    }

    #[test]
    fn fold_refuses_lossy_steps_and_drops_a_whole_image_crop() {
        assert_eq!(
            fold(
                &[Op::Resize {
                    width: 2,
                    height: 2
                }],
                [4, 4]
            ),
            None
        );
        let plan = fold(&[Op::Turn(Orientation::Rotate90)], [4, 3]).unwrap();
        assert_eq!(plan.crop, None);
    }

    #[test]
    fn formats_by_extension() {
        assert_eq!(Format::from_path(Path::new("a.JPEG")), Some(Format::Jpeg));
        assert_eq!(Format::from_path(Path::new("a.tif")), Some(Format::Tiff));
        assert_eq!(Format::from_path(Path::new("a.heic")), None);
    }

    #[test]
    fn png_round_trip_keeps_alpha() {
        let mut p = numbered(5, 4);
        p.data[3][3] = 100;
        let bytes = encode(&p, Format::Png, 90, None, None).unwrap();
        let back = image::load_from_memory(&bytes).unwrap().into_rgba8();
        assert_eq!(back.as_raw().as_slice(), p.data.as_flattened());
    }

    #[test]
    fn grey_original_does_not_make_colours_grey() {
        let red = Pixels::new(16, 16, vec![[255, 0, 0, 255]; 256]);
        let gray = Some(turbojpeg::Subsamp::Gray);
        let bytes = encode(&red, Format::Jpeg, 95, gray, None).unwrap();
        let back = turbojpeg::decompress(&bytes, turbojpeg::PixelFormat::RGB).unwrap();
        assert!(back.pixels[0] > 200 && back.pixels[1] < 60, "still red");
        // A grey image keeps the grey setting.
        let grey = Pixels::new(16, 16, vec![[90, 90, 90, 255]; 256]);
        let bytes = encode(&grey, Format::Jpeg, 95, gray, None).unwrap();
        assert_eq!(
            turbojpeg::read_header(&bytes).unwrap().subsamp,
            turbojpeg::Subsamp::Gray
        );
    }

    fn request(target: PathBuf, original: Vec<u8>, ops: &[Op], lossless: Lossless) -> Request {
        let decoded = turbojpeg::decompress(&original, turbojpeg::PixelFormat::RGBA).unwrap();
        let mut p = Pixels::new(
            decoded.width,
            decoded.height,
            decoded.pixels.as_chunks::<4>().0.to_vec(),
        );
        for op in ops {
            p = op.apply(&p);
        }
        Request {
            target,
            source_path: None,
            new_file: false,
            format: Format::Jpeg,
            quality: 90,
            keep_exif: true,
            backup: true,
            keep_date: false,
            lossless,
            plan: fold(ops, [decoded.width, decoded.height]),
            source: Source::Edited {
                pixels: Arc::new(p),
                high_depth: false,
            },
            original: Some(Arc::new(original)),
        }
    }

    #[test]
    fn save_turn_and_crop_losslessly_then_reencode_after_resize() {
        let dir = crate::files::tests::test_dir("save");
        let file = dir.join("kep.jpg");
        let original = lossless::tests::quadrants(64, 48, Some(1));
        std::fs::write(&file, &original).unwrap();
        let ops = [
            Op::Turn(Orientation::Rotate90),
            Op::Crop(PxRect {
                x: 16,
                y: 16,
                w: 20,
                h: 30,
            }),
        ];
        let saved = request(file.clone(), original.clone(), &ops, Lossless::Try)
            .run()
            .unwrap();
        assert!(saved.lossless);
        let header = turbojpeg::read_header(&std::fs::read(&file).unwrap()).unwrap();
        assert_eq!((header.width, header.height), (20, 30));
        assert_eq!(
            std::fs::read(crate::files::backup_path(&file)).unwrap(),
            original
        );
        // A resize cannot be lossless: re-encoded, EXIF kept.
        let ops = [Op::Resize {
            width: 32,
            height: 24,
        }];
        let saved = request(file.clone(), original, &ops, Lossless::Try)
            .run()
            .unwrap();
        assert!(!saved.lossless);
        let bytes = std::fs::read(&file).unwrap();
        let header = turbojpeg::read_header(&bytes).unwrap();
        assert_eq!((header.width, header.height), (32, 24));
        assert!(lossless::set_exif_orientation(&mut bytes.clone(), 1));
    }

    #[test]
    fn jpeg_puts_transparency_on_white() {
        let p = Pixels::new(16, 16, vec![[0, 0, 0, 0]; 256]);
        let bytes = encode(&p, Format::Jpeg, 95, None, None).unwrap();
        let back = turbojpeg::decompress(&bytes, turbojpeg::PixelFormat::RGB).unwrap();
        assert!(back.pixels.iter().all(|&v| v > 250));
    }

    #[test]
    fn a_completed_name_never_replaces_a_file() {
        let dir = crate::files::tests::test_dir("save-new-file");
        let file = dir.join("in.png");
        image::RgbaImage::new(4, 4).save(&file).unwrap();
        // A full name was confirmed by the dialog, a completed one was not.
        let full = target_for(dir.join("a.webp"), Format::Png);
        assert_eq!(full, (dir.join("a.webp"), Format::WebP, false));
        let (target, format, new_file) = target_for(dir.join("out"), Format::Png);
        assert_eq!((&target, new_file), (&dir.join("out.png"), true));
        std::fs::write(&target, b"old").unwrap();
        let request = |new_file| Request {
            target: target.clone(),
            source_path: None,
            new_file,
            format,
            quality: 90,
            keep_exif: true,
            backup: false,
            keep_date: false,
            lossless: Lossless::Try,
            source: Source::File {
                path: file.clone(),
                turn: Orientation::Normal,
            },
            original: None,
            plan: None,
        };
        assert!(matches!(request(true).run(), Err(SaveError::Exists)));
        assert_eq!(std::fs::read(&target).unwrap(), b"old");
        request(false).run().unwrap();
        assert_ne!(std::fs::read(&target).unwrap(), b"old");
        std::fs::remove_file(&target).unwrap();
        request(true).run().unwrap();
        assert!(target.exists());
    }

    #[test]
    fn sixteen_bit_png_is_reported_as_reduced() {
        let dir = crate::files::tests::test_dir("depth16");
        let file = dir.join("deep.png");
        image::ImageBuffer::<image::Rgb<u16>, _>::from_pixel(8, 8, image::Rgb([40_000, 0, 0]))
            .save(&file)
            .unwrap();
        let request = Request {
            target: dir.join("out.png"),
            source_path: None,
            new_file: false,
            format: Format::Png,
            quality: 90,
            keep_exif: true,
            backup: false,
            keep_date: false,
            lossless: Lossless::Try,
            source: Source::File {
                path: file,
                turn: Orientation::Rotate90,
            },
            original: None,
            plan: None,
        };
        assert!(request.run().unwrap().reduced_depth);
    }

    /// CRC-32 of PNG chunks (to check the chunk the encoder wrote).
    fn crc32(data: &[u8]) -> u32 {
        let mut crc = 0xFFFF_FFFFu32;
        for &b in data {
            crc ^= u32::from(b);
            for _ in 0..8 {
                crc = if crc & 1 == 1 {
                    (crc >> 1) ^ 0xEDB8_8320
                } else {
                    crc >> 1
                };
            }
        }
        !crc
    }

    /// The PNG chunks as (type, data), with every CRC checked.
    fn png_chunks(png: &[u8]) -> Vec<([u8; 4], Vec<u8>)> {
        let mut out = Vec::new();
        let mut at = 8;
        while at + 12 <= png.len() {
            let len = u32::from_be_bytes(png[at..at + 4].try_into().unwrap()) as usize;
            let kind: [u8; 4] = png[at + 4..at + 8].try_into().unwrap();
            let data = &png[at + 8..at + 8 + len];
            let crc = u32::from_be_bytes(png[at + 8 + len..at + 12 + len].try_into().unwrap());
            assert_eq!(crc, crc32(&png[at + 4..at + 8 + len]), "CRC of {kind:?}");
            out.push((kind, data.to_vec()));
            at += 12 + len;
        }
        out
    }

    fn exif_of(bytes: &[u8]) -> exif::Exif {
        exif::Reader::new()
            .read_from_container(&mut Cursor::new(bytes))
            .expect("EXIF readable")
    }

    fn pixels(alpha: bool) -> Pixels {
        let mut p = numbered(16, 12);
        if alpha {
            p.data[5][3] = 100;
        }
        p
    }

    #[test]
    fn png_and_webp_carry_the_exif() {
        let source = crate::meta::dates::tests::jpeg_with_dates(
            false,
            None,
            Some("2024:05:01 12:00:00"),
            None,
        );
        for format in [Format::Png, Format::WebP] {
            for alpha in [false, true] {
                let bytes = encode(&pixels(alpha), format, 90, None, Some(&source)).unwrap();
                let exif = exif_of(&bytes);
                let field = exif
                    .get_field(exif::Tag::DateTimeOriginal, exif::In::PRIMARY)
                    .unwrap();
                assert_eq!(field.display_value().to_string(), "2024-05-01 12:00:00");
                let img = image::load_from_memory(&bytes).unwrap();
                assert_eq!((img.width(), img.height()), (16, 12));
                if format == Format::Png {
                    let chunks = png_chunks(&bytes);
                    let kinds: Vec<_> = chunks.iter().map(|c| c.0).collect();
                    let exif_at = kinds.iter().position(|k| k == b"eXIf").unwrap();
                    assert!(exif_at < kinds.iter().position(|k| k == b"IDAT").unwrap());
                    // The chunk is the bare TIFF block.
                    assert!(chunks[exif_at].1.starts_with(b"MM\0*"));
                } else {
                    assert_eq!(&bytes[..4], b"RIFF");
                    assert_eq!(
                        u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize,
                        bytes.len() - 8
                    );
                    assert_eq!(&bytes[12..16], b"VP8X");
                    assert_ne!(bytes[20] & 0x08, 0, "EXIF flag");
                    assert_eq!(bytes[20] & 0x10 != 0, alpha, "alpha flag");
                    assert!(bytes.windows(4).any(|w| w == b"EXIF"));
                }
            }
        }
    }

    #[test]
    fn saved_exif_orientation_is_normal() {
        let source = crate::files::lossless::tests::quadrants(16, 16, Some(6));
        for format in [Format::Png, Format::WebP] {
            let bytes = encode(&pixels(false), format, 90, None, Some(&source)).unwrap();
            let exif = exif_of(&bytes);
            let o = exif
                .get_field(exif::Tag::Orientation, exif::In::PRIMARY)
                .unwrap();
            assert_eq!(o.value.get_uint(0), Some(1));
        }
    }

    #[test]
    fn no_exif_without_a_source_or_in_tiff_and_bmp() {
        let source = crate::files::lossless::tests::quadrants(16, 16, Some(6));
        for format in [Format::Png, Format::WebP] {
            let bytes = encode(&pixels(false), format, 90, None, None).unwrap();
            assert!(
                exif::Reader::new()
                    .read_from_container(&mut Cursor::new(&bytes))
                    .is_err()
            );
            assert!(image::load_from_memory(&bytes).is_ok());
        }
        for format in [Format::Tiff, Format::Bmp] {
            let bytes = encode(&pixels(false), format, 90, None, Some(&source)).unwrap();
            assert!(image::load_from_memory(&bytes).is_ok());
            assert!(!bytes.windows(4).any(|w| w == b"Exif"));
        }
    }
}
