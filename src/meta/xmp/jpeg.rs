//! The XMP segment of a JPEG: only that one APP1 segment changes, the other segments and
//! the image data stay byte for byte.
//!
//! The multi picture block (APP2 "MPF", used by phones for HDR and similar) stores the
//! place of the extra pictures relative to itself, so nothing after it may change length.

use std::ops::Range;

use super::{
    Found, Mark, Refused, edit_text, is_own_and_empty, new_packet, parse, read_packet, split_text,
};

const XMP_HEADER: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";
/// The overflow of a large XMP block. We never touch these.
const EXTENDED_HEADER: &[u8] = b"http://ns.adobe.com/xmp/extension/\0";
/// The most a segment can hold after its 2 byte length.
const SEGMENT_LIMIT: usize = 65_533;
/// Free space in a new or grown packet, so that later changes keep the file size.
const PADDING: usize = 2048;

struct Segment {
    marker: u8,
    /// From the 0xFF of the marker; ends at the end of the input if cut off.
    range: Range<usize>,
}

impl Segment {
    fn payload<'a>(&self, jpeg: &'a [u8]) -> &'a [u8] {
        jpeg.get(self.range.start + 4..self.range.end)
            .unwrap_or_default()
    }
}

struct Layout {
    /// The segments before the image data.
    segments: Vec<Segment>,
    /// The image data was reached: nothing is missing or broken before it.
    complete: bool,
    /// Fill bytes between segments: fine to read, but we do not write such a file.
    odd: bool,
    /// The last segment is cut off.
    cut: bool,
}

/// `None`: not a JPEG.
fn layout(jpeg: &[u8]) -> Option<Layout> {
    if !jpeg.starts_with(&[0xFF, 0xD8]) {
        return None;
    }
    let mut out = Layout {
        segments: Vec::new(),
        complete: false,
        odd: false,
        cut: false,
    };
    let mut i = 2;
    while jpeg.get(i) == Some(&0xFF) {
        while jpeg.get(i + 1) == Some(&0xFF) {
            out.odd = true;
            i += 1;
        }
        let Some(&marker) = jpeg.get(i + 1) else {
            break;
        };
        if marker == 0xDA {
            out.complete = true;
            break;
        }
        if matches!(marker, 0x00 | 0x01 | 0xD0..=0xD9) {
            break;
        }
        let Some(&[a, b]) = jpeg.get(i + 2..i + 4) else {
            break;
        };
        let len = usize::from(u16::from_be_bytes([a, b]));
        if len < 2 {
            break;
        }
        let end = i + 2 + len;
        out.cut = end > jpeg.len();
        out.segments.push(Segment {
            marker,
            range: i..end.min(jpeg.len()),
        });
        i = end;
    }
    Some(out)
}

impl Layout {
    fn app1<'a>(&'a self, jpeg: &'a [u8], header: &'a [u8]) -> impl Iterator<Item = &'a Segment> {
        self.segments
            .iter()
            .filter(move |s| s.marker == 0xE1 && s.payload(jpeg).starts_with(header))
    }

    fn mpf(&self, jpeg: &[u8]) -> Option<usize> {
        self.segments
            .iter()
            .find(|s| s.marker == 0xE2 && s.payload(jpeg).starts_with(b"MPF\0"))
            .map(|s| s.range.start)
    }

    /// Where a new XMP segment goes: after APP0 and Exif, always before MPF.
    fn insert_position(&self, jpeg: &[u8]) -> usize {
        let mpf = self.mpf(jpeg).unwrap_or(usize::MAX);
        self.segments
            .iter()
            .filter(|s| s.range.start < mpf)
            .filter(|s| {
                s.marker == 0xE0 || (s.marker == 0xE1 && s.payload(jpeg).starts_with(b"Exif\0\0"))
            })
            .map(|s| s.range.end)
            .next_back()
            .unwrap_or(2)
    }
}

/// The rating of a JPEG. The head of the file is enough, as long as it holds the XMP.
pub fn read_jpeg(jpeg: &[u8]) -> Found {
    let Some(layout) = layout(jpeg) else {
        return Found::Nothing;
    };
    let mut main = layout.app1(jpeg, XMP_HEADER);
    match (main.next(), main.next()) {
        (None, _) => {
            let orphan = layout.app1(jpeg, EXTENDED_HEADER).next().is_some();
            if orphan && layout.complete {
                Found::Unreadable
            } else {
                Found::Nothing
            }
        }
        (Some(segment), None) => {
            let cut = layout.cut
                && layout
                    .segments
                    .last()
                    .is_some_and(|s| s.range == segment.range);
            if cut {
                Found::Unreadable
            } else {
                read_packet(&segment.payload(jpeg)[XMP_HEADER.len()..])
            }
        }
        (Some(_), Some(_)) => Found::Unreadable,
    }
}

/// What `write_jpeg` did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Written {
    /// The file already says this (other programs' 1 to 4 stars stay as they are).
    Unchanged,
    Changed {
        bytes: Vec<u8>,
        undo: Undo,
    },
}

/// What restores the file as it was before a `write_jpeg`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Undo {
    /// The whole XMP segment before the change (`None`: there was none).
    old: Option<Vec<u8>>,
    /// The segment as we wrote it (`None`: we removed it).
    new: Option<Vec<u8>>,
    /// The segment before a removed one (`None`: it was the first).
    previous: Option<Vec<u8>>,
}

/// A whole APP1 XMP segment. The packet must fit (`SEGMENT_LIMIT`).
fn segment(packet: &[u8]) -> Result<Vec<u8>, Refused> {
    let len = XMP_HEADER.len() + packet.len();
    if len > SEGMENT_LIMIT {
        return Err(Refused::TooLong);
    }
    let mut out = vec![0xFF, 0xE1];
    out.extend_from_slice(&((len + 2) as u16).to_be_bytes());
    out.extend_from_slice(XMP_HEADER);
    out.extend_from_slice(packet);
    Ok(out)
}

/// The changed packet brought back to `old_len` bytes by resizing the white space before
/// the `xpacket` trailer; if that is not enough, it grows with fresh free space.
fn fit(mut text: String, old_len: usize, room: usize) -> Result<String, Refused> {
    let root_end = parse(&text)
        .ok_or(Refused::Unreadable)?
        .root_element()
        .range()
        .end;
    // Without a trailer the white space at the very end is the free space.
    let end = text
        .rfind("<?xpacket end")
        .filter(|&at| at >= root_end)
        .unwrap_or(text.len());
    let start = text[..end].trim_end_matches([' ', '\t', '\r', '\n']).len();
    let free = end - start;
    let keep = start + usize::from(free > 0);
    if text.len() <= old_len {
        let more = " ".repeat(old_len - text.len());
        text.insert_str(keep, &more);
    } else {
        let excess = text.len() - old_len;
        if excess < free {
            text.replace_range(keep..keep + excess, "");
        } else if excess == free {
            text.replace_range(start..end, "");
        } else {
            let body = text.len() - free;
            let room = room.checked_sub(body).ok_or(Refused::TooLong)?;
            text.replace_range(start..end, &super::padding(room.min(PADDING)));
        }
    }
    Ok(text)
}

/// `jpeg` (the whole file) with the mark set or removed.
pub fn write_jpeg(jpeg: &[u8], mark: Option<Mark>) -> Result<Written, Refused> {
    let layout = layout(jpeg).ok_or(Refused::NotJpeg)?;
    if !layout.complete || layout.odd {
        return Err(Refused::Broken);
    }
    let mut main = layout.app1(jpeg, XMP_HEADER);
    let place = main.next();
    if main.next().is_some() {
        return Err(Refused::Unreadable);
    }
    let mpf = layout.mpf(jpeg);

    let (range, new) = match place {
        None => {
            if layout.app1(jpeg, EXTENDED_HEADER).next().is_some() {
                return Err(Refused::Unreadable);
            }
            let Some(mark) = mark else {
                return Ok(Written::Unchanged);
            };
            let at = layout.insert_position(jpeg);
            let new = segment(new_packet(mark.rating(), PADDING).as_bytes())?;
            (at..at, Some(new))
        }
        Some(place) => {
            let packet = &place.payload(jpeg)[XMP_HEADER.len()..];
            let (text, nuls) = split_text(packet).ok_or(Refused::Unreadable)?;
            let Some(edited) = edit_text(text, mark.into())? else {
                return Ok(Written::Unchanged);
            };
            let after_mpf = mpf.is_some_and(|m| place.range.start > m);
            // Extended segments need their main one.
            let alone = layout.app1(jpeg, EXTENDED_HEADER).next().is_none();
            if mark.is_none() && !after_mpf && alone && is_own_and_empty(&edited) {
                (place.range.clone(), None)
            } else {
                let room = SEGMENT_LIMIT - XMP_HEADER.len() - nuls.len();
                let fitted = fit(edited, text.len(), room)?;
                if after_mpf && fitted.len() != text.len() {
                    return Err(Refused::Mpf);
                }
                let new = segment(&[fitted.as_bytes(), nuls.as_bytes()].concat())?;
                (place.range.clone(), Some(new))
            }
        }
    };

    let old = (!range.is_empty()).then(|| jpeg[range.clone()].to_vec());
    let previous = layout
        .segments
        .iter()
        .find(|s| s.range.end == range.start)
        .map(|s| jpeg[s.range.clone()].to_vec());
    let bytes = [
        &jpeg[..range.start],
        new.as_deref().unwrap_or_default(),
        &jpeg[range.end..],
    ]
    .concat();

    let check = read_jpeg(&bytes);
    if check == Found::Unreadable || check.mark() != mark {
        return Err(Refused::Unreadable);
    }
    Ok(Written::Changed {
        bytes,
        undo: Undo { old, new, previous },
    })
}

/// Undoes a `write_jpeg`, even if other parts of the file changed since. `None`: the XMP
/// is not the one we left there, so it is not ours to overwrite.
pub fn undo_jpeg(jpeg: &[u8], undo: &Undo) -> Option<Vec<u8>> {
    let layout = layout(jpeg)?;
    if !layout.complete || layout.odd {
        return None;
    }
    let mut main = layout.app1(jpeg, XMP_HEADER);
    let place = main.next();
    if main.next().is_some() {
        return None;
    }
    let mpf = layout.mpf(jpeg);
    let range = match (&undo.new, place) {
        (Some(new), Some(place)) if jpeg[place.range.clone()] == new[..] => place.range.clone(),
        (None, None) => {
            let at = match &undo.previous {
                None => 2,
                Some(previous) => layout
                    .segments
                    .iter()
                    .find(|s| jpeg[s.range.clone()] == previous[..])
                    .map(|s| s.range.end)
                    .filter(|&end| mpf.is_none_or(|m| end <= m))
                    .unwrap_or_else(|| layout.insert_position(jpeg)),
            };
            at..at
        }
        _ => return None,
    };
    let old = undo.old.as_deref().unwrap_or_default();
    if old.len() != range.len() && mpf.is_some_and(|m| range.start > m) {
        return None;
    }
    Some([&jpeg[..range.start], old, &jpeg[range.end..]].concat())
}
