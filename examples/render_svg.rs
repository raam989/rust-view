//! Renders an SVG to PNG, its longer side `SIZE` pixels (the app icon, the About banner).
//!
//! Usage: cargo run --release --example render_svg -- in.svg out.png 1024

use resvg::{tiny_skia, usvg};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let [_, input, output, size] = args.as_slice() else {
        eprintln!("usage: render_svg IN.svg OUT.png SIZE");
        std::process::exit(2);
    };
    let size: u32 = size.parse().expect("size");
    let data = std::fs::read(input).expect("read svg");
    let tree = usvg::Tree::from_data(
        &data,
        &usvg::Options::default(),
        &usvg::Resolvers::default(),
    )
    .expect("parse svg");
    let (w, h) = (tree.size().width(), tree.size().height());
    let scale = size as f32 / w.max(h);
    let (pw, ph) = ((w * scale).round() as u32, (h * scale).round() as u32);
    let mut pixmap = tiny_skia::Pixmap::new(pw, ph).expect("pixmap");
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    pixmap.save_png(output).expect("write png");
}
