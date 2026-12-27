use super::*;

const HEADER: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";
const EXTENDED: &[u8] = b"http://ns.adobe.com/xmp/extension/\0";

const BOTH: [Option<Mark>; 3] = [Some(Mark::Favourite), Some(Mark::Rejected), None];
const PADDING_MIN: usize = 2048;
const FAV: Option<Mark> = Some(Mark::Favourite);
const REJ: Option<Mark> = Some(Mark::Rejected);

fn base() -> Vec<u8> {
    crate::files::lossless::tests::quadrants(16, 16, None)
}

fn segment(marker: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = vec![0xFF, marker];
    out.extend_from_slice(&((payload.len() + 2) as u16).to_be_bytes());
    out.extend_from_slice(payload);
    out
}

fn xmp(packet: &str) -> Vec<u8> {
    segment(0xE1, &[HEADER, packet.as_bytes()].concat())
}

fn extended() -> Vec<u8> {
    segment(0xE1, &[EXTENDED, b"0123456789 part"].concat())
}

fn mpf() -> Vec<u8> {
    segment(0xE2, b"MPF\0MM\0*\0\0\0\x08 offsets")
}

fn exif() -> Vec<u8> {
    segment(0xE1, b"Exif\0\0MM\0*\0\0\0\x08\0\0\0\0\0\0")
}

/// `base` with these segments right after SOI.
fn jpeg_with(segments: &[Vec<u8>]) -> Vec<u8> {
    let base = base();
    let mut out = base[..2].to_vec();
    for s in segments {
        out.extend_from_slice(s);
    }
    out.extend_from_slice(&base[2..]);
    out
}

/// A packet with `body` inside rdf:RDF and `pad` bytes of padding.
fn packet_with(body: &str, pad: usize) -> String {
    format!(
        "<?xpacket begin=\"\u{FEFF}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n\
         <x:xmpmeta xmlns:x=\"adobe:ns:meta/\" x:xmptk=\"Other 1.0\">\n\
         <rdf:RDF xmlns:rdf=\"{NS_RDF}\">{body}</rdf:RDF>\n\
         </x:xmpmeta>{}<?xpacket end=\"w\"?>",
        super::padding(pad)
    )
}

fn packet(body: &str) -> String {
    packet_with(body, 200)
}

fn description(attributes: &str, children: &str) -> String {
    format!(
        "<rdf:Description rdf:about=\"\" xmlns:xmp=\"{NS_XMP}\" {attributes}>{children}\
         </rdf:Description>"
    )
}

/// The start and end of each segment before the scan.
fn segment_ranges(jpeg: &[u8]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut i = 2;
    while i + 4 <= jpeg.len() && jpeg[i] == 0xFF && jpeg[i + 1] != 0xDA {
        let end = i + 2 + usize::from(u16::from_be_bytes([jpeg[i + 2], jpeg[i + 3]]));
        out.push((i, end.min(jpeg.len())));
        i = end;
    }
    out
}

fn is_main(jpeg: &[u8], (start, end): (usize, usize)) -> bool {
    jpeg[start + 1] == 0xE1 && jpeg[start + 4..end].starts_with(HEADER)
}

/// Everything but the main XMP segment: the other segments and the image data.
fn without_xmp(jpeg: &[u8]) -> Vec<u8> {
    let mut out = jpeg.to_vec();
    for r in segment_ranges(jpeg).into_iter().rev() {
        if is_main(jpeg, r) {
            out.drain(r.0..r.1);
        }
    }
    out
}

fn main_packet(jpeg: &[u8]) -> Option<String> {
    let r = segment_ranges(jpeg)
        .into_iter()
        .find(|&r| is_main(jpeg, r))?;
    Some(String::from_utf8(jpeg[r.0 + 4 + HEADER.len()..r.1].to_vec()).unwrap())
}

/// Writes, and checks everything that must hold after any write: the mark reads back, the
/// rest of the file is untouched and undo restores it byte for byte.
fn mark_checked(jpeg: &[u8], mark: Option<Mark>) -> Vec<u8> {
    match write_jpeg(jpeg, mark).unwrap() {
        Written::Unchanged => jpeg.to_vec(),
        Written::Changed { bytes, undo } => {
            assert_eq!(read_jpeg(&bytes).mark(), mark);
            assert_ne!(read_jpeg(&bytes), Found::Unreadable);
            assert_eq!(without_xmp(&bytes), without_xmp(jpeg), "the rest changed");
            assert_eq!(undo_jpeg(&bytes, &undo).as_deref(), Some(jpeg), "undo");
            bytes
        }
    }
}

/// Every change of mark, one after the other.
fn cycle(jpeg: &[u8]) {
    let mut now = jpeg.to_vec();
    for mark in [FAV, REJ, None, REJ, FAV, None] {
        now = mark_checked(&now, mark);
        assert_eq!(read_jpeg(&now).mark(), mark);
    }
}

fn changed(jpeg: &[u8], mark: Option<Mark>) -> (Vec<u8>, Undo) {
    match write_jpeg(jpeg, mark).unwrap() {
        Written::Changed { bytes, undo } => (bytes, undo),
        Written::Unchanged => panic!("expected a change"),
    }
}

#[test]
fn rating_texts_map_to_marks() {
    for text in ["1", "3", "5", " 4 ", "5.0", "+2"] {
        assert_eq!(Mark::from_rating(text), FAV, "{text}");
    }
    for text in ["-1", "-1.0", "-5"] {
        assert_eq!(Mark::from_rating(text), REJ, "{text}");
    }
    for text in ["0", "", "x", "NaN", "inf", "-inf", "6", "0.5", "-0.5"] {
        assert_eq!(Mark::from_rating(text), None, "{text}");
    }
}

#[test]
fn creates_a_segment_and_removes_it_again() {
    let jpeg = base();
    assert_eq!(read_jpeg(&jpeg), Found::Nothing);
    assert_eq!(write_jpeg(&jpeg, None), Ok(Written::Unchanged));
    for mark in [FAV, REJ] {
        let marked = mark_checked(&jpeg, mark);
        assert_eq!(read_jpeg(&marked), Found::Rating(mark));
        assert!(main_packet(&marked).unwrap().len() > PADDING_MIN);
        // Unmarking removes our whole segment.
        assert_eq!(mark_checked(&marked, None), jpeg);
    }
}

#[test]
fn remarking_keeps_the_length() {
    let favourite = mark_checked(&base(), FAV);
    let rejected = mark_checked(&favourite, REJ);
    assert_eq!(rejected.len(), favourite.len());
    let again = mark_checked(&rejected, FAV);
    assert_eq!(again, favourite);

    // Padding of a foreign packet absorbs an added and a removed property.
    let jpeg = jpeg_with(&[xmp(&packet(&description("", "")))]);
    let marked = mark_checked(&jpeg, FAV);
    assert_eq!(marked.len(), jpeg.len());
    assert_eq!(mark_checked(&marked, None).len(), jpeg.len());
    cycle(&jpeg);
}

#[test]
fn goes_after_app0_and_exif_and_before_mpf() {
    let app0 = segment(0xE0, b"JFIF\0\x01\x02\0\0\x01\0\x01\0\0");
    let icc = segment(0xE2, b"ICC_PROFILE\0\x01\x01 data");
    let plain = base();
    // The quadrant picture may bring its own APP0: build from the segments alone.
    for segments in [
        vec![app0.clone(), exif(), icc.clone(), mpf()],
        vec![app0.clone(), mpf()],
        vec![exif(), mpf(), app0.clone()],
        vec![mpf()],
    ] {
        let jpeg = jpeg_with(&segments);
        let marked = mark_checked(&jpeg, FAV);
        let ranges = segment_ranges(&marked);
        let at = ranges.iter().position(|&r| is_main(&marked, r)).unwrap();
        let mpf_at = ranges
            .iter()
            .position(|&(s, e)| marked[s + 4..e].starts_with(b"MPF\0"))
            .unwrap();
        assert!(at < mpf_at, "XMP after MPF");
        if at + 1 < ranges.len() {
            let next = &marked[ranges[at + 1].0 + 4..ranges[at + 1].1];
            assert!(!next.starts_with(b"Exif"), "XMP before Exif");
        }
    }
    cycle(&plain);
}

#[test]
fn attribute_form_keeps_quotes_and_other_bytes() {
    for quote in ['"', '\''] {
        let body = description(
            &format!("xmp:CreatorTool='A &amp; &quot;B&quot;' xmp:Rating = {quote}3{quote}"),
            "",
        );
        let jpeg = jpeg_with(&[xmp(&packet(&body))]);
        assert_eq!(read_jpeg(&jpeg), Found::Rating(FAV));
        let marked = mark_checked(&jpeg, REJ);
        assert_eq!(marked.len(), jpeg.len());
        let text = main_packet(&marked).unwrap();
        assert!(
            text.contains(&format!("xmp:Rating = {quote}-1{quote}")),
            "{text}"
        );
        assert!(text.contains("A &amp; &quot;B&quot;"));
        let unmarked = mark_checked(&jpeg, None);
        let text = main_packet(&unmarked).unwrap();
        assert!(!text.contains("Rating"));
        assert!(text.contains("A &amp; &quot;B&quot;'>"), "{text}");
        cycle(&jpeg);
    }
}

#[test]
fn element_form() {
    for element in [
        "\n <xmp:Rating>3</xmp:Rating>\n",
        "<xmp:Rating> <![CDATA[3]]> </xmp:Rating >",
        "<xmp:Rating xml:lang=\"x\">3</xmp:Rating>",
    ] {
        let jpeg = jpeg_with(&[xmp(&packet(&description("", element)))]);
        assert_eq!(read_jpeg(&jpeg), Found::Rating(FAV), "{element}");
        let marked = mark_checked(&jpeg, REJ);
        assert!(main_packet(&marked).unwrap().contains(">-1</xmp:Rating"));
        let unmarked = mark_checked(&jpeg, None);
        assert!(!main_packet(&unmarked).unwrap().contains("Rating"));
        cycle(&jpeg);
    }
    for empty in [
        "<xmp:Rating/>",
        "<xmp:Rating />",
        "<xmp:Rating></xmp:Rating>",
    ] {
        let jpeg = jpeg_with(&[xmp(&packet(&description("", empty)))]);
        assert_eq!(read_jpeg(&jpeg), Found::Rating(None), "{empty}");
        assert_eq!(write_jpeg(&jpeg, None), Ok(Written::Unchanged));
        let marked = mark_checked(&jpeg, FAV);
        let text = main_packet(&marked).unwrap();
        assert!(text.contains(">5</xmp:Rating>"), "{text}");
    }
    // A structured value is not ours to flatten.
    for odd in [
        "<xmp:Rating><rdf:value>3</rdf:value></xmp:Rating>",
        "<xmp:Rating>3<!-- note --></xmp:Rating>",
    ] {
        let jpeg = jpeg_with(&[xmp(&packet(&description("", odd)))]);
        assert_eq!(read_jpeg(&jpeg), Found::Unreadable, "{odd}");
        assert_eq!(write_jpeg(&jpeg, FAV), Err(Refused::Unreadable));
    }
}

#[test]
fn matches_by_namespace_not_by_prefix() {
    // Another prefix for the XMP namespace.
    let body = format!("<rdf:Description xmlns:xap=\"{NS_XMP}\" xap:Rating=\"2\"/>");
    let jpeg = jpeg_with(&[xmp(&packet(&body))]);
    assert_eq!(read_jpeg(&jpeg), Found::Rating(FAV));
    assert!(
        main_packet(&mark_checked(&jpeg, REJ))
            .unwrap()
            .contains("xap:Rating=\"-1\"")
    );
    cycle(&jpeg);

    // The prefix in scope is reused when adding.
    let body = format!("<rdf:Description xmlns:xap=\"{NS_XMP}\" xap:CreatorTool=\"t\"\n  />");
    let jpeg = jpeg_with(&[xmp(&packet(&body))]);
    let text = main_packet(&mark_checked(&jpeg, FAV)).unwrap();
    assert!(
        text.contains("xap:CreatorTool=\"t\" xap:Rating=\"5\"\n  />"),
        "{text}"
    );

    // "xmp" and "xmp1" bound to something else: neither read nor reused.
    let body = "<rdf:Description xmlns:xmp=\"urn:a\" xmlns:xmp1=\"urn:b\" xmp:Rating=\"3\"/>";
    let jpeg = jpeg_with(&[xmp(&packet(body))]);
    assert_eq!(read_jpeg(&jpeg), Found::Nothing);
    let text = main_packet(&mark_checked(&jpeg, REJ)).unwrap();
    assert!(text.contains("xmp:Rating=\"3\""));
    assert!(
        text.contains(&format!("xmlns:xmp2=\"{NS_XMP}\" xmp2:Rating=\"-1\"")),
        "{text}"
    );
    cycle(&jpeg);
}

#[test]
fn only_top_level_ratings_count() {
    let nested = description(
        "",
        "<xmp:History><rdf:Description xmp:Rating=\"3\"><xmp:Rating>4</xmp:Rating>\
         </rdf:Description></xmp:History>",
    );
    let jpeg = jpeg_with(&[xmp(&packet(&nested))]);
    assert_eq!(read_jpeg(&jpeg), Found::Nothing);
    let marked = mark_checked(&jpeg, REJ);
    let text = main_packet(&marked).unwrap();
    assert!(text.contains("<rdf:Description xmp:Rating=\"3\"><xmp:Rating>4</xmp:Rating>"));
    cycle(&jpeg);
}

#[test]
fn several_descriptions() {
    let body = format!(
        "<rdf:Description rdf:about=\"\" xmlns:dc=\"urn:dc\" dc:title=\"a>b\"/>{}",
        description("xmp:Rating=\"4\"", "")
    );
    let jpeg = jpeg_with(&[xmp(&packet(&body))]);
    assert_eq!(read_jpeg(&jpeg), Found::Rating(FAV));
    cycle(&jpeg);

    let two = format!(
        "{}{}",
        description("xmp:Rating=\"4\"", ""),
        description("", "<xmp:Rating>4</xmp:Rating>")
    );
    let jpeg = jpeg_with(&[xmp(&packet(&two))]);
    assert_eq!(read_jpeg(&jpeg), Found::Unreadable);
    for mark in BOTH {
        assert_eq!(write_jpeg(&jpeg, mark), Err(Refused::Unreadable));
    }
}

#[test]
fn keeps_other_programs_stars() {
    for stars in ["1", "2", "3", "4"] {
        let body = description(&format!("xmp:Rating=\"{stars}\""), "");
        let jpeg = jpeg_with(&[xmp(&packet(&body))]);
        assert_eq!(write_jpeg(&jpeg, FAV), Ok(Written::Unchanged));
        // Rejecting and undoing brings the stars back.
        let (bytes, undo) = changed(&jpeg, REJ);
        assert_eq!(undo_jpeg(&bytes, &undo).unwrap(), jpeg);
    }
}

#[test]
fn lightroom_and_bridge_style_data() {
    let body = format!(
        "\n  <rdf:Description rdf:about=\"\"\n    xmlns:xmp=\"{NS_XMP}\"\n    \
         xmlns:crs=\"http://ns.adobe.com/camera-raw-settings/1.0/\"\n    \
         xmlns:dc=\"http://purl.org/dc/elements/1.1/\"\n   xmp:ModifyDate=\"2020-01-01T10:00:00\"\n   \
         xmp:Rating=\"3\"\n   xmp:Label=\"Piros\"\n   crs:Exposure2012=\"+0.50\">\n   \
         <dc:subject><rdf:Bag><rdf:li>\u{e1}rv\u{ed}z &#38; t\u{171}z</rdf:li></rdf:Bag></dc:subject>\n  \
         </rdf:Description>\n "
    );
    let jpeg = jpeg_with(&[exif(), xmp(&packet_with(&body, 2000))]);
    assert_eq!(read_jpeg(&jpeg), Found::Rating(FAV));
    let marked = mark_checked(&jpeg, REJ);
    assert_eq!(marked.len(), jpeg.len());
    let (old, new) = (main_packet(&jpeg).unwrap(), main_packet(&marked).unwrap());
    // Only the value and one byte of padding differ.
    let cut = |s: &str| {
        s.split("<?xpacket end")
            .next()
            .unwrap()
            .trim_end()
            .to_owned()
    };
    assert_eq!(
        cut(&old).replace("Rating=\"3\"", "Rating=\"-1\""),
        cut(&new)
    );
    cycle(&jpeg);
}

#[test]
fn extended_xmp_is_never_touched() {
    let main = xmp(&packet(&description("", "")));
    let jpeg = jpeg_with(&[extended(), main, extended()]);
    cycle(&jpeg);

    // Our segment next to extended ones: without a main one we refuse.
    let orphan = jpeg_with(&[extended()]);
    assert_eq!(read_jpeg(&orphan), Found::Unreadable);
    for mark in BOTH {
        assert_eq!(write_jpeg(&orphan, mark), Err(Refused::Unreadable));
    }
}

#[test]
fn refuses_what_it_cannot_read_safely() {
    let good = packet(&description("xmp:Rating=\"3\"", ""));
    let bad_xml = good.replace("</rdf:RDF>", "");
    let dtd = format!("<!DOCTYPE x [<!ENTITY a \"b\">]>{}", description("", ""));
    let two_rdf = format!("<a xmlns:rdf=\"{NS_RDF}\"><rdf:RDF/><rdf:RDF/></a>");
    let utf16: Vec<u8> = [0xFF, 0xFE]
        .into_iter()
        .chain(good.encode_utf16().flat_map(u16::to_le_bytes))
        .collect();
    let utf32: Vec<u8> = good
        .chars()
        .flat_map(|c| u32::from(c).to_be_bytes())
        .collect();
    let mut not_utf8 = good.clone().into_bytes();
    let at = good.find("Other").unwrap();
    not_utf8[at] = 0xC1;
    let cases: [&[u8]; 6] = [
        bad_xml.as_bytes(),
        dtd.as_bytes(),
        two_rdf.as_bytes(),
        &utf16,
        &utf32,
        &not_utf8,
    ];
    for case in cases {
        let jpeg = jpeg_with(&[segment(0xE1, &[HEADER, case].concat())]);
        assert_eq!(read_jpeg(&jpeg), Found::Unreadable);
        for mark in BOTH {
            assert_eq!(write_jpeg(&jpeg, mark), Err(Refused::Unreadable));
        }
        assert_eq!(read_sidecar(case), Found::Unreadable);
        assert_eq!(write_sidecar(Some(case), FAV), Err(Refused::Unreadable));
    }
    let two = jpeg_with(&[xmp(&good), xmp(&good)]);
    assert_eq!(read_jpeg(&two), Found::Unreadable);
    assert_eq!(write_jpeg(&two, REJ), Err(Refused::Unreadable));
}

#[test]
fn refuses_without_a_place_for_the_rating() {
    let self_closing = format!("<rdf:RDF xmlns:rdf=\"{NS_RDF}\"/>");
    let no_description = packet("");
    let no_rdf = "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"/>";
    for text in [self_closing.as_str(), &no_description, no_rdf] {
        let jpeg = jpeg_with(&[xmp(text)]);
        assert_eq!(read_jpeg(&jpeg), Found::Nothing);
        assert_eq!(write_jpeg(&jpeg, FAV), Err(Refused::NoPlace));
        assert_eq!(write_jpeg(&jpeg, None), Ok(Written::Unchanged));
    }
}

#[test]
fn broken_jpeg_structure() {
    assert_eq!(write_jpeg(b"\x89PNG", FAV), Err(Refused::NotJpeg));
    assert_eq!(read_jpeg(b"\x89PNG"), Found::Nothing);
    let text = packet(&description("xmp:Rating=\"3\"", ""));
    let mut filled = jpeg_with(&[xmp(&text)]);
    filled.insert(2, 0xFF);
    assert_eq!(read_jpeg(&filled), Found::Rating(FAV));
    assert_eq!(write_jpeg(&filled, REJ), Err(Refused::Broken));
    for bytes in [
        &b"\xFF\xD8"[..],
        b"\xFF\xD8\xFF\xE1\x00\x00rest",
        b"\xFF\xD8\xFF\xD9",
        b"\xFF\xD8garbage",
    ] {
        assert_eq!(write_jpeg(bytes, FAV), Err(Refused::Broken), "{bytes:?}");
    }
}

/// A packet of exactly `len` bytes.
fn sized_packet(attributes: &str, pad: usize, len: usize) -> String {
    let make = |fill: usize| {
        let attributes = format!("{attributes} xmp:Label=\"{}\"", "a".repeat(fill));
        packet_with(&description(&attributes, ""), pad)
    };
    let text = make(len - make(0).len());
    assert_eq!(text.len(), len);
    text
}

#[test]
fn full_segment() {
    let limit = 65_533 - HEADER.len();
    // No room at all: adding does not fit, a change of the same length does.
    let jpeg = jpeg_with(&[xmp(&sized_packet("", 0, limit))]);
    assert_eq!(write_jpeg(&jpeg, FAV), Err(Refused::TooLong));
    let jpeg = jpeg_with(&[xmp(&sized_packet("xmp:Rating=\"5\"", 0, limit))]);
    assert_eq!(write_jpeg(&jpeg, REJ), Err(Refused::TooLong));
    let jpeg = jpeg_with(&[xmp(&sized_packet("xmp:Rating=\"-1\"", 0, limit))]);
    mark_checked(&jpeg, FAV);

    // Not enough padding: grows, but only up to the limit.
    let jpeg = jpeg_with(&[xmp(&sized_packet("", 3, limit - 500))]);
    let marked = mark_checked(&jpeg, FAV);
    assert_eq!(main_packet(&marked).unwrap().len(), limit);
    // With room to spare it gets the usual free space.
    let jpeg = jpeg_with(&[xmp(&sized_packet("", 3, 1000))]);
    let marked = mark_checked(&jpeg, FAV);
    assert!(marked.len() > jpeg.len() + 2000 && marked.len() < jpeg.len() + 2100);
    assert_eq!(mark_checked(&marked, REJ).len(), marked.len());
}

#[test]
fn packet_without_trailer_and_with_trailing_nul() {
    let bare = format!(
        "<rdf:RDF xmlns:rdf=\"{NS_RDF}\">{}</rdf:RDF>",
        description("", "")
    );
    let jpeg = jpeg_with(&[xmp(&bare)]);
    let marked = mark_checked(&jpeg, FAV);
    assert_eq!(mark_checked(&marked, REJ).len(), marked.len());
    cycle(&jpeg);

    let jpeg = jpeg_with(&[xmp(&format!("{}\0", packet(&description("", ""))))]);
    let marked = mark_checked(&jpeg, FAV);
    assert!(main_packet(&marked).unwrap().ends_with("?>\0"));
    cycle(&jpeg);
}

#[test]
fn behind_mpf_only_equal_length() {
    // Enough padding: replaced at the same length.
    let jpeg = jpeg_with(&[mpf(), xmp(&packet(&description("", "")))]);
    let marked = mark_checked(&jpeg, FAV);
    assert_eq!(marked.len(), jpeg.len());
    cycle(&jpeg);
    // Not enough: refused.
    let tight = jpeg_with(&[mpf(), xmp(&packet_with(&description("", ""), 0))]);
    assert_eq!(write_jpeg(&tight, FAV), Err(Refused::Mpf));
    // The same in front of MPF may grow.
    let front = jpeg_with(&[xmp(&packet_with(&description("", ""), 0)), mpf()]);
    mark_checked(&front, FAV);
    // Our own segment behind MPF is not removed, only the property, at the same length.
    let own = main_packet(&mark_checked(&base(), FAV)).unwrap();
    let jpeg = jpeg_with(&[mpf(), xmp(&own)]);
    let unmarked = mark_checked(&jpeg, None);
    assert_eq!(unmarked.len(), jpeg.len());
    assert!(main_packet(&unmarked).is_some());
}

#[test]
fn own_segment_with_foreign_content_stays() {
    let marked = mark_checked(&base(), FAV);
    let own = main_packet(&marked).unwrap();
    for other in [
        own.replace("xmp:Rating", "xmp:Label=\"x\" xmp:Rating"),
        own.replace("</rdf:RDF>", "<!-- c --></rdf:RDF>"),
        own.replace("Rust-View XMP", "Someone Else"),
    ] {
        let jpeg = jpeg_with(&[xmp(&other)]);
        let unmarked = mark_checked(&jpeg, None);
        assert!(main_packet(&unmarked).is_some());
    }
    // Extended segments next to it: the main one stays too.
    let jpeg = jpeg_with(&[xmp(&own), extended()]);
    let unmarked = mark_checked(&jpeg, None);
    assert_ne!(read_jpeg(&unmarked), Found::Unreadable);
}

#[test]
fn undo_survives_other_changes_and_refuses_foreign_xmp() {
    let comment = segment(0xFE, b"added later");
    let with_comment = |jpeg: &[u8]| {
        let mut out = jpeg.to_vec();
        out.splice(2..2, comment.clone());
        out
    };
    let cases = [
        // Created, changed and removed.
        (base(), FAV),
        (
            jpeg_with(&[exif(), xmp(&packet(&description("xmp:Rating=\"3\"", "")))]),
            REJ,
        ),
        (mark_checked(&jpeg_with(&[exif()]), FAV), None),
        (mark_checked(&base(), FAV), None),
    ];
    for (jpeg, mark) in cases {
        let (bytes, undo) = changed(&jpeg, mark);
        let restored = undo_jpeg(&with_comment(&bytes), &undo).unwrap();
        assert_eq!(read_jpeg(&restored), read_jpeg(&jpeg));
        assert_eq!(main_packet(&restored), main_packet(&jpeg));
        assert_eq!(restored.len(), jpeg.len() + comment.len());

        // Another program changed or added XMP: hands off.
        let foreign = jpeg_with(&[xmp(&packet(&description("xmp:Rating=\"2\"", "")))]);
        assert_eq!(undo_jpeg(&foreign, &undo), None);
        // Already undone.
        if mark.is_some() {
            assert_eq!(undo_jpeg(&jpeg, &undo), None);
        }
    }
}

#[test]
fn truncated_at_every_length() {
    let text = packet(&description("xmp:Rating=\"3\"", ""));
    let jpeg = jpeg_with(&[exif(), xmp(&text), extended(), mpf()]);
    let marked = mark_checked(&base(), REJ);
    let (_, undo) = changed(&base(), REJ);
    for full in [&jpeg, &marked] {
        let scan = segment_ranges(full).last().unwrap().1;
        for len in 0..=full.len() {
            let head = &full[..len];
            let found = read_jpeg(head);
            if len >= scan {
                assert_eq!(found, read_jpeg(full));
            }
            for mark in BOTH {
                let result = write_jpeg(head, mark);
                if len < scan + 2 {
                    assert!(result.is_err(), "length {len}");
                }
            }
            let _ = undo_jpeg(head, &undo);
            read_sidecar(head);
            let _ = write_sidecar(Some(head), FAV);
        }
    }
    for len in 0..text.len() {
        let cut = &text.as_bytes()[..len];
        let _ = write_sidecar(Some(cut), FAV);
        let jpeg = jpeg_with(&[segment(0xE1, &[HEADER, cut].concat())]);
        let _ = write_jpeg(&jpeg, FAV);
    }
}

#[test]
fn damaged_bytes_never_panic() {
    let jpeg = mark_checked(&jpeg_with(&[exif(), mpf()]), FAV);
    let end = segment_ranges(&jpeg).last().unwrap().1;
    for at in 0..end {
        for value in [0, 1, b'<', b'>', b'"', b'/', 0x80, 0xFF] {
            let mut bad = jpeg.clone();
            bad[at] = value;
            read_jpeg(&bad);
            for mark in BOTH {
                let _ = write_jpeg(&bad, mark);
            }
        }
    }
}

fn written(result: Result<Sidecar, Refused>) -> Vec<u8> {
    match result.unwrap() {
        Sidecar::Write(bytes) => bytes,
        other => panic!("expected new bytes, got {other:?}"),
    }
}

#[test]
fn sidecar_new_and_removed() {
    assert_eq!(write_sidecar(None, None), Ok(Sidecar::Unchanged));
    for mark in [FAV, REJ] {
        let file = written(write_sidecar(None, mark));
        assert_eq!(read_sidecar(&file), Found::Rating(mark));
        assert_eq!(write_sidecar(Some(&file), mark), Ok(Sidecar::Unchanged));
        assert_eq!(write_sidecar(Some(&file), None), Ok(Sidecar::Delete));
    }
    let file = written(write_sidecar(None, FAV));
    let other = written(write_sidecar(Some(&file), REJ));
    assert_eq!(read_sidecar(&other), Found::Rating(REJ));
    assert_eq!(write_sidecar(Some(b""), FAV), Err(Refused::Unreadable));
}

#[test]
fn sidecar_of_another_program_keeps_its_bytes() {
    let body = description("xmp:Label=\"x\"", "\n <xmp:Rating>2</xmp:Rating>\n");
    let file = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n{}\n",
        packet(&body)
    );
    assert_eq!(read_sidecar(file.as_bytes()), Found::Rating(FAV));
    assert_eq!(
        write_sidecar(Some(file.as_bytes()), FAV),
        Ok(Sidecar::Unchanged)
    );
    let rejected = written(write_sidecar(Some(file.as_bytes()), REJ));
    assert_eq!(
        String::from_utf8(rejected).unwrap(),
        file.replace(">2<", ">-1<")
    );
    // Unmarking never deletes a foreign file.
    let unmarked = written(write_sidecar(Some(file.as_bytes()), None));
    assert_eq!(
        String::from_utf8(unmarked).unwrap(),
        file.replace("\n <xmp:Rating>2</xmp:Rating>", "")
    );
    // A byte order mark in front does not shift the splice.
    let marked = format!("\u{FEFF}{file}");
    let rejected = written(write_sidecar(Some(marked.as_bytes()), REJ));
    assert_eq!(
        String::from_utf8(rejected).unwrap(),
        marked.replace(">2<", ">-1<")
    );
    let huge = vec![b' '; 3 * 1024 * 1024];
    assert_eq!(write_sidecar(Some(&huge), FAV), Err(Refused::TooLong));
}

/// Every kind of edit on a file that starts with a byte order mark lands at the right byte.
#[test]
fn sidecar_with_a_byte_order_mark() {
    let check = |body: &str, mark: Option<Mark>, from: &str, to: &str| {
        let file = format!("\u{FEFF}<?xml version=\"1.0\"?>{}", packet(body));
        assert!(file.contains(from));
        let out = written(write_sidecar(Some(file.as_bytes()), mark));
        assert_eq!(String::from_utf8(out).unwrap(), file.replacen(from, to, 1));
    };
    let attribute = description("xmp:Rating=\"3\"", "");
    check(&attribute, REJ, "\"3\"", "\"-1\"");
    check(&attribute, None, " xmp:Rating=\"3\"", "");
    let element = description("", "<xmp:Rating>3</xmp:Rating>");
    check(&element, REJ, ">3<", ">-1<");
    check(&element, None, "<xmp:Rating>3</xmp:Rating>", "");
    check(
        &description("", "<xmp:Rating/>"),
        FAV,
        "/></rdf",
        ">5</xmp:Rating></rdf",
    );
    check(
        &description("", ""),
        FAV,
        &format!("xmlns:xmp=\"{NS_XMP}\" >"),
        &format!("xmlns:xmp=\"{NS_XMP}\" xmp:Rating=\"5\" >"),
    );
    // Without a declaration before the packet too.
    let file = format!("\u{FEFF}{}", packet(&attribute));
    let out = written(write_sidecar_zero(Some(file.as_bytes())));
    assert_eq!(
        String::from_utf8(out).unwrap(),
        file.replace("\"3\"", "\"0\"")
    );
}

#[test]
fn sidecar_explicit_zero() {
    let new = written(write_sidecar_zero(None));
    assert_eq!(read_sidecar(&new), Found::Rating(None));
    assert_eq!(write_sidecar_zero(Some(&new)), Ok(Sidecar::Unchanged));
    assert_eq!(write_sidecar(Some(&new), None), Ok(Sidecar::Unchanged));
    let marked = written(write_sidecar(Some(&new), FAV));
    assert_eq!(read_sidecar(&marked), Found::Rating(FAV));
    let zero = written(write_sidecar_zero(Some(&marked)));
    assert_eq!(zero, new);
    let foreign = packet(&description("", ""));
    let zero = written(write_sidecar_zero(Some(foreign.as_bytes())));
    assert_eq!(read_sidecar(&zero), Found::Rating(None));
}

/// The local, git ignored pictures from other programs and phones.
#[test]
fn real_pictures() {
    let dir = crate::test_data().join("kepek/jeloles");
    if !dir.is_dir() {
        eprintln!("no {}: skipped", dir.display());
        return;
    }
    let mut seen = 0;
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "jpg") {
            continue;
        }
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let jpeg = std::fs::read(&path).unwrap();
        let found = read_jpeg(&jpeg);
        // ExifTool's two samples hold UTF-16 XMP: left alone.
        if name == "xmp.jpg" || name == "xmp-es-mpf.jpg" {
            assert_eq!(found, Found::Unreadable, "{name}");
            assert_eq!(write_jpeg(&jpeg, FAV), Err(Refused::Unreadable), "{name}");
        } else {
            cycle(&jpeg);
            let marked = mark_checked(&jpeg, FAV);
            // The head up to the image data is enough for reading.
            let head = segment_ranges(&marked).last().unwrap().1;
            assert_eq!(read_jpeg(&marked[..head]).mark(), FAV, "{name}");
            eprintln!("{name}: {found:?}, {} -> {}", jpeg.len(), marked.len());
        }
        seen += 1;
    }
    assert!(seen > 0);
}
