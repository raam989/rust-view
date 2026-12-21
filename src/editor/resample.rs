//! Resizing pixels (the filter lives here so it can be swapped for a faster one).

use image::RgbaImage;
use image::imageops::{self, FilterType};

/// Resizes `src` (premultiplied if it has alpha) to `width` x `height` with Lanczos3.
pub fn resize(src: &RgbaImage, width: usize, height: usize) -> Vec<u8> {
    imageops::resize(src, width as u32, height as u32, FilterType::Lanczos3).into_raw()
}
