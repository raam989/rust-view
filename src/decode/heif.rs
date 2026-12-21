//! Recognising HEIC/HEIF and AVIF files. They are decoded by the operating system
//! (`platform::decode_with_system`).

/// "HEIC" or "AVIF" if `bytes` is such a file (ISO base media `ftyp` box), else None.
pub fn format(bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() < 16 || &bytes[4..8] != b"ftyp" {
        return None;
    }
    let size = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize;
    let end = size.clamp(16, bytes.len().min(256));
    let brands = std::iter::once(&bytes[8..12])
        .chain(bytes[16..end].as_chunks::<4>().0.iter().map(|b| &b[..]));
    let mut heif = false;
    for brand in brands {
        match brand {
            b"avif" | b"avis" => return Some("AVIF"),
            b"heic" | b"heix" | b"hevc" | b"hevx" | b"heim" | b"heis" | b"mif1" | b"msf1" => {
                heif = true
            }
            _ => {}
        }
    }
    heif.then_some("HEIC")
}

#[cfg(test)]
mod tests {
    use super::format;

    fn ftyp(major: &[u8; 4], compatible: &[&[u8; 4]]) -> Vec<u8> {
        let size = 16 + 4 * compatible.len();
        let mut v = (size as u32).to_be_bytes().to_vec();
        v.extend_from_slice(b"ftyp");
        v.extend_from_slice(major);
        v.extend_from_slice(&[0, 0, 0, 0]);
        for b in compatible {
            v.extend_from_slice(*b);
        }
        v.extend_from_slice(b"....meta");
        v
    }

    #[test]
    fn recognises_heic_and_avif_brands() {
        assert_eq!(format(&ftyp(b"heic", &[b"mif1", b"heic"])), Some("HEIC"));
        assert_eq!(format(&ftyp(b"mif1", &[b"avif", b"miaf"])), Some("AVIF"));
        assert_eq!(format(&ftyp(b"avis", &[])), Some("AVIF"));
        // An MP4 video is an ftyp file too, but not an image.
        assert_eq!(format(&ftyp(b"isom", &[b"mp41"])), None);
        assert_eq!(format(b"\x89PNG\r\n\x1a\n........"), None);
    }
}
