//! Compares JPEG decoders: libjpeg-turbo (turbojpeg) vs zune-jpeg, full and reduced size.
//!
//! Run: cargo run --release --example jpeg_bench -- <file.jpg> [runs]

use std::time::{Duration, Instant};

use zune_jpeg::JpegDecoder;
use zune_jpeg::zune_core::bytestream::ZCursor;
use zune_jpeg::zune_core::colorspace::ColorSpace;
use zune_jpeg::zune_core::options::{DecoderOptions, JpegScale};

fn median(mut v: Vec<Duration>) -> f64 {
    v.sort();
    v[v.len() / 2].as_secs_f64() * 1000.0
}

fn measure(runs: usize, mut f: impl FnMut() -> (usize, usize)) -> (f64, (usize, usize)) {
    let dims = f(); // warm-up
    let times = (0..runs)
        .map(|_| {
            let t = Instant::now();
            std::hint::black_box(f());
            t.elapsed()
        })
        .collect();
    (median(times), dims)
}

fn turbo(data: &[u8], scale: turbojpeg::ScalingFactor) -> (usize, usize) {
    let mut d = turbojpeg::Decompressor::new().unwrap();
    d.set_scaling_factor(scale).unwrap();
    let header = d.read_header(data).unwrap().scaled(scale);
    let pitch = header.width * 4;
    let mut pixels = vec![0u8; pitch * header.height];
    let image = turbojpeg::Image {
        pixels: pixels.as_mut_slice(),
        width: header.width,
        pitch,
        height: header.height,
        format: turbojpeg::PixelFormat::RGBA,
    };
    d.decompress(data, image).unwrap();
    (header.width, header.height)
}

fn zune(data: &[u8], scale: Option<JpegScale>) -> (usize, usize) {
    let options = DecoderOptions::default()
        .jpeg_set_out_colorspace(ColorSpace::RGBA)
        .jpeg_set_scale(scale);
    let mut d = JpegDecoder::new_with_options(ZCursor::new(data), options);
    d.decode_headers().unwrap();
    let (w, h) = d.output_dimensions().unwrap();
    let mut pixels = vec![0u8; d.output_buffer_size().unwrap()];
    d.decode_into(&mut pixels).unwrap();
    (w, h)
}

fn main() {
    let mut args = std::env::args().skip(1);
    let path = args.next().expect("usage: jpeg_bench <file.jpg> [runs]");
    let runs: usize = args.next().and_then(|s| s.parse().ok()).unwrap_or(10);

    let t = Instant::now();
    let data = std::fs::read(&path).unwrap();
    println!(
        "{path}: {:.1} MB, read {:.1} ms, {runs} runs, median ms",
        data.len() as f64 / 1e6,
        t.elapsed().as_secs_f64() * 1000.0
    );

    use turbojpeg::ScalingFactor as S;
    let cases: [(&str, S, Option<JpegScale>); 4] = [
        ("1/1", S::ONE, None),
        ("1/2", S::ONE_HALF, Some(JpegScale::Half)),
        ("1/4", S::ONE_QUARTER, Some(JpegScale::Quarter)),
        ("1/8", S::ONE_EIGHTH, Some(JpegScale::Eighth)),
    ];
    println!(
        "{:6} {:>12} {:>12}   size",
        "scale", "turbojpeg", "zune-jpeg"
    );
    for (name, ts, zs) in cases {
        let (tt, td) = measure(runs, || turbo(&data, ts));
        let (zt, zd) = measure(runs, || zune(&data, zs));
        println!(
            "{name:6} {tt:12.1} {zt:12.1}   {}x{} / {}x{}",
            td.0, td.1, zd.0, zd.1
        );
    }
}
