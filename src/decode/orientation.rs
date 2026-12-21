//! EXIF orientation (1-8). Applied at draw time by mapping texture coordinates.

/// How the stored pixels must be transformed to appear upright.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Orientation {
    #[default]
    Normal, // 1
    FlipH,      // 2
    Rotate180,  // 3
    FlipV,      // 4
    Transpose,  // 5
    Rotate90,   // 6 (clockwise)
    Transverse, // 7
    Rotate270,  // 8 (clockwise)
}

impl Orientation {
    pub fn from_exif(value: u32) -> Self {
        match value {
            2 => Self::FlipH,
            3 => Self::Rotate180,
            4 => Self::FlipV,
            5 => Self::Transpose,
            6 => Self::Rotate90,
            7 => Self::Transverse,
            8 => Self::Rotate270,
            _ => Self::Normal,
        }
    }

    /// True if width and height are swapped on screen.
    pub fn swaps_sides(self) -> bool {
        matches!(
            self,
            Self::Transpose | Self::Rotate90 | Self::Transverse | Self::Rotate270
        )
    }

    /// Size on screen for a stored size.
    pub fn display_size<T: Copy>(self, [w, h]: [T; 2]) -> [T; 2] {
        if self.swaps_sides() { [h, w] } else { [w, h] }
    }

    /// For a point on the upright (displayed) image, in 0..1 coordinates, returns the
    /// matching point of the stored image (texture coordinates).
    #[cfg(test)]
    pub fn source_uv(self, x: f32, y: f32) -> (f32, f32) {
        match self {
            Self::Normal => (x, y),
            Self::FlipH => (1.0 - x, y),
            Self::Rotate180 => (1.0 - x, 1.0 - y),
            Self::FlipV => (x, 1.0 - y),
            Self::Transpose => (y, x),
            Self::Rotate90 => (y, 1.0 - x),
            Self::Transverse => (1.0 - y, 1.0 - x),
            Self::Rotate270 => (1.0 - y, x),
        }
    }
}

impl Orientation {
    /// The inverse of `source_uv`: where a stored-image point appears on the upright image.
    pub fn display_uv(self, u: f32, v: f32) -> (f32, f32) {
        match self {
            Self::Normal => (u, v),
            Self::FlipH => (1.0 - u, v),
            Self::Rotate180 => (1.0 - u, 1.0 - v),
            Self::FlipV => (u, 1.0 - v),
            Self::Transpose => (v, u),
            Self::Rotate90 => (1.0 - v, u),
            Self::Transverse => (1.0 - v, 1.0 - u),
            Self::Rotate270 => (v, 1.0 - u),
        }
    }
}

impl Orientation {
    pub const ALL: [Orientation; 8] = [
        Self::Normal,
        Self::FlipH,
        Self::Rotate180,
        Self::FlipV,
        Self::Transpose,
        Self::Rotate90,
        Self::Transverse,
        Self::Rotate270,
    ];

    /// The EXIF value (1-8).
    pub fn exif_value(self) -> u16 {
        Self::ALL.iter().position(|&o| o == self).unwrap_or(0) as u16 + 1
    }

    /// The transform as a 2x2 matrix [a, b, c, d]: a stored point (x, y), measured from the
    /// image centre with y pointing down, appears on screen at (a x + b y, c x + d y).
    fn matrix(self) -> [i8; 4] {
        match self {
            Self::Normal => [1, 0, 0, 1],
            Self::FlipH => [-1, 0, 0, 1],
            Self::Rotate180 => [-1, 0, 0, -1],
            Self::FlipV => [1, 0, 0, -1],
            Self::Transpose => [0, 1, 1, 0],
            Self::Rotate90 => [0, -1, 1, 0],
            Self::Transverse => [0, -1, -1, 0],
            Self::Rotate270 => [0, 1, -1, 0],
        }
    }

    /// `self` first, then `next`: the single orientation doing both.
    pub fn then(self, next: Orientation) -> Orientation {
        let [a, b, c, d] = next.matrix();
        let [e, f, g, h] = self.matrix();
        let product = [a * e + b * g, a * f + b * h, c * e + d * g, c * f + d * h];
        Self::ALL
            .into_iter()
            .find(|o| o.matrix() == product)
            .unwrap_or_default()
    }

    /// The pixel of the stored `[w, h]` image that appears at screen pixel (x, y).
    pub fn source_xy(self, x: usize, y: usize, [w, h]: [usize; 2]) -> (usize, usize) {
        match self {
            Self::Normal => (x, y),
            Self::FlipH => (w - 1 - x, y),
            Self::Rotate180 => (w - 1 - x, h - 1 - y),
            Self::FlipV => (x, h - 1 - y),
            Self::Transpose => (y, x),
            Self::Rotate90 => (y, h - 1 - x),
            Self::Transverse => (w - 1 - y, h - 1 - x),
            Self::Rotate270 => (w - 1 - y, x),
        }
    }

    /// Turns the stored pixels upright (for copying the image somewhere else).
    pub fn apply<T: Copy>(self, pixels: &[T], size: [usize; 2]) -> (Vec<T>, [usize; 2]) {
        if self == Self::Normal {
            return (pixels.to_vec(), size);
        }
        let [dw, dh] = self.display_size(size);
        let mut out = Vec::with_capacity(dw * dh);
        for y in 0..dh {
            for x in 0..dw {
                let (sx, sy) = self.source_xy(x, y, size);
                out.push(pixels[sy * size[0] + sx]);
            }
        }
        (out, [dw, dh])
    }
}

/// Reads the orientation tag; anything missing or unreadable means `Normal`.
pub fn read(bytes: &[u8]) -> Orientation {
    let mut cursor = std::io::Cursor::new(bytes);
    let Ok(exif) = exif::Reader::new().read_from_container(&mut cursor) else {
        return Orientation::Normal;
    };
    exif.get_field(exif::Tag::Orientation, exif::In::PRIMARY)
        .and_then(|f| f.value.get_uint(0))
        .map(Orientation::from_exif)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orientations_combine() {
        use Orientation::*;
        assert_eq!(Rotate90.then(Rotate90), Rotate180);
        assert_eq!(Rotate90.then(Rotate270), Normal);
        assert_eq!(Rotate180.then(Rotate90), Rotate270);
        assert_eq!(FlipH.then(FlipH), Normal);
        assert_eq!(Rotate90.then(FlipH), Transpose);
        for o in Orientation::ALL {
            // The matrix must agree with the drawing mapping.
            let [a, b, c, d] = o.matrix().map(f32::from);
            for (u, v) in [(0.0, 0.0), (1.0, 0.0), (0.25, 0.75)] {
                let (x, y) = (u - 0.5, v - 0.5);
                let expected = o.display_uv(u, v);
                let got = (a * x + b * y + 0.5, c * x + d * y + 0.5);
                assert_eq!(got, expected, "{o:?}");
            }
        }
        for o in Orientation::ALL {
            assert_eq!(Orientation::from_exif(o.exif_value() as u32), o);
            assert_eq!(o.then(Normal), o);
        }
    }

    #[test]
    fn apply_matches_the_drawing_mapping() {
        // A 3x2 image with numbered pixels; every orientation must put pixel (u, v) where
        // display_uv says (pixel centres compared).
        let size = [3, 2];
        let pixels: Vec<usize> = (0..6).collect();
        for o in Orientation::ALL {
            let (out, [dw, dh]) = o.apply(&pixels, size);
            for (i, &p) in out.iter().enumerate() {
                let (x, y) = (i % dw, i / dw);
                let (sx, sy) = (p % 3, p / 3);
                let (dx, dy) = o.display_uv((sx as f32 + 0.5) / 3.0, (sy as f32 + 0.5) / 2.0);
                assert_eq!(
                    ((dx * dw as f32) as usize, (dy * dh as f32) as usize),
                    (x, y),
                    "{o:?}"
                );
            }
        }
    }

    #[test]
    fn display_uv_is_the_inverse_of_source_uv() {
        for n in 1..=8 {
            let o = Orientation::from_exif(n);
            for (u, v) in [(0.0, 0.0), (1.0, 0.0), (0.25, 0.75), (0.9, 0.1)] {
                let (x, y) = o.display_uv(u, v);
                let (u2, v2) = o.source_uv(x, y);
                assert!(
                    (u - u2).abs() < 1e-6 && (v - v2).abs() < 1e-6,
                    "orientation {n} at ({u}, {v})"
                );
            }
        }
    }
}
