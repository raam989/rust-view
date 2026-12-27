//! Decoder tests on the generated images in `kepek/` of the test material (`crate::test_data`)
//! (create them with `python3 scripts/make_test_images.py`).

use std::path::PathBuf;

use super::*;

fn test_image(rel: &str) -> PathBuf {
    let path = crate::test_data().join("kepek").join(rel);
    assert!(
        path.exists(),
        "missing {path:?}: run python3 scripts/make_test_images.py"
    );
    path
}

/// An image made by macOS sips (HEIC, AVIF, EXR, colour profiles). Some machines cannot make
/// every kind (a CI virtual machine has no AVIF encoder): there the test skips it. Locally
/// a missing file is still an error.
fn system_image(rel: &str) -> Option<PathBuf> {
    let path = crate::test_data().join("kepek").join(rel);
    if !path.exists() && std::env::var_os("CI").is_some() {
        eprintln!("{rel} could not be made on this machine: skipped");
        return None;
    }
    Some(test_image(rel))
}

/// Brightness of the upright image at display coordinates (x, y), sampled through `source_uv`.
fn upright_luma(img: &DecodedImage, x: f32, y: f32) -> u8 {
    let [dw, dh] = img
        .orientation
        .display_size([img.image.width(), img.image.height()]);
    let (u, v) = img
        .orientation
        .source_uv((x + 0.5) / dw as f32, (y + 0.5) / dh as f32);
    let sx = ((u * img.image.width() as f32) as usize).min(img.image.width() - 1);
    let sy = ((v * img.image.height() as f32) as usize).min(img.image.height() - 1);
    let p = img.image.pixels()[sy * img.image.width() + sx];
    ((p.r() as u16 + p.g() as u16 + p.b() as u16) / 3) as u8
}

#[test]
fn exif_orientation_shows_upright_f_for_all_eight_values() {
    for n in 1..=8 {
        let img = decode(
            &test_image(&format!("exif-forgatas/orientacio-{n}.jpg")),
            None,
        )
        .unwrap();
        assert_eq!(
            img.orientation,
            Orientation::from_exif(n),
            "orientation {n}"
        );
        let [w, h] = img
            .orientation
            .display_size([img.image.width(), img.image.height()]);
        assert_eq!([w, h], [600, 400], "display size for orientation {n}");
        // The "F": vertical bar at x 200-260, top bar y 60-120 up to x 420, middle bar y 170-230 up to x 360.
        assert!(
            upright_luma(&img, 230.0, 300.0) < 80,
            "vertical bar dark, orientation {n}"
        );
        assert!(
            upright_luma(&img, 400.0, 90.0) < 80,
            "top bar dark, orientation {n}"
        );
        assert!(
            upright_luma(&img, 340.0, 200.0) < 80,
            "middle bar dark, orientation {n}"
        );
        assert!(
            upright_luma(&img, 400.0, 300.0) > 200,
            "bottom right light, orientation {n}"
        );
        assert!(
            upright_luma(&img, 100.0, 90.0) > 200,
            "left of the bar light, orientation {n}"
        );
    }
}

#[test]
fn all_first_round_formats_decode() {
    for name in [
        "kep.jpg",
        "kep-progressive.jpg",
        "kep.png",
        "kep.gif",
        "kep.bmp",
        "kep.webp",
        "kep-lossless.webp",
        "kep.tiff",
        "kep.ico",
        "kep-szurke.png",
        "kep-szurke.jpg",
        "kep-cmyk.jpg",
    ] {
        let img = decode(&test_image(&format!("formatumok/{name}")), None)
            .unwrap_or_else(|e| panic!("{name}: {e:?}"));
        assert!(img.image.width() > 0 && img.image.height() > 0, "{name}");
    }
}

#[test]
fn cmyk_jpeg_is_not_inverted() {
    // The CMYK file is made from the same picture as kep.jpg: average brightness must be close.
    let avg = |img: &DecodedImage| {
        img.image
            .pixels()
            .iter()
            .map(|p| (p.r() as u64 + p.g() as u64 + p.b() as u64) / 3)
            .sum::<u64>()
            / img.image.pixels().len() as u64
    };
    let rgb = decode(&test_image("formatumok/kep.jpg"), None).unwrap();
    let cmyk = decode(&test_image("formatumok/kep-cmyk.jpg"), None).unwrap();
    let (a, b) = (avg(&rgb) as i64, avg(&cmyk) as i64);
    assert!((a - b).abs() < 25, "rgb avg {a}, cmyk avg {b}");
}

#[test]
fn broken_files_give_error_codes_not_panics() {
    for name in ["ures.jpg", "csonka.jpg", "csak-fejlec.png", "szoveg.jpg"] {
        let result = decode(&test_image(&format!("hibas/{name}")), None);
        assert!(result.is_err(), "{name} should fail");
    }
    assert_eq!(
        decode(&test_image("hibas/szoveg.jpg"), None)
            .err()
            .unwrap()
            .code(),
        "ERR_UNSUPPORTED_FORMAT"
    );
    assert_eq!(
        decode(&PathBuf::from("/nonexistent/x.jpg"), None)
            .err()
            .unwrap()
            .code(),
        "ERR_FILE_NOT_FOUND"
    );
}

#[test]
fn wrong_extension_still_opens() {
    let img = decode(&test_image("hibas/rossz-kiterjesztes.png"), None).unwrap();
    assert_eq!(img.format, "JPEG");
}

#[test]
fn unicode_file_names_open() {
    let dir = test_image("unicode-nevek");
    let mut count = 0;
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        decode(&path, None).unwrap_or_else(|e| panic!("{path:?}: {e:?}"));
        count += 1;
    }
    assert_eq!(count, 5);
}

#[test]
fn reduced_jpeg_decoding_covers_the_screen() {
    use turbojpeg::ScalingFactor as S;
    // 6000x4000 on a 2560x1440 screen: fit = 0.36 -> 1/2 is the smallest that covers it.
    assert_eq!(
        jpeg::choose_scale(6000, 4000, Some([2560, 1440])),
        S::ONE_HALF
    );
    // On a 1280x800 screen 1/4 (1500x1000) is enough.
    assert_eq!(
        jpeg::choose_scale(6000, 4000, Some([1280, 800])),
        S::ONE_QUARTER
    );
    // Small image: full size.
    assert_eq!(jpeg::choose_scale(1200, 800, Some([2560, 1440])), S::ONE);
    assert_eq!(jpeg::choose_scale(6000, 4000, None), S::ONE);

    let img = decode(&test_image("foto/foto-6000x4000.jpg"), Some([2560, 1440])).unwrap();
    assert_eq!([img.image.width(), img.image.height()], [3000, 2000]);
    assert_eq!(img.original_size, [6000, 4000]);
}

#[test]
fn animated_gif_webp_apng_give_every_frame() {
    for name in ["anim.gif", "anim.webp", "anim.png"] {
        let img = decode(&test_image(&format!("animalt/{name}")), None).unwrap();
        let bytes = img
            .animation_source
            .unwrap_or_else(|| panic!("{name}: not detected as animated"));
        let frames = animation::decode_frames(&bytes, 64 * 1024 * 1024)
            .unwrap()
            .frames;
        assert!(frames.len() > 1, "{name}: {} frames", frames.len());
        assert!(
            frames
                .iter()
                .all(|f| f.image.resolution() == img.image.resolution())
        );
        assert!(frames.iter().all(|f| f.delay_ms > 0));
    }
}

#[test]
fn still_png_and_jpeg_are_not_animated() {
    for name in ["atlatszo/alfa.png", "exif-forgatas/orientacio-1.jpg"] {
        let img = decode(&test_image(name), None).unwrap();
        assert!(img.animation_source.is_none(), "{name}");
    }
}

fn average_brightness(img: &DecodedImage) -> i64 {
    let px = img.image.pixels();
    (px.iter()
        .map(|p| (p.r() as u64 + p.g() as u64 + p.b() as u64) / 3)
        .sum::<u64>()
        / px.len() as u64) as i64
}

#[test]
fn second_round_formats_decode_with_the_right_name_and_size() {
    for (name, format) in [
        ("kep.tga", "TGA"),
        ("kep.ppm", "PNM"),
        ("kep.pgm", "PNM"),
        ("kep.qoi", "QOI"),
        ("kep.dds", "DDS"),
        ("kep.hdr", "HDR"),
        ("kep.exr", "EXR"),
    ] {
        let Some(path) = system_image(&format!("formatumok/{name}")) else {
            continue;
        };
        let img = decode(&path, None).unwrap_or_else(|e| panic!("{name}: {e:?}"));
        assert_eq!(img.format, format, "{name}");
        assert_eq!(img.original_size, [1200, 800], "{name}");
    }
}

#[test]
fn hdr_and_exr_are_not_too_dark() {
    // Linear float pixels must be encoded to sRGB: same brightness as the PNG source.
    let png = average_brightness(&decode(&test_image("formatumok/kep.png"), None).unwrap());
    for name in ["kep.hdr", "kep.exr"] {
        let Some(path) = system_image(&format!("formatumok/{name}")) else {
            continue;
        };
        let img = decode(&path, None).unwrap();
        let avg = average_brightness(&img);
        assert!((avg - png).abs() < 8, "{name}: avg {avg}, png {png}");
    }
}

#[test]
fn svg_is_drawn_at_screen_size_and_sharper_on_request() {
    let path = test_image("formatumok/kep.svg");
    let small = decode(&path, Some([200, 200])).unwrap();
    assert_eq!(small.format, "SVG");
    assert_eq!(small.original_size, [400, 300]);
    assert_eq!(small.image.width(), 200);
    assert!(small.refinable);
    let full = decode(&path, None).unwrap();
    assert_eq!(full.image.width(), 8192);
    assert!(!full.refinable);
    // Something was drawn (not fully transparent).
    assert!(small.image.pixels().iter().any(|p| p.a() > 0));
}

#[test]
fn svgz_text_svg_and_tiny_svg_open() {
    for name in ["kep.svgz", "kep-szoveg.svg", "ikon-24.svg"] {
        let img = decode(
            &test_image(&format!("formatumok/{name}")),
            Some([1920, 1080]),
        )
        .unwrap_or_else(|e| panic!("{name}: {e:?}"));
        assert_eq!(img.format, "SVG", "{name}");
    }
    // The text SVG has red letters on a light background: some red pixels exist.
    let text = decode(&test_image("formatumok/kep-szoveg.svg"), None).unwrap();
    assert!(
        text.image
            .pixels()
            .iter()
            .any(|p| p.r() > 150 && p.g() < 90),
        "text not drawn (fonts?)"
    );
}

/// Average absolute difference per channel between two same-size images.
#[cfg(target_os = "macos")]
fn mean_difference(a: &DecodedImage, b: &DecodedImage) -> f64 {
    assert_eq!(a.image.resolution(), b.image.resolution());
    let sum: u64 = a
        .image
        .pixels()
        .iter()
        .zip(b.image.pixels())
        .map(|(p, q)| {
            p.r().abs_diff(q.r()) as u64
                + p.g().abs_diff(q.g()) as u64
                + p.b().abs_diff(q.b()) as u64
        })
        .sum();
    sum as f64 / (a.image.pixels().len() * 3) as f64
}

#[cfg(target_os = "macos")]
#[test]
fn heic_and_avif_open_through_image_io() {
    let png = decode(&test_image("formatumok/kep.png"), None).unwrap();
    for (name, format) in [("kep.heic", "HEIC"), ("kep.avif", "AVIF")] {
        let Some(path) = system_image(&format!("heic/{name}")) else {
            continue;
        };
        let img = decode(&path, None).unwrap_or_else(|e| panic!("{name}: {e:?}"));
        assert_eq!(img.format, format);
        assert_eq!(img.original_size, [1200, 800]);
        assert!(!img.refinable);
        let diff = mean_difference(&img, &png);
        assert!(diff < 5.5, "{name}: differs from the PNG by {diff:.1}");
    }
}

#[cfg(target_os = "macos")]
#[test]
fn heic_is_reduced_to_the_screen_and_refinable() {
    let Some(path) = system_image("heic/kep.heic") else {
        return;
    };
    let img = decode(&path, Some([600, 600])).unwrap();
    assert_eq!(img.image.width(), 600);
    assert_eq!(img.original_size, [1200, 800]);
    assert!(img.refinable);
}

#[cfg(target_os = "macos")]
#[test]
fn rotated_heic_is_upright_like_the_jpeg() {
    let Some(path) = system_image("heic/orientacio-6.heic") else {
        return;
    };
    let heic = decode(&path, None).unwrap();
    let jpeg = decode(&test_image("exif-forgatas/orientacio-6.jpg"), None).unwrap();
    assert_eq!(
        heic.orientation.display_size(heic.original_size),
        jpeg.orientation.display_size(jpeg.original_size)
    );
    for (x, y) in [(50.0, 50.0), (230.0, 200.0), (300.0, 100.0), (100.0, 350.0)] {
        let (a, b) = (
            upright_luma(&heic, x, y) as i32,
            upright_luma(&jpeg, x, y) as i32,
        );
        assert!((a - b).abs() < 40, "at ({x}, {y}): heic {a}, jpeg {b}");
    }
}

#[cfg(target_os = "macos")]
#[test]
fn display_p3_heic_is_converted_to_srgb() {
    // The P3 file holds the same picture as kep.png; after conversion the colors must match.
    // (Measured: 3.8 converted, about 9 without conversion; plain HEIC compression alone: 3.5.)
    let png = decode(&test_image("formatumok/kep.png"), None).unwrap();
    let Some(path) = system_image("heic/kep-p3.heic") else {
        return;
    };
    let p3 = decode(&path, None).unwrap();
    let diff = mean_difference(&p3, &png);
    assert!(diff < 5.5, "P3 HEIC differs from the PNG by {diff:.1}");
}

/// Average absolute difference per channel between the decoded image and raw RGB8 pixels.
fn mean_difference_raw(a: &DecodedImage, raw: &image::RgbImage) -> f64 {
    let sum: u64 = a
        .image
        .pixels()
        .iter()
        .zip(raw.pixels())
        .map(|(p, q)| {
            p.r().abs_diff(q[0]) as u64 + p.g().abs_diff(q[1]) as u64 + p.b().abs_diff(q[2]) as u64
        })
        .sum();
    sum as f64 / (raw.len()) as f64
}

/// The file's own RGB numbers, without color management.
fn raw_rgb(rel: &str) -> image::RgbImage {
    let path = test_image(rel);
    if rel.ends_with(".jpg") {
        let bytes = std::fs::read(&path).unwrap();
        let img = turbojpeg::decompress(&bytes, turbojpeg::PixelFormat::RGB).unwrap();
        image::RgbImage::from_raw(img.width as u32, img.height as u32, img.pixels).unwrap()
    } else {
        image::open(path).unwrap().into_rgb8()
    }
}

#[test]
fn embedded_profiles_are_converted_to_srgb() {
    for (name, source) in [
        ("szinprofil/p3.jpg", "formatumok/kep.jpg"),
        ("szinprofil/adobe-rgb.jpg", "formatumok/kep.jpg"),
        ("szinprofil/p3.png", "formatumok/kep.png"),
        ("szinprofil/adobe-rgb.tiff", "formatumok/kep.tiff"),
    ] {
        let Some(path) = system_image(name) else {
            continue;
        };
        let img = decode(&path, None).unwrap();
        let srgb = raw_rgb(source);
        let unconverted = raw_rgb(name);
        let converted_diff = mean_difference_raw(&img, &srgb);
        let raw_diff = mean_difference_raw(&img, &unconverted);
        let before = {
            let sum: u64 = unconverted
                .as_raw()
                .iter()
                .zip(srgb.as_raw())
                .map(|(a, b)| a.abs_diff(*b) as u64)
                .sum();
            sum as f64 / unconverted.as_raw().len() as f64
        };
        eprintln!("{name}: converted {converted_diff:.2}, unconverted {before:.2}");
        assert!(
            converted_diff < 3.0,
            "{name}: {converted_diff:.2} from the sRGB source"
        );
        assert!(
            before > 2.0 * converted_diff,
            "{name}: test image too close to sRGB"
        );
        assert!(raw_diff > 0.5, "{name}: pixels were not converted");
    }
}

#[test]
fn srgb_profile_leaves_pixels_unchanged() {
    let Some(path) = system_image("szinprofil/srgb-profillal.jpg") else {
        return;
    };
    let img = decode(&path, None).unwrap();
    let raw = raw_rgb("szinprofil/srgb-profillal.jpg");
    let diff = mean_difference_raw(&img, &raw);
    assert!(diff < 0.01, "sRGB profile changed the pixels by {diff:.2}");
}

#[test]
fn huge_jpeg_is_refused_at_full_size_but_opens_reduced() {
    let px = vec![128u8; 16 * 16 * 3];
    let image = turbojpeg::Image {
        pixels: px.as_slice(),
        width: 16,
        pitch: 16 * 3,
        height: 16,
        format: turbojpeg::PixelFormat::RGB,
    };
    let mut jpeg = turbojpeg::compress(image, 90, turbojpeg::Subsamp::Sub2x2)
        .unwrap()
        .to_vec();
    // Patch the frame header (SOF0) to claim 20000 x 20000 pixels (400 MP).
    let sof = jpeg.windows(2).position(|w| w == [0xFF, 0xC0]).unwrap();
    jpeg[sof + 5..sof + 7].copy_from_slice(&20000u16.to_be_bytes());
    jpeg[sof + 7..sof + 9].copy_from_slice(&20000u16.to_be_bytes());
    assert_eq!(
        super::jpeg::decode(&jpeg, None, None).err(),
        Some(DecodeError::TooLarge)
    );
    // Reduced to a screen it is not refused for its size (the data itself is broken here).
    assert_ne!(
        super::jpeg::decode(&jpeg, Some([2000, 1500]), None).err(),
        Some(DecodeError::TooLarge)
    );
}

/// A BMP header (no pixel data) claiming `w` x `h`, 24 bits.
fn bmp_header(w: i32, h: i32) -> Vec<u8> {
    let mut b = b"BM".to_vec();
    b.extend_from_slice(&54u32.to_le_bytes());
    b.extend_from_slice(&[0; 4]);
    b.extend_from_slice(&54u32.to_le_bytes());
    b.extend_from_slice(&40u32.to_le_bytes());
    b.extend_from_slice(&w.to_le_bytes());
    b.extend_from_slice(&h.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&24u16.to_le_bytes());
    b.extend_from_slice(&[0; 24]);
    b
}

/// A QOI header (no pixel data) claiming `w` x `h`.
fn qoi_header(w: u32, h: u32) -> Vec<u8> {
    let mut b = b"qoif".to_vec();
    b.extend_from_slice(&w.to_be_bytes());
    b.extend_from_slice(&h.to_be_bytes());
    b.extend_from_slice(&[4, 0]);
    b
}

#[test]
fn tiny_headers_claiming_huge_sizes_fail_fast_in_every_format() {
    // 20000 x 20000 is 400 MP (1.6 GB as RGBA): refused from the header alone, the file has no pixels.
    let start = Instant::now();
    for (name, bytes) in [
        ("a.bmp", bmp_header(20_000, 20_000)),
        ("a.qoi", qoi_header(20_000, 20_000)),
    ] {
        assert_eq!(
            super::generic::decode(&bytes, std::path::Path::new(name)).err(),
            Some(DecodeError::TooLarge),
            "{name}"
        );
    }
    assert!(start.elapsed().as_secs_f64() < 1.0);
}

#[test]
fn a_big_but_allowed_header_is_not_refused_for_its_size() {
    // 10000 x 10000 = 100 MP is within MAX_PIXELS: the (empty) data fails, not the size.
    let err = super::generic::decode(&bmp_header(10_000, 10_000), std::path::Path::new("a.bmp"));
    assert_ne!(err.err(), Some(DecodeError::TooLarge));
}

/// `img` encoded in memory, with an optional colour profile.
fn encoded(img: &image::DynamicImage, icc: Option<Vec<u8>>, tiff: bool) -> Vec<u8> {
    use image::ImageEncoder;
    let mut out = std::io::Cursor::new(Vec::new());
    let (w, h, color) = (img.width(), img.height(), img.color().into());
    if tiff {
        let mut encoder = image::codecs::tiff::TiffEncoder::new(&mut out);
        if let Some(icc) = icc {
            encoder.set_icc_profile(icc).unwrap();
        }
        encoder.write_image(img.as_bytes(), w, h, color).unwrap();
    } else {
        let mut encoder = image::codecs::png::PngEncoder::new(&mut out);
        if let Some(icc) = icc {
            encoder.set_icc_profile(icc).unwrap();
        }
        encoder.write_image(img.as_bytes(), w, h, color).unwrap();
    }
    out.into_inner()
}

/// The same content through the file route.
fn decode_as_file(bytes: &[u8], name: &str) -> DecodedImage {
    let path = std::env::temp_dir().join(format!("rv-bytes-{}-{name}", std::process::id()));
    std::fs::write(&path, bytes).unwrap();
    let decoded = decode(&path, None);
    std::fs::remove_file(&path).unwrap();
    decoded.unwrap()
}

#[test]
fn p3_png_and_tiff_bytes_are_converted_like_files() {
    use image::ImageDecoder;
    let Some(path) = system_image("szinprofil/p3.png") else {
        return;
    };
    let png = std::fs::read(&path).unwrap();
    let mut decoder =
        image::codecs::png::PngDecoder::new(std::io::Cursor::new(png.as_slice())).unwrap();
    let icc = decoder
        .icc_profile()
        .unwrap()
        .expect("p3.png has a profile");
    let raw = image::DynamicImage::ImageRgb8(raw_rgb("szinprofil/p3.png"));
    let tiff = encoded(&raw, Some(icc), true);
    let srgb = raw_rgb("formatumok/kep.png");
    for (bytes, name, format) in [(png, "p3.png", "PNG"), (tiff, "p3.tiff", "TIFF")] {
        let from_file = decode_as_file(&bytes, name);
        let pasted = decode_bytes(bytes, None).unwrap();
        assert_eq!(pasted.format, format);
        assert_eq!(pasted.image.pixels(), from_file.image.pixels(), "{name}");
        assert!(mean_difference_raw(&pasted, &srgb) < 3.0, "{name}");
        assert!(
            mean_difference_raw(&pasted, raw.as_rgb8().unwrap()) > 0.5,
            "{name}"
        );
    }
}

#[test]
fn bytes_keep_alpha_and_report_high_depth() {
    let rgba = image::RgbaImage::from_pixel(4, 3, image::Rgba([200, 100, 0, 128]));
    let rgba = image::DynamicImage::ImageRgba8(rgba);
    for tiff in [false, true] {
        let img = decode_bytes(encoded(&rgba, None, tiff), None).unwrap();
        assert!(img.has_alpha && !img.high_depth);
        assert_eq!(img.original_size, [4, 3]);
        assert_eq!(img.image.pixels()[0].a(), 128);
    }
    let deep = image::DynamicImage::ImageRgb16(image::ImageBuffer::from_pixel(
        4,
        3,
        image::Rgb([40_000, 20_000, 0]),
    ));
    let img = decode_bytes(encoded(&deep, None, false), None).unwrap();
    assert!(img.high_depth && !img.has_alpha);
}

#[test]
fn bad_bytes_give_errors_not_panics() {
    let code = |bytes: Vec<u8>| decode_bytes(bytes, None).err().map(|e| e.code());
    assert_eq!(code(Vec::new()), Some("ERR_CORRUPT_IMAGE"));
    assert_eq!(
        code(b"no picture here".to_vec()),
        Some("ERR_UNSUPPORTED_FORMAT")
    );
    assert_eq!(
        code(qoi_header(20_000, 20_000)),
        Some("ERR_IMAGE_TOO_LARGE")
    );
    let noise = image::RgbImage::from_fn(64, 64, |x, y| {
        image::Rgb([
            (x * 37 % 251) as u8,
            (y * 91 % 241) as u8,
            (x * y % 239) as u8,
        ])
    });
    let noise = image::DynamicImage::ImageRgb8(noise);
    for tiff in [false, true] {
        let whole = encoded(&noise, None, tiff);
        // Every cut is an error or (at worst) a picture, never a panic.
        for keep in [1, 4, 8, 20, whole.len() / 4, whole.len() / 2] {
            assert!(
                decode_bytes(whole[..keep].to_vec(), None).is_err(),
                "tiff {tiff}, {keep} of {} bytes",
                whole.len()
            );
        }
    }
}

#[test]
fn a_pixel_limit_gives_the_largest_version_that_fits() {
    let dir = std::env::temp_dir().join(format!("rv-limit-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let source = image::RgbImage::new(800, 400);
    let limit = 200_000;
    // JPEG: eighths of the size, decoded that small straight away.
    let jpg = dir.join("a.jpg");
    let pixels = turbojpeg::Image {
        pixels: source.as_raw().as_slice(),
        width: 800,
        pitch: 800 * 3,
        height: 400,
        format: turbojpeg::PixelFormat::RGB,
    };
    let bytes = turbojpeg::compress(pixels, 90, turbojpeg::Subsamp::Sub2x2).unwrap();
    std::fs::write(&jpg, &*bytes).unwrap();
    let (img, held) = decode_within(&jpg, None, Some(limit)).unwrap();
    assert_eq!((img.image.resolution(), held), ([600, 300], true));
    assert!(img.refinable);
    assert_eq!(largest_within("JPEG", [800, 400], limit), 600 * 300);
    // Held by the screen size alone: not by the limit.
    let (img, held) = decode_within(&jpg, Some([400, 200]), Some(limit)).unwrap();
    assert_eq!((img.image.resolution(), held), ([400, 200], false));
    // Others: shrunk after decoding.
    let png = dir.join("a.png");
    source.save(&png).unwrap();
    let (img, held) = decode_within(&png, None, Some(limit)).unwrap();
    assert_eq!((img.image.resolution(), held), ([632, 316], true));
    assert_eq!(img.original_size, [800, 400]);
    let (img, held) = decode_within(&png, None, Some(320_000)).unwrap();
    assert_eq!((img.image.resolution(), held), ([800, 400], false));
    assert_eq!(decode(&png, None).unwrap().image.resolution(), [800, 400]);
    std::fs::remove_dir_all(dir).unwrap();
}
