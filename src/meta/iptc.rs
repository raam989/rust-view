//! IPTC (IIM) captions and keywords in a JPEG: the APP13 segment "Photoshop 3.0", its 8BIM
//! resource 0x0404, and inside it the records of datasets.
//!
//! The reader keeps every dataset as raw bytes in file order, so the writer
//! (`iptc_write`) can change a few and write the rest back unchanged.

use crate::files::lossless;

pub const RECORD_ENVELOPE: u8 = 1;
pub const RECORD_APPLICATION: u8 = 2;
/// 1:90, "coded character set": ESC % G means the texts are UTF-8.
pub const CHARSET: u8 = 90;
pub const TITLE: u8 = 5;
pub const KEYWORDS: u8 = 25;
pub const BYLINE: u8 = 80;
pub const COPYRIGHT: u8 = 116;
pub const CAPTION: u8 = 120;

pub(super) const UTF8_MARK: &[u8] = &[0x1B, 0x25, 0x47];
pub(super) const PHOTOSHOP: &[u8] = b"Photoshop 3.0\0";
pub(super) const RESOURCE_IPTC: u16 = 0x0404;

/// One dataset: record number, dataset number and its raw bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dataset {
    pub record: u8,
    pub number: u8,
    pub data: Vec<u8>,
}

/// The IPTC datasets of a file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Iptc {
    /// All the datasets in file order, including the ones this program does not know.
    pub datasets: Vec<Dataset>,
}

impl Iptc {
    /// The IPTC block of a JPEG. None if the file has no APP13 with IPTC in it.
    pub fn parse(jpeg: &[u8]) -> Option<Iptc> {
        if !jpeg.starts_with(&[0xFF, 0xD8]) {
            return None;
        }
        for (marker, seg) in lossless::segments(jpeg) {
            if marker != 0xED || seg.len() < 4 + PHOTOSHOP.len() {
                continue;
            }
            let body = &seg[4..];
            if !body.starts_with(PHOTOSHOP) {
                continue;
            }
            if let Some(iim) = resource(&body[PHOTOSHOP.len()..], RESOURCE_IPTC) {
                return Some(Iptc {
                    datasets: parse_iim(iim),
                });
            }
        }
        None
    }

    /// True if the texts are UTF-8 (1:90 says so); else they are Latin-1.
    pub fn utf8(&self) -> bool {
        self.datasets
            .iter()
            .any(|d| d.record == RECORD_ENVELOPE && d.number == CHARSET && d.data == UTF8_MARK)
    }

    fn decode(&self, data: &[u8]) -> String {
        let text = match std::str::from_utf8(data) {
            Ok(t) => t.to_owned(),
            Err(_) if self.utf8() => String::from_utf8_lossy(data).into_owned(),
            Err(_) => data.iter().map(|&b| char::from(b)).collect(),
        };
        text.trim().to_owned()
    }

    /// The IPTC block for a rewrite: `Ok(None)` if there is none, `Err` if it cannot be
    /// read completely (a broken resource or dataset tail, a second segment with IPTC).
    pub(super) fn parse_checked(jpeg: &[u8]) -> Result<Option<Iptc>, Incomplete> {
        if !jpeg.starts_with(&[0xFF, 0xD8]) {
            return Ok(None);
        }
        let mut found = None;
        for (marker, seg) in lossless::segments(jpeg) {
            if marker != 0xED || seg.len() < 4 + PHOTOSHOP.len() || !seg[4..].starts_with(PHOTOSHOP)
            {
                continue;
            }
            let res = &seg[4 + PHOTOSHOP.len()..];
            let (list, tail) = blocks(res);
            if !only_padding(&res[tail..]) {
                return Err(Incomplete);
            }
            let Some(b) = list.iter().find(|b| b.id == RESOURCE_IPTC) else {
                continue;
            };
            let (datasets, complete) = parse_iim_checked(&res[b.data_at..b.data_end]);
            if found.is_some() || !complete {
                return Err(Incomplete);
            }
            found = Some(Iptc { datasets });
        }
        Ok(found)
    }

    /// All the values of an application dataset (keywords repeat), empty ones left out.
    pub fn texts(&self, number: u8) -> Vec<String> {
        self.datasets
            .iter()
            .filter(|d| d.record == RECORD_APPLICATION && d.number == number)
            .map(|d| self.decode(&d.data))
            .filter(|t| !t.is_empty())
            .collect()
    }

    /// The first value of an application dataset.
    pub fn text(&self, number: u8) -> Option<String> {
        self.texts(number).into_iter().next()
    }

    /// The datasets as IIM bytes (the content of the 0x0404 resource).
    pub fn to_iim(&self) -> Vec<u8> {
        let mut out = Vec::new();
        for d in &self.datasets {
            out.extend_from_slice(&[0x1C, d.record, d.number]);
            if d.data.len() < 0x8000 {
                out.extend_from_slice(&(d.data.len() as u16).to_be_bytes());
            } else {
                // Extended size: the length itself takes 4 bytes.
                out.extend_from_slice(&0x8004u16.to_be_bytes());
                out.extend_from_slice(&(d.data.len() as u32).to_be_bytes());
            }
            out.extend_from_slice(&d.data);
        }
        out
    }
}

/// One 8BIM block of the Photoshop resource data: its place and size.
pub(super) struct Block {
    pub id: u16,
    pub start: usize,
    /// Where the size field ends (the data starts).
    pub data_at: usize,
    /// Where the data ends (before its padding).
    pub data_end: usize,
    /// After the data and its padding.
    pub end: usize,
}

/// The 8BIM blocks of `data`, and where the parsed part ends (a broken block stops it).
pub(super) fn blocks(data: &[u8]) -> (Vec<Block>, usize) {
    let mut out = Vec::new();
    let mut at = 0;
    while data.len() >= at + 12 && &data[at..at + 4] == b"8BIM" {
        let id = u16::from_be_bytes([data[at + 4], data[at + 5]]);
        let name = usize::from(data[at + 6]);
        let name_end = at + 7 + name + usize::from(name % 2 == 0);
        let Some(size) = data.get(name_end..name_end + 4) else {
            break;
        };
        let size = u32::from_be_bytes([size[0], size[1], size[2], size[3]]) as usize;
        let data_at = name_end + 4;
        if data_at.checked_add(size).is_none_or(|e| e > data.len()) {
            break;
        }
        let end = (data_at + size + size % 2).min(data.len());
        out.push(Block {
            id,
            start: at,
            data_at,
            data_end: data_at + size,
            end,
        });
        at = end;
    }
    (out, at)
}

/// The data of the 8BIM resource `id` in the Photoshop resource blocks `data`.
fn resource(data: &[u8], id: u16) -> Option<&[u8]> {
    let (list, _) = blocks(data);
    let b = list.iter().find(|b| b.id == id)?;
    Some(&data[b.data_at..b.data_end])
}

/// The datasets of an IIM stream. A broken tail ends the list (what was read stays).
fn parse_iim(data: &[u8]) -> Vec<Dataset> {
    parse_iim_checked(data).0
}

/// True if only zero bytes (padding) are left.
pub(super) fn only_padding(rest: &[u8]) -> bool {
    rest.iter().all(|&b| b == 0)
}

/// Like `parse_iim`, and whether the whole stream was read (nothing but padding left).
pub(super) fn parse_iim_checked(mut data: &[u8]) -> (Vec<Dataset>, bool) {
    let mut out = Vec::new();
    while data.len() >= 5 && data[0] == 0x1C {
        let (record, number) = (data[1], data[2]);
        let size = u16::from_be_bytes([data[3], data[4]]);
        let (len, start) = if size & 0x8000 == 0 {
            (usize::from(size), 5)
        } else {
            let n = usize::from(size & 0x7FFF);
            if n == 0 || n > 4 || data.len() < 5 + n {
                break;
            }
            let len = data[5..5 + n]
                .iter()
                .fold(0usize, |acc, &b| (acc << 8) | usize::from(b));
            (len, 5 + n)
        };
        let Some(body) = start.checked_add(len).and_then(|e| data.get(start..e)) else {
            break;
        };
        out.push(Dataset {
            record,
            number,
            data: body.to_vec(),
        });
        data = &data[start + len..];
    }
    let complete = only_padding(data);
    (out, complete)
}

/// The IPTC data could not be read to the end, or is spread over several segments: the
/// file must not be rewritten from a partial picture of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Incomplete;

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn ds(record: u8, number: u8, data: &[u8]) -> Dataset {
        Dataset {
            record,
            number,
            data: data.to_vec(),
        }
    }

    /// `jpeg` with an APP13 segment holding `datasets`, after the SOI.
    pub(crate) fn jpeg_with_iptc(jpeg: &[u8], datasets: Vec<Dataset>) -> Vec<u8> {
        let iim = Iptc { datasets }.to_iim();
        let mut body = PHOTOSHOP.to_vec();
        // An unrelated resource first (resolution info), then the IPTC one.
        body.extend_from_slice(b"8BIM\x03\xED\0\0\0\0\0\x04\0\0\0\0");
        body.extend_from_slice(b"8BIM\x04\x04\0\0");
        body.extend_from_slice(&(iim.len() as u32).to_be_bytes());
        body.extend_from_slice(&iim);
        if iim.len() % 2 == 1 {
            body.push(0);
        }
        let mut seg = vec![0xFF, 0xED];
        seg.extend_from_slice(&((body.len() + 2) as u16).to_be_bytes());
        seg.extend_from_slice(&body);
        let mut out = jpeg[..2].to_vec();
        out.extend_from_slice(&seg);
        out.extend_from_slice(&jpeg[2..]);
        out
    }

    fn base() -> Vec<u8> {
        crate::files::lossless::tests::quadrants(16, 16, None)
    }

    #[test]
    fn reads_utf8_and_repeated_keywords() {
        let jpeg = jpeg_with_iptc(
            &base(),
            vec![
                ds(1, CHARSET, UTF8_MARK),
                ds(2, TITLE, "Árvíztűrő".as_bytes()),
                ds(2, KEYWORDS, b"tree"),
                ds(2, KEYWORDS, "fa".as_bytes()),
                ds(2, KEYWORDS, b"  "),
                ds(2, BYLINE, "Író".as_bytes()),
                ds(2, 200, b"unknown"),
            ],
        );
        let iptc = Iptc::parse(&jpeg).unwrap();
        assert!(iptc.utf8());
        assert_eq!(iptc.text(TITLE).unwrap(), "Árvíztűrő");
        assert_eq!(iptc.texts(KEYWORDS), ["tree", "fa"]);
        assert_eq!(iptc.text(CAPTION), None);
        assert_eq!(iptc.datasets.len(), 7); // the unknown one is kept
    }

    #[test]
    fn reads_latin1_without_marker() {
        // "Árvíz" in Latin-1: Á = 0xC1, í = 0xED.
        let jpeg = jpeg_with_iptc(&base(), vec![ds(2, CAPTION, b"\xC1rv\xEDz")]);
        let iptc = Iptc::parse(&jpeg).unwrap();
        assert!(!iptc.utf8());
        assert_eq!(iptc.text(CAPTION).unwrap(), "Árvíz");
    }

    #[test]
    fn missing_segment_and_garbage() {
        assert_eq!(Iptc::parse(&base()), None);
        assert_eq!(Iptc::parse(b"not a jpeg"), None);
        // A truncated dataset ends the list but keeps the earlier ones.
        let mut iim = Iptc {
            datasets: vec![ds(2, TITLE, b"ok")],
        }
        .to_iim();
        iim.extend_from_slice(&[0x1C, 2, 120, 0, 50, b'x']);
        assert_eq!(parse_iim(&iim).len(), 1);
    }

    #[test]
    fn writes_back_what_it_read() {
        let sets = vec![
            ds(1, CHARSET, UTF8_MARK),
            ds(2, TITLE, b"t"),
            ds(2, 7, &[1, 2, 3]),
            ds(2, CAPTION, &vec![b'a'; 40_000]), // extended size
        ];
        let iim = Iptc {
            datasets: sets.clone(),
        }
        .to_iim();
        assert_eq!(parse_iim(&iim), sets);
    }
}
