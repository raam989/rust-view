//! The frame of an animation as a picture of its own: copied to the clipboard or saved as
//! PNG, turned the way it is shown.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use eframe::egui::ColorImage;

use crate::decode::Orientation;
use crate::files::{WriteMode, WriteOptions, write_atomic_bytes};

/// The frame on screen, taken before anything else happens (playback goes on).
#[derive(Clone)]
pub struct VisibleFrame {
    /// Premultiplied pixels, as stored in the file (not yet turned).
    pub image: Arc<ColorImage>,
    /// The file's orientation and the view turn together.
    pub orientation: Orientation,
    /// From 0.
    pub index: usize,
    pub count: usize,
}

impl VisibleFrame {
    /// The frame turned upright, still premultiplied (what the clipboard takes).
    pub fn upright(&self) -> ColorImage {
        let (pixels, size) = self
            .orientation
            .apply(self.image.pixels(), self.image.resolution());
        ColorImage::new(size, pixels)
    }

    /// Upright, with straight (not premultiplied) alpha, for a file.
    pub fn to_rgba(&self) -> image::RgbaImage {
        let upright = self.upright();
        let [w, h] = upright.resolution();
        image::RgbaImage::from_fn(w as u32, h as u32, |x, y| {
            image::Rgba(upright.pixels()[y as usize * w + x as usize].to_srgba_unmultiplied())
        })
    }
}

/// "name-frame-012.png": counted from 1, padded to the width of the count, at least 3.
pub fn file_name(stem: &str, index: usize, count: usize) -> String {
    let width = count.to_string().len().max(3);
    format!("{stem}-frame-{:0width$}.png", index + 1)
}

/// The file to write for the name picked in the dialog. Without ".png" the extension is
/// forced; the dialog has not asked about that name, so it must not replace a file.
pub fn png_target(mut chosen: PathBuf) -> (PathBuf, WriteMode) {
    let png = chosen
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("png"));
    if png {
        (chosen, WriteMode::Replace)
    } else {
        chosen.set_extension("png");
        (chosen, WriteMode::NoReplace)
    }
}

/// Why a frame was not saved.
#[derive(Debug)]
pub enum SaveError {
    /// The target is the animation itself (an APNG is a ".png" too).
    Source,
    Io(io::Error),
}

/// Writes the frame as PNG through a temporary file. `source` is never written over.
pub fn save_png(
    frame: &VisibleFrame,
    source: &Path,
    target: &Path,
    mode: WriteMode,
) -> Result<(), SaveError> {
    if target == source || crate::platform::same_file(source, target) {
        return Err(SaveError::Source);
    }
    let mut png = io::Cursor::new(Vec::new());
    frame
        .to_rgba()
        .write_to(&mut png, image::ImageFormat::Png)
        .map_err(|e| SaveError::Io(io::Error::other(e)))?;
    write_atomic_bytes(target, png.get_ref(), &WriteOptions::new(mode)).map_err(SaveError::Io)
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::Color32;

    /// 2x1: an opaque red and a half transparent green pixel.
    fn frame(orientation: Orientation) -> VisibleFrame {
        let pixels = vec![
            Color32::from_rgba_unmultiplied(255, 0, 0, 255),
            Color32::from_rgba_unmultiplied(0, 200, 0, 128),
        ];
        VisibleFrame {
            image: Arc::new(ColorImage::new([2, 1], pixels)),
            orientation,
            index: 0,
            count: 2,
        }
    }

    #[test]
    fn alpha_is_divided_back_out() {
        let img = frame(Orientation::Normal).to_rgba();
        assert_eq!(img.get_pixel(0, 0).0, [255, 0, 0, 255]);
        let [r, g, b, a] = img.get_pixel(1, 0).0;
        assert_eq!((r, b, a), (0, 0, 128));
        assert!(g.abs_diff(200) <= 2, "{g}");
    }

    #[test]
    fn the_orientation_is_applied_once() {
        let turned = frame(Orientation::Rotate90).to_rgba();
        assert_eq!(turned.dimensions(), (1, 2));
        assert_eq!(turned.get_pixel(0, 0).0, [255, 0, 0, 255]);
        assert_eq!(turned.get_pixel(0, 1).0[3], 128);
        let flipped = frame(Orientation::FlipH).to_rgba();
        assert_eq!(flipped.get_pixel(1, 0).0, [255, 0, 0, 255]);
    }

    #[test]
    fn suggested_names() {
        assert_eq!(file_name("cat", 11, 24), "cat-frame-012.png");
        assert_eq!(file_name("cat", 0, 3), "cat-frame-001.png");
        assert_eq!(file_name("cat", 11, 1200), "cat-frame-0012.png");
    }

    #[test]
    fn a_forced_extension_never_replaces_and_the_source_is_safe() {
        let dir = crate::files::tests::test_dir("frame_save");
        let source = dir.join("anim.png");
        std::fs::write(&source, b"the animation").unwrap();
        let (target, mode) = png_target(dir.join("out.PNG"));
        assert_eq!(target, dir.join("out.PNG"));
        assert!(matches!(mode, WriteMode::Replace));
        save_png(&frame(Orientation::Normal), &source, &target, mode).unwrap();
        assert_eq!(
            image::open(&target).unwrap().to_rgba8().dimensions(),
            (2, 1)
        );

        // "anim" or "anim.jpg" picked: forced to anim.png, which exists.
        for name in ["anim", "anim.jpg"] {
            let (target, mode) = png_target(dir.join(name));
            assert_eq!(target, source);
            assert!(matches!(mode, WriteMode::NoReplace));
        }
        // The animation itself is refused even when the dialog confirmed replacing it.
        let result = save_png(
            &frame(Orientation::Normal),
            &source,
            &source,
            WriteMode::Replace,
        );
        assert!(matches!(result, Err(SaveError::Source)));
        assert_eq!(std::fs::read(&source).unwrap(), b"the animation");
        // Another existing file is not replaced under a forced name.
        std::fs::write(dir.join("other.png"), b"keep").unwrap();
        let (target, mode) = png_target(dir.join("other.gif"));
        let result = save_png(&frame(Orientation::Normal), &source, &target, mode);
        assert!(
            matches!(&result, Err(SaveError::Io(e)) if e.kind() == io::ErrorKind::AlreadyExists),
            "{result:?}"
        );
        assert_eq!(std::fs::read(&target).unwrap(), b"keep");
    }
}
