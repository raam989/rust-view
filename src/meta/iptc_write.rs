//! Writing IPTC (IIM) fields into a JPEG: only the APP13 "Photoshop 3.0" segment changes,
//! the image data stays byte for byte the same.
//!
//! Pure functions on bytes: `rewrite` makes the new file, `restore` puts the old APP13
//! segment back (undo).

use super::iptc::{
    BYLINE, CAPTION, CHARSET, COPYRIGHT, Dataset, Incomplete, Iptc, KEYWORDS, PHOTOSHOP,
    RECORD_APPLICATION, RECORD_ENVELOPE, RESOURCE_IPTC, TITLE, UTF8_MARK, blocks,
};
use crate::files::lossless;

/// 8BIM resource of the IPTC digest (an MD5 of the IPTC data): we cannot update it, and a
/// wrong digest is worse than none, so it is dropped.
const RESOURCE_DIGEST: u16 = 0x0425;
/// A dataset longer than this does not fit the normal (2 byte) size field.
const DATASET_LIMIT: usize = 0x8000;
/// The most an APP13 segment can hold after its 2 byte length.
const SEGMENT_LIMIT: usize = 65_533;

/// How the new keywords meet the old ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeywordMode {
    /// Append the new ones that are not there yet.
    Add,
    Replace,
}

/// What to change. `None`: the field stays as it is. `Some("")`: the field is removed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IptcEdit {
    pub title: Option<String>,
    pub caption: Option<String>,
    pub keywords: Option<(Vec<String>, KeywordMode)>,
    pub byline: Option<String>,
    pub copyright: Option<String>,
}

/// Why a file was not changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Skip {
    NotJpeg,
    /// Nothing would change (or there is nothing to write into a file without IPTC).
    Unchanged,
    /// A dataset or the whole segment would not fit.
    TooLong,
    /// The existing IPTC data could not be read completely (broken tail, several
    /// segments): rewriting from a partial picture would lose data, so the file stays.
    Incomplete,
}

/// The new file and what undoes the change.
#[derive(Debug, PartialEq, Eq)]
pub struct Written {
    pub bytes: Vec<u8>,
    /// The whole APP13 segment as it was (None: there was none, undo removes the new one).
    pub old_segment: Option<Vec<u8>>,
}

/// Splits a keyword text at "," and ";", trims, drops empties and duplicates (first stays).
pub fn parse_keywords(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for word in text.split([',', ';']) {
        let word = word.trim();
        if !word.is_empty() && !out.iter().any(|w| w == word) {
            out.push(word.to_owned());
        }
    }
    out
}

/// A resource block: `header` (8BIM, id, name) without size, then size, data, padding.
fn push_block(out: &mut Vec<u8>, header: &[u8], data: &[u8]) {
    out.extend_from_slice(header);
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(data);
    if data.len() % 2 == 1 {
        out.push(0);
    }
}

/// The resource data with the 0x0404 block replaced by `iim` (appended if missing) and the
/// digest block removed. Everything else stays byte for byte.
fn rebuild_resources(res: &[u8], iim: &[u8]) -> Vec<u8> {
    let (list, tail) = blocks(res);
    let mut out = Vec::with_capacity(res.len() + iim.len() + 16);
    let mut placed = false;
    for b in &list {
        match b.id {
            RESOURCE_DIGEST => {}
            RESOURCE_IPTC if !placed => {
                // The block's own header (with its name) stays.
                push_block(&mut out, &res[b.start..b.data_at - 4], iim);
                placed = true;
            }
            _ => out.extend_from_slice(&res[b.start..b.end]),
        }
    }
    if !placed {
        push_block(&mut out, b"8BIM\x04\x04\0\0", iim);
    }
    out.extend_from_slice(&res[tail..]);
    out
}

/// Where the Photoshop APP13 segment of `jpeg` is: the first one with an IPTC block, else
/// the first Photoshop one.
fn find_segment(jpeg: &[u8]) -> Option<std::ops::Range<usize>> {
    let base = jpeg.as_ptr() as usize;
    let mut first = None;
    for (marker, seg) in lossless::segments(jpeg) {
        if marker != 0xED || seg.len() < 4 + PHOTOSHOP.len() || !seg[4..].starts_with(PHOTOSHOP) {
            continue;
        }
        let at = seg.as_ptr() as usize - base;
        let range = at..at + seg.len();
        let (list, _) = blocks(&seg[4 + PHOTOSHOP.len()..]);
        if list.iter().any(|b| b.id == RESOURCE_IPTC) {
            return Some(range);
        }
        first.get_or_insert(range);
    }
    first
}

/// Where a new APP13 goes: right after the last of the leading APP0 / APP1 segments.
fn insert_position(jpeg: &[u8]) -> usize {
    let base = jpeg.as_ptr() as usize;
    let mut at = 2;
    for (marker, seg) in lossless::segments(jpeg) {
        if !(0xE0..=0xEF).contains(&marker) {
            break;
        }
        if marker <= 0xE1 {
            at = seg.as_ptr() as usize - base + seg.len();
        }
    }
    at
}

/// A record 2 dataset that holds text (not the binary record version 2:00, the rasterized
/// caption 2:125 or the object preview data 2:200 and up).
fn is_text_dataset(d: &Dataset) -> bool {
    d.record == RECORD_APPLICATION && !matches!(d.number, 0 | 125) && d.number < 200
}

fn latin1_to_utf8(data: &[u8]) -> Vec<u8> {
    data.iter()
        .map(|&b| char::from(b))
        .collect::<String>()
        .into()
}

/// Replaces all the datasets 2:`number` by `values` (none: removes them). The first old one
/// marks the place; without one the values go after the last record 2 dataset.
fn set_values(list: &mut Vec<Dataset>, number: u8, values: Vec<Vec<u8>>) {
    let is = |d: &Dataset| d.record == RECORD_APPLICATION && d.number == number;
    let new = values.into_iter().map(|data| Dataset {
        record: RECORD_APPLICATION,
        number,
        data,
    });
    if !list.iter().any(is) {
        let after = list
            .iter()
            .rposition(|d| d.record == RECORD_APPLICATION)
            .map_or(list.len(), |i| i + 1);
        list.splice(after..after, new);
        return;
    }
    let mut out = Vec::with_capacity(list.len());
    let mut new = Some(new);
    for d in list.drain(..) {
        if is(&d) {
            out.extend(new.take().into_iter().flatten());
        } else {
            out.push(d);
        }
    }
    *list = out;
}

/// The datasets after the edit (see the module doc of M8.5: order kept, 2:00 and 1:90 ensured).
fn edited_datasets(old: Option<&Iptc>, edit: &IptcEdit) -> Result<Vec<Dataset>, Skip> {
    let mut list = old.map(|i| i.datasets.clone()).unwrap_or_default();
    // Old texts are Latin-1 unless 1:90 says UTF-8: convert, as the mark will say UTF-8.
    if old.is_some_and(|i| !i.utf8()) {
        for d in &mut list {
            if is_text_dataset(d) && std::str::from_utf8(&d.data).is_err() {
                d.data = latin1_to_utf8(&d.data);
            }
        }
    }
    // The existing keywords as text, for the "add" mode.
    let old_keywords: Vec<String> = list
        .iter()
        .filter(|d| d.record == RECORD_APPLICATION && d.number == KEYWORDS)
        .map(|d| String::from_utf8_lossy(&d.data).trim().to_owned())
        .filter(|k| !k.is_empty())
        .collect();

    list.retain(|d| !(d.record == RECORD_ENVELOPE && d.number == CHARSET));
    let at = list
        .iter()
        .position(|d| d.record > RECORD_ENVELOPE)
        .unwrap_or(list.len());
    list.insert(
        at,
        Dataset {
            record: RECORD_ENVELOPE,
            number: CHARSET,
            data: UTF8_MARK.to_vec(),
        },
    );
    if !list
        .iter()
        .any(|d| d.record == RECORD_APPLICATION && d.number == 0)
    {
        let at = list
            .iter()
            .position(|d| d.record >= RECORD_APPLICATION)
            .unwrap_or(list.len());
        list.insert(
            at,
            Dataset {
                record: RECORD_APPLICATION,
                number: 0,
                data: vec![0, 2],
            },
        );
    }

    let single = |text: &str| -> Vec<Vec<u8>> {
        let text = text.trim();
        if text.is_empty() {
            vec![]
        } else {
            vec![text.as_bytes().to_vec()]
        }
    };
    let fields = [
        (TITLE, edit.title.as_deref().map(single)),
        (CAPTION, edit.caption.as_deref().map(single)),
        (BYLINE, edit.byline.as_deref().map(single)),
        (COPYRIGHT, edit.copyright.as_deref().map(single)),
        (
            KEYWORDS,
            edit.keywords.as_ref().map(|(new, mode)| {
                let mut all = match mode {
                    KeywordMode::Add => old_keywords.clone(),
                    KeywordMode::Replace => Vec::new(),
                };
                for k in new {
                    if !all.contains(k) {
                        all.push(k.clone());
                    }
                }
                all.into_iter().map(String::into_bytes).collect()
            }),
        ),
    ];
    for (number, values) in fields {
        if let Some(values) = values {
            if values.iter().any(|v| v.len() >= DATASET_LIMIT) {
                return Err(Skip::TooLong);
            }
            set_values(&mut list, number, values);
        }
    }
    Ok(list)
}

/// `jpeg` with the IPTC fields changed.
pub fn rewrite(jpeg: &[u8], edit: &IptcEdit) -> Result<Written, Skip> {
    if !jpeg.starts_with(&[0xFF, 0xD8]) {
        return Err(Skip::NotJpeg);
    }
    let old = Iptc::parse_checked(jpeg).map_err(|Incomplete| Skip::Incomplete)?;
    let datasets = edited_datasets(old.as_ref(), edit)?;
    let nothing = !datasets
        .iter()
        .any(|d| d.record == RECORD_APPLICATION && d.number != 0);
    if old.is_none() && nothing {
        return Err(Skip::Unchanged);
    }
    let iim = Iptc { datasets }.to_iim();
    let place = find_segment(jpeg);
    let payload = match &place {
        Some(r) => rebuild_resources(&jpeg[r.start + 4 + PHOTOSHOP.len()..r.end], &iim),
        None => rebuild_resources(&[], &iim),
    };
    let payload_len = PHOTOSHOP.len() + payload.len();
    if payload_len > SEGMENT_LIMIT {
        return Err(Skip::TooLong);
    }
    let mut seg = vec![0xFF, 0xED];
    seg.extend_from_slice(&((payload_len + 2) as u16).to_be_bytes());
    seg.extend_from_slice(PHOTOSHOP);
    seg.extend_from_slice(&payload);

    let (cut, resume) = match &place {
        Some(r) => (r.start, r.end),
        None => {
            let at = insert_position(jpeg);
            (at, at)
        }
    };
    if place.as_ref().is_some_and(|r| jpeg[r.clone()] == seg[..]) {
        return Err(Skip::Unchanged);
    }
    let mut bytes = Vec::with_capacity(jpeg.len() + seg.len());
    bytes.extend_from_slice(&jpeg[..cut]);
    bytes.extend_from_slice(&seg);
    bytes.extend_from_slice(&jpeg[resume..]);
    Ok(Written {
        bytes,
        old_segment: place.map(|r| jpeg[r].to_vec()),
    })
}

/// Undo of `rewrite`: the old segment back in place, or the created one removed.
pub fn restore(jpeg: &[u8], old_segment: Option<&[u8]>) -> Option<Vec<u8>> {
    let r = find_segment(jpeg)?;
    let mut out = Vec::with_capacity(jpeg.len());
    out.extend_from_slice(&jpeg[..r.start]);
    out.extend_from_slice(old_segment.unwrap_or(&[]));
    out.extend_from_slice(&jpeg[r.end..]);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::meta::iptc::tests::jpeg_with_iptc;

    fn base() -> Vec<u8> {
        crate::files::lossless::tests::quadrants(16, 16, None)
    }

    fn ds(number: u8, data: &[u8]) -> Dataset {
        Dataset {
            record: RECORD_APPLICATION,
            number,
            data: data.to_vec(),
        }
    }

    fn text(s: &str) -> Option<String> {
        Some(s.to_owned())
    }

    /// The bytes from the start of the scan (the image data).
    fn image_data(jpeg: &[u8]) -> &[u8] {
        let at = jpeg.windows(2).position(|w| w == [0xFF, 0xDA]).unwrap();
        &jpeg[at..]
    }

    fn all_fields() -> IptcEdit {
        IptcEdit {
            title: text("Teszt cím – ő"),
            caption: text("Első sor\nMásodik sor"),
            keywords: Some((parse_keywords("alma, körte"), KeywordMode::Replace)),
            byline: text("Teszt Elek"),
            copyright: text("© 2026 Teszt Elek"),
        }
    }

    #[test]
    fn keywords_parse_cleanly() {
        assert_eq!(parse_keywords(" a, b;c ,, a ;  ;d"), ["a", "b", "c", "d"]);
        assert!(parse_keywords(" , ; ").is_empty());
    }

    #[test]
    fn creates_a_segment_after_app0_and_app1_and_reads_back() {
        let jpeg = crate::meta::dates::tests::jpeg_with_dates(
            true,
            None,
            Some("2024:05:01 12:00:00"),
            None,
        );
        let w = rewrite(&jpeg, &all_fields()).unwrap();
        assert_eq!(w.old_segment, None);
        let iptc = Iptc::parse(&w.bytes).unwrap();
        assert!(iptc.utf8());
        assert_eq!(iptc.text(TITLE).unwrap(), "Teszt cím – ő");
        assert_eq!(iptc.text(CAPTION).unwrap(), "Első sor\nMásodik sor");
        assert_eq!(iptc.texts(KEYWORDS), ["alma", "körte"]);
        assert_eq!(iptc.text(BYLINE).unwrap(), "Teszt Elek");
        assert_eq!(iptc.text(COPYRIGHT).unwrap(), "© 2026 Teszt Elek");
        // 1:90 first, then 2:00.
        assert_eq!(
            (iptc.datasets[0].record, iptc.datasets[0].number),
            (1, CHARSET)
        );
        assert_eq!((iptc.datasets[1].record, iptc.datasets[1].number), (2, 0));
        // The APP13 sits right after the EXIF (APP1) segment; the image data is the same.
        let kinds: Vec<u8> = lossless::segments(&w.bytes).iter().map(|s| s.0).collect();
        let app13 = kinds.iter().position(|&m| m == 0xED).unwrap();
        assert!(kinds[app13 - 1] <= 0xE1, "after APP0 / APP1");
        assert_eq!(image_data(&w.bytes), image_data(&jpeg));
        // Undo removes it again, byte for byte.
        assert_eq!(restore(&w.bytes, None).unwrap(), jpeg);
    }

    #[test]
    fn replaces_only_the_iptc_resource() {
        let old = jpeg_with_iptc(
            &base(),
            vec![
                Dataset {
                    record: 1,
                    number: CHARSET,
                    data: UTF8_MARK.to_vec(),
                },
                ds(0, &[0, 4]),
                ds(TITLE, b"old"),
                ds(KEYWORDS, b"a"),
                ds(200, b"unknown"),
                ds(KEYWORDS, b"b"),
            ],
        );
        // Add a digest resource and a resource with a name to the segment by hand.
        let (r, _) = (find_segment(&old).unwrap(), ());
        let mut res = old[r.start + 4 + PHOTOSHOP.len()..r.end].to_vec();
        res.extend_from_slice(b"8BIM\x04\x25\0\0\0\0\0\x03abc\0");
        res.extend_from_slice(b"8BIM\x07\x07\x03xyz\0\0\0\x02hi");
        let mut seg = vec![0xFF, 0xED];
        seg.extend_from_slice(&((res.len() + PHOTOSHOP.len() + 2) as u16).to_be_bytes());
        seg.extend_from_slice(PHOTOSHOP);
        seg.extend_from_slice(&res);
        let mut jpeg = old[..r.start].to_vec();
        jpeg.extend_from_slice(&seg);
        jpeg.extend_from_slice(&old[r.end..]);

        let edit = IptcEdit {
            title: text("new"),
            ..Default::default()
        };
        let w = rewrite(&jpeg, &edit).unwrap();
        let iptc = Iptc::parse(&w.bytes).unwrap();
        assert_eq!(iptc.text(TITLE).unwrap(), "new");
        // Unknown dataset, both keywords and their order stay; the version stays [0, 4].
        let numbers: Vec<u8> = iptc.datasets.iter().map(|d| d.number).collect();
        assert_eq!(numbers, [CHARSET, 0, TITLE, KEYWORDS, 200, KEYWORDS]);
        assert_eq!(iptc.datasets[1].data, [0, 4]);
        // Other resources are still there, the digest is gone.
        let r = find_segment(&w.bytes).unwrap();
        let res = &w.bytes[r.start + 4 + PHOTOSHOP.len()..r.end];
        let (list, _) = blocks(res);
        let ids: Vec<u16> = list.iter().map(|b| b.id).collect();
        assert_eq!(ids, [0x03ED, 0x0404, 0x0707]);
        assert!(res.ends_with(b"8BIM\x07\x07\x03xyz\0\0\0\x02hi"));
        assert_eq!(image_data(&w.bytes), image_data(&jpeg));
        // Undo gives the old file back byte for byte (digest included).
        assert_eq!(restore(&w.bytes, w.old_segment.as_deref()).unwrap(), jpeg);
    }

    #[test]
    fn converts_latin1_texts_to_utf8() {
        let old = jpeg_with_iptc(
            &base(),
            vec![ds(CAPTION, b"\xC1rv\xEDz"), ds(BYLINE, b"Kov\xE1cs")],
        );
        let edit = IptcEdit {
            title: text("ő"),
            ..Default::default()
        };
        let iptc = Iptc::parse(&rewrite(&old, &edit).unwrap().bytes).unwrap();
        assert!(iptc.utf8());
        assert_eq!(iptc.text(CAPTION).unwrap(), "Árvíz");
        assert_eq!(iptc.text(BYLINE).unwrap(), "Kovács");
        assert_eq!(iptc.text(TITLE).unwrap(), "ő");
        // The version dataset was missing: it is added at the start of record 2.
        let rec2: Vec<u8> = iptc
            .datasets
            .iter()
            .filter(|d| d.record == 2)
            .map(|d| d.number)
            .collect();
        assert_eq!(rec2[0], 0);
    }

    #[test]
    fn keywords_add_and_replace() {
        let old = jpeg_with_iptc(
            &base(),
            vec![
                Dataset {
                    record: 1,
                    number: CHARSET,
                    data: UTF8_MARK.to_vec(),
                },
                ds(0, &[0, 2]),
                ds(KEYWORDS, b"a"),
                ds(KEYWORDS, b"b"),
            ],
        );
        let kw = |s, mode| IptcEdit {
            keywords: Some((parse_keywords(s), mode)),
            ..Default::default()
        };
        let add = rewrite(&old, &kw("b, c", KeywordMode::Add)).unwrap();
        assert_eq!(
            Iptc::parse(&add.bytes).unwrap().texts(KEYWORDS),
            ["a", "b", "c"]
        );
        let rep = rewrite(&old, &kw("b, c", KeywordMode::Replace)).unwrap();
        assert_eq!(Iptc::parse(&rep.bytes).unwrap().texts(KEYWORDS), ["b", "c"]);
        // Removing all keywords with an empty list.
        let none = rewrite(&old, &kw("", KeywordMode::Replace)).unwrap();
        assert!(Iptc::parse(&none.bytes).unwrap().texts(KEYWORDS).is_empty());
        // Adding what is there already changes nothing.
        assert_eq!(
            rewrite(&old, &kw("a", KeywordMode::Add)),
            Err(Skip::Unchanged)
        );
    }

    #[test]
    fn keeps_valid_utf8_and_binary_datasets_without_the_charset_mark() {
        let utf8_title = "Árvíztűrő".as_bytes();
        let binary = [0xFF, 0xFE, 0x80];
        let old = jpeg_with_iptc(
            &base(),
            vec![
                ds(0, &[0, 2]),
                ds(TITLE, utf8_title),
                ds(CAPTION, b"\xC1rv\xEDz"), // Latin-1
                ds(125, &binary),
                ds(202, &binary),
            ],
        );
        // No 1:90 yet: valid UTF-8 reads as UTF-8, the rest as Latin-1.
        let before = Iptc::parse(&old).unwrap();
        assert_eq!(before.text(TITLE).unwrap(), "Árvíztűrő");
        assert_eq!(before.text(CAPTION).unwrap(), "Árvíz");
        let edit = IptcEdit {
            byline: text("Elek"),
            ..Default::default()
        };
        let w = rewrite(&old, &edit).unwrap();
        let iptc = Iptc::parse(&w.bytes).unwrap();
        assert!(iptc.utf8(), "the mark is written with the UTF-8 texts");
        let data = |n: u8| {
            iptc.datasets
                .iter()
                .find(|d| d.record == RECORD_APPLICATION && d.number == n)
                .unwrap()
                .data
                .clone()
        };
        assert_eq!(data(TITLE), utf8_title, "not converted twice");
        assert_eq!(data(CAPTION), "Árvíz".as_bytes());
        assert_eq!(data(125), binary, "binary datasets stay as they are");
        assert_eq!(data(202), binary);
    }

    /// `base` with an APP13 whose IPTC resource holds exactly `iim`.
    fn jpeg_with_raw_iim(iim: &[u8]) -> Vec<u8> {
        let mut body = PHOTOSHOP.to_vec();
        body.extend_from_slice(b"8BIM\x04\x04\0\0");
        body.extend_from_slice(&(iim.len() as u32).to_be_bytes());
        body.extend_from_slice(iim);
        if iim.len() % 2 == 1 {
            body.push(0);
        }
        let mut out = base();
        let mut seg = vec![0xFF, 0xED];
        seg.extend_from_slice(&((body.len() + 2) as u16).to_be_bytes());
        seg.extend_from_slice(&body);
        out.splice(2..2, seg);
        out
    }

    #[test]
    fn leaves_files_alone_when_the_old_iptc_cannot_be_read_completely() {
        let title = IptcEdit {
            title: text("new"),
            ..Default::default()
        };
        // A dataset cut off at the end of the stream.
        let mut iim = Iptc {
            datasets: vec![ds(0, &[0, 2]), ds(CAPTION, b"keep me")],
        }
        .to_iim();
        iim.extend_from_slice(&[0x1C, 2, 5, 0x7F, 0xFF, b'x']);
        assert_eq!(
            rewrite(&jpeg_with_raw_iim(&iim), &title),
            Err(Skip::Incomplete)
        );
        // Padding zeros after the datasets are fine.
        let mut padded = Iptc {
            datasets: vec![ds(CAPTION, b"ok")],
        }
        .to_iim();
        padded.extend_from_slice(&[0, 0]);
        assert!(rewrite(&jpeg_with_raw_iim(&padded), &title).is_ok());
        // IPTC in two APP13 segments.
        let two = jpeg_with_iptc(
            &jpeg_with_iptc(&base(), vec![ds(CAPTION, b"one")]),
            vec![ds(CAPTION, b"two")],
        );
        assert_eq!(rewrite(&two, &title), Err(Skip::Incomplete));
        // A resource block cut off in the segment.
        let mut broken = jpeg_with_iptc(&base(), vec![ds(CAPTION, b"one")]);
        let at = broken.windows(4).position(|w| w == b"8BIM").unwrap();
        broken[at + 4 + 2 + 2..at + 4 + 2 + 2 + 4].copy_from_slice(&[0xFF; 4]);
        assert_eq!(rewrite(&broken, &title), Err(Skip::Incomplete));
    }

    #[test]
    fn skips_the_odd_cases() {
        // Not a JPEG.
        assert_eq!(rewrite(b"\x89PNG....", &all_fields()), Err(Skip::NotJpeg));
        // Removing a field of a file without IPTC: nothing to create.
        let remove = IptcEdit {
            title: text(" "),
            ..Default::default()
        };
        assert_eq!(rewrite(&base(), &remove), Err(Skip::Unchanged));
        // Too long: one dataset, and the whole segment.
        let big = IptcEdit {
            caption: Some("x".repeat(40_000)),
            ..Default::default()
        };
        assert_eq!(rewrite(&base(), &big), Err(Skip::TooLong));
        let many = IptcEdit {
            keywords: Some((
                (0..7000).map(|i| format!("keyword{i}")).collect(),
                KeywordMode::Replace,
            )),
            ..Default::default()
        };
        assert_eq!(rewrite(&base(), &many), Err(Skip::TooLong));
    }

    #[test]
    fn removing_all_fields_of_an_existing_block_keeps_a_valid_one() {
        let old = jpeg_with_iptc(&base(), vec![ds(TITLE, b"t")]);
        let edit = IptcEdit {
            title: text(""),
            ..Default::default()
        };
        let w = rewrite(&old, &edit).unwrap();
        let iptc = Iptc::parse(&w.bytes).unwrap();
        assert_eq!(iptc.text(TITLE), None);
        assert!(iptc.utf8());
    }
}
