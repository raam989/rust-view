//! Photo metadata for the info panel: file facts, EXIF (camera, exposure, dates, GPS) and
//! IPTC. Pure functions on bytes (plus `read` for a path), so they are easy to test.

pub mod dates;
pub mod iptc;
pub mod iptc_write;
pub mod xmp;

use std::io::{Cursor, Read};
use std::path::Path;

use exif::{In, Reader, Tag, Value};

/// How much of a JPEG is read: the metadata sits before the image data.
const JPEG_PREFIX: u64 = 4 * 1024 * 1024;
/// Other files are read up to this size (for the size and EXIF in them).
const FILE_LIMIT: u64 = 64 * 1024 * 1024;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct FileFacts {
    pub name: String,
    pub folder: String,
    pub size: u64,
    /// Modification time, Unix seconds.
    pub modified: Option<i64>,
    pub format: String,
    pub pixels: Option<[u32; 2]>,
    /// Name of the embedded colour profile ("sRGB IEC61966-2.1").
    pub profile: Option<String>,
    /// Bits per channel.
    pub bit_depth: Option<u8>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Camera {
    pub make: Option<String>,
    pub model: Option<String>,
    pub lens: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Exposure {
    /// Seconds, as numerator and denominator.
    pub time: Option<(u32, u32)>,
    pub f_number: Option<f64>,
    pub iso: Option<u32>,
    pub focal_length: Option<f64>,
    pub focal_35: Option<u32>,
    /// The EXIF flash code (bit 0: fired).
    pub flash: Option<u16>,
    pub bias: Option<f64>,
    /// The EXIF metering mode code.
    pub metering: Option<u16>,
}

/// A date value as written in the file, with its time zone offset ("+02:00") if there is one.
#[derive(Debug, Clone, PartialEq)]
pub struct DateValue {
    /// "YYYY-MM-DD HH:MM:SS" (the file's "YYYY:MM:DD HH:MM:SS" made readable).
    pub text: String,
    pub offset: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Dates {
    pub original: Option<DateValue>,
    pub digitized: Option<DateValue>,
    pub modified: Option<DateValue>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Gps {
    /// Degrees, south and west negative.
    pub lat: f64,
    pub lon: f64,
    /// Metres above sea level (negative: below).
    pub altitude: Option<f64>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct IptcInfo {
    pub title: Option<String>,
    pub caption: Option<String>,
    pub keywords: Vec<String>,
    pub byline: Option<String>,
    pub copyright: Option<String>,
}

/// Everything the info panel shows.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Info {
    pub file: FileFacts,
    pub camera: Camera,
    pub exposure: Exposure,
    pub dates: Dates,
    pub gps: Option<Gps>,
    pub iptc: IptcInfo,
}

impl Camera {
    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        *self == Camera::default()
    }
}

impl Dates {
    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        *self == Dates::default()
    }
}

impl IptcInfo {
    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        *self == IptcInfo::default()
    }
}

/// The bytes needed for the metadata: the start of a JPEG, other files up to a limit.
fn load_bytes(path: &Path) -> Option<Vec<u8>> {
    let mut head = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(JPEG_PREFIX)
        .read_to_end(&mut head)
        .ok()?;
    if head.starts_with(&[0xFF, 0xD8]) {
        return Some(head);
    }
    let mut all = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(FILE_LIMIT)
        .read_to_end(&mut all)
        .ok()?;
    Some(all)
}

/// The EXIF date values of a file (JPEG, TIFF) as written in it. None: no EXIF dates.
pub fn read_dates(path: &Path) -> Option<Vec<(dates::Field, String)>> {
    dates::read(&load_bytes(path)?)
        .ok()
        .filter(|d| !d.is_empty())
}

/// Reads the info of the file at `path`. Never fails: what cannot be read is left empty.
pub fn read(path: &Path) -> Info {
    let meta = std::fs::metadata(path).ok();
    let mut info = Info::default();
    info.file.name = crate::files::name_of(path);
    info.file.folder = path
        .parent()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    info.file.size = meta.as_ref().map_or(0, |m| m.len());
    info.file.modified = meta
        .as_ref()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64);
    if crate::media::is_playable(path) {
        info.file.format = path
            .extension()
            .map(|e| e.to_string_lossy().to_uppercase())
            .unwrap_or_default();
        return info;
    }
    let Some(bytes) = load_bytes(path) else {
        return info;
    };
    fill(&mut info, &bytes, path);
    info
}

/// The content part of `read`: everything that comes from the bytes of the file.
pub fn fill(info: &mut Info, bytes: &[u8], path: &Path) {
    info.file.format = format_name(bytes, path);
    let jpeg = bytes.starts_with(&[0xFF, 0xD8]);
    if jpeg {
        if let Some((w, h, depth)) = jpeg_frame(bytes) {
            info.file.pixels = Some([w, h]);
            info.file.bit_depth = Some(depth);
        }
        info.file.profile = jpeg_profile(bytes);
        if let Some(iptc) = iptc::Iptc::parse(bytes) {
            info.iptc = IptcInfo {
                title: iptc.text(iptc::TITLE),
                caption: iptc.text(iptc::CAPTION),
                keywords: iptc.texts(iptc::KEYWORDS),
                byline: iptc.text(iptc::BYLINE),
                copyright: iptc.text(iptc::COPYRIGHT),
            };
        }
    } else {
        if let Ok(reader) = image::ImageReader::new(Cursor::new(bytes)).with_guessed_format()
            && let Ok((w, h)) = reader.into_dimensions()
        {
            info.file.pixels = Some([w, h]);
        }
        if bytes.starts_with(b"\x89PNG") && bytes.len() > 24 {
            info.file.bit_depth = Some(bytes[24]);
        }
    }
    if let Ok(exif) = Reader::new().read_from_container(&mut Cursor::new(bytes)) {
        fill_exif(info, &exif);
    }
}

/// "JPEG", "PNG"... from the first bytes, else from the extension.
fn format_name(bytes: &[u8], path: &Path) -> String {
    let by_magic = if bytes.starts_with(&[0xFF, 0xD8]) {
        Some("JPEG")
    } else if bytes.starts_with(b"\x89PNG") {
        Some("PNG")
    } else if bytes.starts_with(b"GIF8") {
        Some("GIF")
    } else if bytes.len() > 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("WebP")
    } else if bytes.starts_with(b"II*\0") || bytes.starts_with(b"MM\0*") {
        Some("TIFF")
    } else if bytes.starts_with(b"BM") {
        Some("BMP")
    } else if bytes.len() > 12 && &bytes[4..8] == b"ftyp" {
        Some(if &bytes[8..12] == b"avif" {
            "AVIF"
        } else {
            "HEIC"
        })
    } else {
        None
    };
    by_magic.map(str::to_owned).unwrap_or_else(|| {
        path.extension()
            .map(|e| e.to_string_lossy().to_uppercase())
            .unwrap_or_default()
    })
}

/// Width, height and bits per channel from the JPEG's frame header (SOFn).
fn jpeg_frame(bytes: &[u8]) -> Option<(u32, u32, u8)> {
    crate::files::lossless::segments(bytes)
        .into_iter()
        .find_map(|(m, seg)| {
            let sof = (0xC0..=0xCF).contains(&m) && !matches!(m, 0xC4 | 0xC8 | 0xCC);
            (sof && seg.len() >= 9).then(|| {
                let h = u32::from(u16::from_be_bytes([seg[5], seg[6]]));
                let w = u32::from(u16::from_be_bytes([seg[7], seg[8]]));
                (w, h, seg[4])
            })
        })
}

/// The description of the embedded ICC profile (APP2 "ICC_PROFILE", all chunks joined).
fn jpeg_profile(bytes: &[u8]) -> Option<String> {
    let mut chunks: Vec<(u8, &[u8])> = Vec::new();
    for (m, seg) in crate::files::lossless::segments(bytes) {
        if m == 0xE2 && seg.len() > 18 && &seg[4..16] == b"ICC_PROFILE\0" {
            chunks.push((seg[16], &seg[18..]));
        }
    }
    chunks.sort_by_key(|(n, _)| *n);
    let profile: Vec<u8> = chunks
        .into_iter()
        .flat_map(|(_, d)| d.iter().copied())
        .collect();
    icc_description(&profile)
}

/// The text of the `desc` tag of an ICC profile (v2 ASCII or v4 multi-localized).
pub fn icc_description(p: &[u8]) -> Option<String> {
    let u32_at = |at: usize| -> Option<usize> {
        Some(u32::from_be_bytes(p.get(at..at + 4)?.try_into().ok()?) as usize)
    };
    let count = u32_at(128)?.min(200);
    for i in 0..count {
        let e = 132 + i * 12;
        if p.get(e..e + 4)? != b"desc" {
            continue;
        }
        let (off, size) = (u32_at(e + 4)?, u32_at(e + 8)?);
        let tag = p.get(off..off.checked_add(size)?)?;
        let text = match tag.get(..4)? {
            b"desc" => {
                let n = u32_at(off + 8)?;
                String::from_utf8_lossy(tag.get(12..12 + n)?).into_owned()
            }
            b"mluc" => {
                // First record: length, offset, then UTF-16BE text.
                let (len, start) = (u32_at(off + 20)?, u32_at(off + 24)?);
                let raw = tag.get(start..start + len)?;
                let units: Vec<u16> = raw
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|c| u16::from_be_bytes(*c))
                    .collect();
                String::from_utf16_lossy(&units)
            }
            _ => return None,
        };
        let text = text.trim_matches(['\0', ' ']).to_owned();
        return (!text.is_empty()).then_some(text);
    }
    None
}

fn ascii(exif: &exif::Exif, tag: Tag) -> Option<String> {
    let field = exif.get_field(tag, In::PRIMARY)?;
    let Value::Ascii(v) = &field.value else {
        return None;
    };
    let text = String::from_utf8_lossy(v.first()?)
        .trim_matches(['\0', ' '])
        .to_owned();
    (!text.is_empty()).then_some(text)
}

fn float(exif: &exif::Exif, tag: Tag) -> Option<f64> {
    match &exif.get_field(tag, In::PRIMARY)?.value {
        Value::Rational(v) => v.first().filter(|r| r.denom != 0).map(|r| r.to_f64()),
        Value::SRational(v) => v.first().filter(|r| r.denom != 0).map(|r| r.to_f64()),
        _ => None,
    }
}

fn uint(exif: &exif::Exif, tag: Tag) -> Option<u32> {
    exif.get_field(tag, In::PRIMARY)?.value.get_uint(0)
}

fn date(exif: &exif::Exif, tag: Tag, offset: Tag) -> Option<DateValue> {
    let raw = ascii(exif, tag)?;
    // "2024:05:01 12:30:15" -> "2024-05-01 12:30:15"; anything else is shown as it is.
    let text = match dates::Civil::parse_exif(&raw) {
        Some(c) => c.to_display(),
        None => raw,
    };
    Some(DateValue {
        text,
        offset: ascii(exif, offset),
    })
}

fn fill_exif(info: &mut Info, exif: &exif::Exif) {
    info.camera = Camera {
        make: ascii(exif, Tag::Make),
        model: ascii(exif, Tag::Model),
        lens: ascii(exif, Tag::LensModel),
    };
    info.exposure = Exposure {
        time: exif
            .get_field(Tag::ExposureTime, In::PRIMARY)
            .and_then(|f| match &f.value {
                Value::Rational(v) => v.first().filter(|r| r.denom != 0 && r.num != 0),
                _ => None,
            })
            .map(|r| (r.num, r.denom)),
        f_number: float(exif, Tag::FNumber),
        iso: uint(exif, Tag::PhotographicSensitivity),
        focal_length: float(exif, Tag::FocalLength),
        focal_35: uint(exif, Tag::FocalLengthIn35mmFilm).filter(|&v| v > 0),
        flash: uint(exif, Tag::Flash).map(|v| v as u16),
        bias: float(exif, Tag::ExposureBiasValue),
        metering: uint(exif, Tag::MeteringMode).map(|v| v as u16),
    };
    info.dates = Dates {
        original: date(exif, Tag::DateTimeOriginal, Tag::OffsetTimeOriginal),
        digitized: date(exif, Tag::DateTimeDigitized, Tag::OffsetTimeDigitized),
        modified: date(exif, Tag::DateTime, Tag::OffsetTime),
    };
    info.gps = gps(exif);
}

/// Degrees from three rationals (degrees, minutes, seconds).
fn dms(exif: &exif::Exif, tag: Tag) -> Option<f64> {
    let Value::Rational(v) = &exif.get_field(tag, In::PRIMARY)?.value else {
        return None;
    };
    if v.len() < 3 || v.iter().any(|r| r.denom == 0) {
        return None;
    }
    Some(v[0].to_f64() + v[1].to_f64() / 60.0 + v[2].to_f64() / 3600.0)
}

fn gps(exif: &exif::Exif) -> Option<Gps> {
    let mut lat = dms(exif, Tag::GPSLatitude)?;
    let mut lon = dms(exif, Tag::GPSLongitude)?;
    if ascii(exif, Tag::GPSLatitudeRef).is_some_and(|r| r.starts_with(['S', 's'])) {
        lat = -lat;
    }
    if ascii(exif, Tag::GPSLongitudeRef).is_some_and(|r| r.starts_with(['W', 'w'])) {
        lon = -lon;
    }
    if !(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lon) {
        return None;
    }
    let below = uint(exif, Tag::GPSAltitudeRef) == Some(1);
    let altitude = float(exif, Tag::GPSAltitude).map(|a| if below { -a } else { a });
    Some(Gps { lat, lon, altitude })
}

// ---- Text forms (numbers use "." here; the panel swaps in the language's separator) ----

/// "1/250" or "2.5" or "30" (seconds, without the unit).
pub fn exposure_time_text(num: u32, denom: u32) -> String {
    if num == 0 || denom == 0 {
        return String::new();
    }
    if denom > num {
        // A fraction: show it as 1/x.
        let x = (f64::from(denom) / f64::from(num)).round() as u32;
        return format!("1/{x}");
    }
    let v = f64::from(num) / f64::from(denom);
    if (v - v.round()).abs() < 0.05 {
        format!("{}", v.round() as u32)
    } else {
        format!("{v:.1}")
    }
}

/// Degrees as `47°30'12.3" N` (hemisphere letters from the sign).
pub fn dms_text(value: f64, positive: char, negative: char) -> String {
    let letter = if value < 0.0 { negative } else { positive };
    let v = value.abs();
    let mut deg = v.floor();
    let rest = (v - deg) * 60.0;
    let mut min = rest.floor();
    // Round the seconds to 0.1 and carry (59.96" -> next minute).
    let mut sec = ((rest - min) * 60.0 * 10.0).round() / 10.0;
    if sec >= 60.0 {
        sec = 0.0;
        min += 1.0;
    }
    if min >= 60.0 {
        min = 0.0;
        deg += 1.0;
    }
    format!("{deg:.0}°{min:.0}'{sec:.1}\" {letter}")
}

/// The OpenStreetMap address of a position.
pub fn map_url(lat: f64, lon: f64) -> String {
    format!("https://www.openstreetmap.org/?mlat={lat:.6}&mlon={lon:.6}#map=15/{lat:.6}/{lon:.6}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::meta::dates::tests::jpeg_with_dates;

    #[test]
    fn exposure_texts() {
        assert_eq!(exposure_time_text(1, 250), "1/250");
        assert_eq!(exposure_time_text(2, 500), "1/250");
        assert_eq!(exposure_time_text(10, 4), "2.5");
        assert_eq!(exposure_time_text(30, 1), "30");
        assert_eq!(exposure_time_text(0, 1), "");
    }

    #[test]
    fn gps_formatting() {
        assert_eq!(dms_text(47.503_42, 'N', 'S'), "47°30'12.3\" N");
        assert_eq!(dms_text(-19.040_02, 'E', 'W'), "19°2'24.1\" W");
        assert_eq!(dms_text(10.999_99, 'N', 'S'), "11°0'0.0\" N");
        assert_eq!(
            map_url(47.5, -19.25),
            "https://www.openstreetmap.org/?mlat=47.500000&mlon=-19.250000#map=15/47.500000/-19.250000"
        );
    }

    /// A big-endian TIFF block with make, f-number, GPS (S / W, below sea level).
    fn exif_segment() -> Vec<u8> {
        // Layout (all offsets from the TIFF start):
        //  0: header, IFD0 at 8: Make (ascii 6 at 0x80), ExifIFD ptr (0x30), GPS ptr (0x50)
        let mut t = vec![0u8; 0x200];
        t[..8].copy_from_slice(b"MM\0*\0\0\0\x08");
        let put16 =
            |t: &mut Vec<u8>, at: usize, v: u16| t[at..at + 2].copy_from_slice(&v.to_be_bytes());
        let put32 =
            |t: &mut Vec<u8>, at: usize, v: u32| t[at..at + 4].copy_from_slice(&v.to_be_bytes());
        let entry = |t: &mut Vec<u8>, at: usize, tag: u16, typ: u16, count: u32, val: u32| {
            t[at..at + 2].copy_from_slice(&tag.to_be_bytes());
            t[at + 2..at + 4].copy_from_slice(&typ.to_be_bytes());
            t[at + 4..at + 8].copy_from_slice(&count.to_be_bytes());
            t[at + 8..at + 12].copy_from_slice(&val.to_be_bytes());
        };
        // IFD0 at 8: 3 entries
        put16(&mut t, 8, 3);
        entry(&mut t, 10, 0x010F, 2, 6, 0x1C0); // Make "Canon\0"
        entry(&mut t, 22, 0x8769, 4, 1, 0x40);
        entry(&mut t, 34, 0x8825, 4, 1, 0x60);
        t[0x1C0..0x1C6].copy_from_slice(b"Canon\0");
        // Exif IFD at 0x40: FNumber 28/10, ISO 400 (SHORT, stored in the first 2 bytes)
        put16(&mut t, 0x40, 2);
        entry(&mut t, 0x42, 0x829D, 5, 1, 0x100);
        put32(&mut t, 0x100, 28);
        put32(&mut t, 0x104, 10);
        entry(&mut t, 0x4E, 0x8827, 3, 1, 400 << 16);
        // GPS IFD at 0x60: LatRef S, Lat, LonRef W, Lon, AltRef 1, Alt
        put16(&mut t, 0x60, 6);
        let g = |t: &mut Vec<u8>, i: usize, tag: u16, typ: u16, count: u32, val: [u8; 4]| {
            let at = 0x62 + i * 12;
            t[at..at + 2].copy_from_slice(&tag.to_be_bytes());
            t[at + 2..at + 4].copy_from_slice(&typ.to_be_bytes());
            t[at + 4..at + 8].copy_from_slice(&count.to_be_bytes());
            t[at + 8..at + 12].copy_from_slice(&val);
        };
        g(&mut t, 0, 1, 2, 2, *b"S\0\0\0");
        g(&mut t, 1, 2, 5, 3, 0x120u32.to_be_bytes());
        g(&mut t, 2, 3, 2, 2, *b"W\0\0\0");
        g(&mut t, 3, 4, 5, 3, 0x140u32.to_be_bytes());
        g(&mut t, 4, 5, 1, 1, [1, 0, 0, 0]);
        g(&mut t, 5, 6, 5, 1, 0x160u32.to_be_bytes());
        for (at, vals) in [
            (0x120, [33u32, 1, 51, 1, 0, 1]),
            (0x140, [70, 1, 30, 1, 0, 1]),
        ] {
            for (i, v) in vals.iter().enumerate() {
                put32(&mut t, at + i * 4, *v);
            }
        }
        put32(&mut t, 0x160, 120);
        put32(&mut t, 0x164, 1);
        let mut seg = vec![0xFF, 0xE1];
        seg.extend_from_slice(&((2 + 6 + t.len()) as u16).to_be_bytes());
        seg.extend_from_slice(b"Exif\0\0");
        seg.extend_from_slice(&t);
        seg
    }

    #[test]
    fn info_from_a_generated_jpeg() {
        // Dates come from the helper's segment; camera, exposure and GPS from `exif_segment`
        // (a second file, since both are APP1).
        let dated = jpeg_with_dates(
            true,
            Some("2020:01:01 00:00:00"),
            Some("2024:05:01 12:30:15"),
            None,
        );
        let mut info = Info::default();
        fill(&mut info, &dated, Path::new("x.jpg"));
        assert_eq!(info.file.format, "JPEG");
        assert_eq!(info.file.pixels, Some([16, 16]));
        assert_eq!(info.file.bit_depth, Some(8));
        assert_eq!(
            info.dates.original.as_ref().unwrap().text,
            "2024-05-01 12:30:15"
        );
        assert!(info.dates.digitized.is_none());
        assert!(info.camera.is_empty());
        assert!(info.gps.is_none());

        let plain = crate::files::lossless::tests::quadrants(16, 16, None);
        let mut jpeg = plain[..2].to_vec();
        jpeg.extend_from_slice(&exif_segment());
        jpeg.extend_from_slice(&plain[2..]);
        let mut info = Info::default();
        fill(&mut info, &jpeg, Path::new("y.jpg"));
        assert_eq!(info.camera.make.as_deref(), Some("Canon"));
        assert_eq!(info.exposure.f_number, Some(2.8));
        assert_eq!(info.exposure.iso, Some(400));
        let gps = info.gps.unwrap();
        assert!((gps.lat + 33.85).abs() < 1e-9);
        assert!((gps.lon + 70.5).abs() < 1e-9);
        assert_eq!(gps.altitude, Some(-120.0));
        assert!(info.dates.is_empty());
    }

    #[test]
    fn iptc_in_the_info() {
        use crate::meta::iptc::tests::jpeg_with_iptc;
        let base = crate::files::lossless::tests::quadrants(16, 16, None);
        let jpeg = jpeg_with_iptc(
            &base,
            vec![
                iptc::Dataset {
                    record: 2,
                    number: iptc::TITLE,
                    data: b"Title".to_vec(),
                },
                iptc::Dataset {
                    record: 2,
                    number: iptc::KEYWORDS,
                    data: b"a".to_vec(),
                },
                iptc::Dataset {
                    record: 2,
                    number: iptc::KEYWORDS,
                    data: b"b".to_vec(),
                },
            ],
        );
        let mut info = Info::default();
        fill(&mut info, &jpeg, Path::new("z.jpg"));
        assert_eq!(info.iptc.title.as_deref(), Some("Title"));
        assert_eq!(info.iptc.keywords, ["a", "b"]);
        assert!(!info.iptc.is_empty());
        let mut none = Info::default();
        fill(&mut none, &base, Path::new("z.jpg"));
        assert!(none.iptc.is_empty());
    }

    #[test]
    fn icc_names() {
        // A v2 profile with one 'desc' tag.
        let mut p = vec![0u8; 128];
        p.extend_from_slice(&1u32.to_be_bytes());
        p.extend_from_slice(b"desc");
        p.extend_from_slice(&144u32.to_be_bytes());
        p.extend_from_slice(&20u32.to_be_bytes());
        p.extend_from_slice(b"desc\0\0\0\0");
        p.extend_from_slice(&6u32.to_be_bytes());
        p.extend_from_slice(b"sRGB\0\0\0\0");
        assert_eq!(icc_description(&p).as_deref(), Some("sRGB"));
        assert_eq!(icc_description(&[0; 10]), None);
    }
}
