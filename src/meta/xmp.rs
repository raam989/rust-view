//! Favourite / rejected marks, stored as `xmp:Rating` in XMP (an XML based metadata block):
//! in the XMP segment of a JPEG, or in a standalone `.xmp` file.
//!
//! Pure functions on bytes. They edit people's original photos, so whenever in doubt they
//! refuse and leave the bytes alone. The XML is never written out again from the parsed
//! tree: the rating is spliced into the original text, every other byte stays.

mod jpeg;
#[cfg(test)]
mod tests;

pub use jpeg::{Undo, Written, read_jpeg, undo_jpeg, write_jpeg};

use std::ops::Range;

use roxmltree::{Attribute, Document, Node, ParsingOptions};

const NS_XMP: &str = "http://ns.adobe.com/xap/1.0/";
const NS_RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";
const NS_META: &str = "adobe:ns:meta/";
/// `x:xmptk` of the packets we create: only those may be removed as a whole.
const TOOLKIT: &str = "Rust-View XMP";
/// A larger `.xmp` file is left alone.
pub(crate) const SIDECAR_LIMIT: usize = 2 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    Favourite,
    Rejected,
}

impl Mark {
    fn rating(self) -> &'static str {
        match self {
            Mark::Favourite => "5",
            Mark::Rejected => "-1",
        }
    }

    /// The mark a rating text stands for: 1 to 5 stars are a favourite, -1 and below is
    /// rejected, anything else is unmarked.
    pub fn from_rating(text: &str) -> Option<Mark> {
        let value: f64 = text.trim().parse().ok()?;
        if !value.is_finite() {
            None
        } else if (1.0..=5.0).contains(&value) {
            Some(Mark::Favourite)
        } else if value <= -1.0 {
            Some(Mark::Rejected)
        } else {
            None
        }
    }
}

/// What an edit should leave as the rating.
#[derive(Debug, Clone, Copy)]
enum Target {
    Mark(Mark),
    /// An explicit 0: unmarked, and it says so.
    Zero,
    /// No rating at all.
    Remove,
}

impl Target {
    fn mark(self) -> Option<Mark> {
        match self {
            Target::Mark(mark) => Some(mark),
            Target::Zero | Target::Remove => None,
        }
    }

    /// The rating text to write; `None` removes the property.
    fn value(self) -> Option<&'static str> {
        match self {
            Target::Mark(mark) => Some(mark.rating()),
            Target::Zero => Some("0"),
            Target::Remove => None,
        }
    }
}

impl From<Option<Mark>> for Target {
    fn from(mark: Option<Mark>) -> Self {
        mark.map_or(Target::Remove, Target::Mark)
    }
}

/// What reading found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Found {
    /// No XMP, or XMP without a rating.
    Nothing,
    /// There is a rating; `None` is a value that means unmarked (such as 0).
    Rating(Option<Mark>),
    /// There is XMP, but it cannot be read safely.
    Unreadable,
}

impl Found {
    pub fn mark(self) -> Option<Mark> {
        match self {
            Found::Rating(mark) => mark,
            _ => None,
        }
    }
}

/// Why nothing was written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    NotJpeg,
    /// The JPEG structure before the image data is broken, unusual or cut off.
    Broken,
    /// The existing XMP cannot be read safely.
    Unreadable,
    /// The XMP has no place to put a rating into.
    NoPlace,
    /// The result does not fit (64 KB JPEG segment, or a huge `.xmp` file).
    TooLong,
    /// The change would move data that the multi picture (MPF) block points at.
    Mpf,
}

/// What to do with a `.xmp` file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sidecar {
    Unchanged,
    Write(Vec<u8>),
    /// It was our own and holds nothing else any more.
    Delete,
}

/// The XML text of a packet and the NUL bytes some writers put after it.
fn split_text(packet: &[u8]) -> Option<(&str, &str)> {
    let all = std::str::from_utf8(packet).ok()?;
    let text = all.trim_end_matches('\0');
    Some((text, &all[text.len()..]))
}

fn parse(text: &str) -> Option<Document<'_>> {
    let options = ParsingOptions {
        nodes_limit: 200_000,
        ..ParsingOptions::default()
    };
    Document::parse_with_options(text, options).ok()
}

fn is_element(node: &Node, namespace: &str, name: &str) -> bool {
    node.is_element()
        && node.tag_name().namespace() == Some(namespace)
        && node.tag_name().name() == name
}

/// The top level `rdf:Description` elements. `Err`: more than one `rdf:RDF`.
fn descriptions<'a, 'i>(doc: &'a Document<'i>) -> Result<Vec<Node<'a, 'i>>, ()> {
    let root = doc.root_element();
    let mut rdf = std::iter::once(root)
        .chain(root.children())
        .filter(|n| is_element(n, NS_RDF, "RDF"));
    let first = rdf.next();
    if rdf.next().is_some() {
        return Err(());
    }
    Ok(first.map_or_else(Vec::new, |rdf| {
        rdf.children()
            .filter(|n| is_element(n, NS_RDF, "Description"))
            .collect()
    }))
}

enum Place<'a, 'i> {
    Attribute(Attribute<'a, 'i>),
    Element(Node<'a, 'i>),
}

/// The one rating of the document and its value. `Err`: several, or not a plain value.
fn rating<'a, 'i>(doc: &'a Document<'i>) -> Result<Option<(Place<'a, 'i>, String)>, ()> {
    let mut found = Vec::new();
    for description in descriptions(doc)? {
        for a in description.attributes() {
            if a.namespace() == Some(NS_XMP) && a.name() == "Rating" {
                found.push((Place::Attribute(a), a.value().to_owned()));
            }
        }
        for child in description.children() {
            if is_element(&child, NS_XMP, "Rating") {
                if !child.children().all(|n| n.is_text()) {
                    return Err(());
                }
                let value = child.children().filter_map(|n| n.text()).collect();
                found.push((Place::Element(child), value));
            }
        }
    }
    if found.len() > 1 {
        return Err(());
    }
    Ok(found.pop())
}

fn found_in(doc: &Document) -> Found {
    match rating(doc) {
        Ok(Some((_, value))) => Found::Rating(Mark::from_rating(&value)),
        Ok(None) => Found::Nothing,
        Err(()) => Found::Unreadable,
    }
}

fn read_packet(packet: &[u8]) -> Found {
    match split_text(packet).and_then(|(text, _)| parse(text)) {
        Some(doc) => found_in(&doc),
        None => Found::Unreadable,
    }
}

/// `start` moved back over the white space before it.
fn before_space(text: &str, start: usize) -> usize {
    text[..start]
        .trim_end_matches([' ', '\t', '\r', '\n'])
        .len()
}

/// Where the `>` of the start tag beginning at `start` is.
fn tag_end(text: &str, start: usize) -> Option<usize> {
    let mut quote = None;
    for (i, &b) in text.as_bytes().iter().enumerate().skip(start) {
        match quote {
            Some(q) if b == q => quote = None,
            Some(_) => {}
            None if b == b'"' || b == b'\'' => quote = Some(b),
            None if b == b'>' => return Some(i),
            None => {}
        }
    }
    None
}

/// The attribute to add to `description`, with a namespace declaration if needed.
fn new_attribute(description: &Node, value: &str) -> String {
    let in_scope = |p: &str| description.lookup_namespace_uri(Some(p));
    let known = description
        .namespaces()
        .filter_map(|n| n.name())
        .find(|p| in_scope(p) == Some(NS_XMP));
    if let Some(prefix) = known {
        return format!(" {prefix}:Rating=\"{value}\"");
    }
    let mut prefix = "xmp".to_owned();
    let mut n = 0;
    while in_scope(&prefix).is_some() {
        n += 1;
        prefix = format!("xmp{n}");
    }
    format!(" xmlns:{prefix}=\"{NS_XMP}\" {prefix}:Rating=\"{value}\"")
}

/// The part of `text` to replace, and what with, so that the rating is `target`.
/// `None`: it already does.
fn splice(text: &str, target: Target) -> Result<Option<(Range<usize>, String)>, Refused> {
    let doc = parse(text).ok_or(Refused::Unreadable)?;
    let found = rating(&doc).map_err(|()| Refused::Unreadable)?;
    let current = found.as_ref().and_then(|(_, v)| Mark::from_rating(v));
    let done = match target {
        // Any value that means unmarked is as good as our 0.
        Target::Zero => found.is_some() && current.is_none(),
        _ => current == target.mark(),
    };
    if done {
        return Ok(None);
    }
    let change = match (found, target.value()) {
        (Some((Place::Attribute(a), _)), Some(value)) => (a.range_value(), value.to_owned()),
        (Some((Place::Attribute(a), _)), None) => {
            let range = a.range();
            (before_space(text, range.start)..range.end, String::new())
        }
        (Some((Place::Element(e), _)), Some(value)) => {
            let range = e.range();
            let gt = tag_end(text, range.start).ok_or(Refused::Unreadable)?;
            if text[..gt].ends_with('/') {
                let name: &str = text[range.start + 1..gt - 1]
                    .split([' ', '\t', '\r', '\n'])
                    .next()
                    .unwrap_or_default();
                (gt - 1..gt + 1, format!(">{value}</{name}>"))
            } else {
                let close = text[..range.end].rfind("</").ok_or(Refused::Unreadable)?;
                (gt + 1..close, value.to_owned())
            }
        }
        (Some((Place::Element(e), _)), None) => {
            let range = e.range();
            (before_space(text, range.start)..range.end, String::new())
        }
        (None, Some(value)) => {
            let descriptions = descriptions(&doc).map_err(|()| Refused::Unreadable)?;
            let first = descriptions.first().ok_or(Refused::NoPlace)?;
            let gt = tag_end(text, first.range().start).ok_or(Refused::Unreadable)?;
            let slash = usize::from(text[..gt].ends_with('/'));
            let at = before_space(text, gt - slash);
            (at..at, new_attribute(first, value))
        }
        // Nothing to remove: handled above.
        (None, None) => return Ok(None),
    };
    Ok(Some(change))
}

/// `text` with the rating set or removed. `None`: nothing to change.
fn edit_text(text: &str, target: Target) -> Result<Option<String>, Refused> {
    let Some((range, new)) = splice(text, target)? else {
        return Ok(None);
    };
    if text.get(range.clone()).is_none() {
        return Err(Refused::Unreadable);
    }
    let mut out = text.to_owned();
    out.replace_range(range, &new);
    // The last guard: the result must be valid and say what was asked for.
    let check = parse(&out).map(|doc| found_in(&doc));
    match check {
        Some(f) if f != Found::Unreadable && f.mark() == target.mark() => Ok(Some(out)),
        _ => Err(Refused::Unreadable),
    }
}

/// A packet we created, with nothing left in it.
fn is_own_and_empty(text: &str) -> bool {
    let Some(doc) = parse(text) else {
        return false;
    };
    let root = doc.root_element();
    if !is_element(&root, NS_META, "xmpmeta") || root.attribute((NS_META, "xmptk")) != Some(TOOLKIT)
    {
        return false;
    }
    doc.root().descendants().all(|n| {
        if n.is_element() {
            let parent = n.parent_element();
            if n == root {
                n.attributes().len() == 1
            } else if is_element(&n, NS_RDF, "RDF") {
                parent == Some(root) && n.attributes().len() == 0
            } else {
                is_element(&n, NS_RDF, "Description")
                    && parent.is_some_and(|p| is_element(&p, NS_RDF, "RDF"))
                    && n.attributes()
                        .all(|a| a.name() == "about" && a.value().is_empty())
            }
        } else if n.is_text() {
            n.text().is_none_or(|t| t.trim().is_empty())
        } else {
            n.is_root() || n.pi().is_some_and(|pi| pi.target == "xpacket")
        }
    })
}

/// Lines of spaces, `len` bytes in all.
fn padding(len: usize) -> String {
    (0..len)
        .map(|i| if i % 100 == 0 { '\n' } else { ' ' })
        .collect()
}

/// A new packet holding only the mark, followed by `pad` bytes of free space.
fn new_packet(value: &str, pad: usize) -> String {
    format!(
        "<?xpacket begin=\"\u{FEFF}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n\
         <x:xmpmeta xmlns:x=\"{NS_META}\" x:xmptk=\"{TOOLKIT}\">\n \
         <rdf:RDF xmlns:rdf=\"{NS_RDF}\">\n  \
         <rdf:Description rdf:about=\"\" xmlns:xmp=\"{NS_XMP}\" xmp:Rating=\"{value}\"/>\n \
         </rdf:RDF>\n\
         </x:xmpmeta>{}<?xpacket end=\"w\"?>",
        padding(pad)
    )
}

/// The rating in the bytes of a `.xmp` file.
pub fn read_sidecar(bytes: &[u8]) -> Found {
    if bytes.len() > SIDECAR_LIMIT {
        return Found::Unreadable;
    }
    read_packet(bytes)
}

/// The `.xmp` file (`None`: there is none yet) with the mark set or removed.
pub fn write_sidecar(existing: Option<&[u8]>, mark: Option<Mark>) -> Result<Sidecar, Refused> {
    edit_sidecar(existing, mark.into())
}

/// The `.xmp` file saying "unmarked" out loud (`xmp:Rating="0"`), to hide a mark that the
/// picture itself carries.
pub fn write_sidecar_zero(existing: Option<&[u8]>) -> Result<Sidecar, Refused> {
    edit_sidecar(existing, Target::Zero)
}

fn edit_sidecar(existing: Option<&[u8]>, target: Target) -> Result<Sidecar, Refused> {
    let Some(bytes) = existing else {
        return Ok(match target.value() {
            Some(value) => Sidecar::Write(new_packet(value, 0).into_bytes()),
            None => Sidecar::Unchanged,
        });
    };
    if bytes.len() > SIDECAR_LIMIT {
        return Err(Refused::TooLong);
    }
    let (text, nuls) = split_text(bytes).ok_or(Refused::Unreadable)?;
    let Some(new) = edit_text(text, target)? else {
        return Ok(Sidecar::Unchanged);
    };
    if matches!(target, Target::Remove) && is_own_and_empty(&new) {
        return Ok(Sidecar::Delete);
    }
    Ok(Sidecar::Write([new.as_bytes(), nuls.as_bytes()].concat()))
}
