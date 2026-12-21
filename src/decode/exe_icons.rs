//! Icons inside Windows programs (EXE, DLL, OCX, CPL, SCR) and icon libraries (ICL).
//!
//! A small read-only parser, no crate. Two file layouts exist:
//! - PE (32/64 bit): a resource directory tree in the `.rsrc` section,
//! - NE (16 bit, old ICL files): a flat resource table.
//!
//! Icons live as `RT_GROUP_ICON` (a list of sizes) plus one `RT_ICON` per size. From a group we
//! assemble an ordinary ICO file in memory, which the `image` crate decodes.
//!
//! Safety: the file is never read whole (seeks only), every offset and size is checked against
//! the file length, counts and sizes have caps, and bad input is an `Err`, never a panic.

use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use image::ImageFormat;

use super::{DecodeError, DecodedImage, Orientation};

/// Extensions opened for their icons (lower case). Not part of the folder paging list.
pub const EXTENSIONS: &[&str] = &["exe", "dll", "ocx", "cpl", "scr", "icl"];

/// True for a path with one of `EXTENSIONS`.
pub fn is_exe_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
}

const MAX_GROUPS: usize = 4000;
const MAX_ICON_RESOURCES: usize = 40_000;
const MAX_DIR_ENTRIES: usize = 50_000;
/// One icon image (a 256 px PNG icon is ~100 KB; 4 MB is generous).
const MAX_ICON_BYTES: u32 = 4 * 1024 * 1024;
const MAX_GROUP_ENTRIES: usize = 256;
const MAX_TOTAL_BYTES: usize = 256 * 1024 * 1024;
/// The NE resource table is small; this bounds it.
const MAX_NE_TABLE: usize = 256 * 1024;

const RT_ICON: u32 = 3;
const RT_GROUP_ICON: u32 = 14;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExeError {
    /// Not a Windows program file (or a layout we do not read, e.g. 16-bit LE).
    NotExe,
    Truncated,
    Bad(&'static str),
    NoIcons,
    Io(String),
}

/// One size of an icon.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IconEntry {
    pub width: u8,
    pub height: u8,
    pub colors: u8,
    pub planes: u16,
    pub bits: u16,
    /// The image data as stored in an ICO file (a DIB without file header, or a PNG).
    pub data: Vec<u8>,
}

impl IconEntry {
    /// Pixel width (0 in the directory means 256).
    pub fn px_width(&self) -> u32 {
        if self.width == 0 {
            256
        } else {
            u32::from(self.width)
        }
    }
    pub fn px_height(&self) -> u32 {
        if self.height == 0 {
            256
        } else {
            u32::from(self.height)
        }
    }
}

/// An icon with all its sizes (one `RT_GROUP_ICON`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IconGroup {
    pub entries: Vec<IconEntry>,
}

impl IconGroup {
    /// The largest entry (most pixels, then most colours).
    fn best(&self) -> Option<&IconEntry> {
        self.entries
            .iter()
            .max_by_key(|e| (e.px_width() * e.px_height(), e.bits))
    }

    /// An ICO file with every size.
    pub fn to_ico(&self) -> Vec<u8> {
        assemble_ico(&self.entries.iter().collect::<Vec<_>>())
    }

    /// An ICO file with only the largest size.
    fn best_ico(&self) -> Option<Vec<u8>> {
        self.best().map(|e| assemble_ico(&[e]))
    }

    /// The largest size, decoded.
    pub fn largest_image(&self) -> Option<image::DynamicImage> {
        let ico = self.best_ico()?;
        image::load_from_memory_with_format(&ico, ImageFormat::Ico).ok()
    }
}

fn assemble_ico(entries: &[&IconEntry]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend([0, 0, 1, 0]);
    out.extend((entries.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * entries.len() as u32;
    for e in entries {
        out.extend([e.width, e.height, e.colors, 0]);
        out.extend(e.planes.to_le_bytes());
        out.extend(e.bits.to_le_bytes());
        out.extend((e.data.len() as u32).to_le_bytes());
        out.extend(offset.to_le_bytes());
        offset += e.data.len() as u32;
    }
    for e in entries {
        out.extend(&e.data);
    }
    out
}

// ---------------------------------------------------------------- reading helpers

fn u16le(b: &[u8], o: usize) -> Result<u16, ExeError> {
    let s = b.get(o..o.checked_add(2).ok_or(ExeError::Truncated)?);
    s.map(|s| u16::from_le_bytes([s[0], s[1]]))
        .ok_or(ExeError::Truncated)
}

fn u32le(b: &[u8], o: usize) -> Result<u32, ExeError> {
    let s = b.get(o..o.checked_add(4).ok_or(ExeError::Truncated)?);
    s.map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
        .ok_or(ExeError::Truncated)
}

/// Bounds-checked reads from a seekable source of known length.
struct Source<'a, R> {
    r: &'a mut R,
    len: u64,
    /// Bytes handed out so far (a cap against files that name the same data again and again).
    total: usize,
}

impl<R: Read + Seek> Source<'_, R> {
    fn bytes(&mut self, offset: u64, n: usize) -> Result<Vec<u8>, ExeError> {
        let end = offset.checked_add(n as u64).ok_or(ExeError::Truncated)?;
        if end > self.len {
            return Err(ExeError::Truncated);
        }
        self.total = self.total.saturating_add(n);
        if self.total > MAX_TOTAL_BYTES {
            return Err(ExeError::Bad("too much data"));
        }
        self.r
            .seek(SeekFrom::Start(offset))
            .map_err(|e| ExeError::Io(e.to_string()))?;
        let mut buf = vec![0; n];
        self.r
            .read_exact(&mut buf)
            .map_err(|e| ExeError::Io(e.to_string()))?;
        Ok(buf)
    }
}

/// Reads the icon groups of a program file. `len` is the file length.
pub fn read_groups<R: Read + Seek>(r: &mut R, len: u64) -> Result<Vec<IconGroup>, ExeError> {
    let mut src = Source { r, len, total: 0 };
    let dos = src.bytes(0, 64)?;
    if &dos[..2] != b"MZ" {
        return Err(ExeError::NotExe);
    }
    let new_header = u64::from(u32le(&dos, 0x3C)?);
    let sig = src.bytes(new_header, 4)?;
    let groups = match &sig[..2] {
        b"PE" if sig[2..] == [0, 0] => read_pe(&mut src, new_header)?,
        b"NE" => read_ne(&mut src, new_header)?,
        _ => return Err(ExeError::NotExe),
    };
    if groups.is_empty() {
        Err(ExeError::NoIcons)
    } else {
        Ok(groups)
    }
}

/// The icon group directory (`GRPICONDIR`): the entries' (header fields, icon id).
type GroupDir = Vec<(IconEntry, u16)>;

fn parse_group_dir(b: &[u8]) -> Result<GroupDir, ExeError> {
    if u16le(b, 2)? != 1 {
        return Err(ExeError::Bad("not an icon group"));
    }
    let count = usize::from(u16le(b, 4)?);
    if count > MAX_GROUP_ENTRIES {
        return Err(ExeError::Bad("too many sizes"));
    }
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let o = 6 + i * 14;
        let e = b.get(o..o + 14).ok_or(ExeError::Truncated)?;
        out.push((
            IconEntry {
                width: e[0],
                height: e[1],
                colors: e[2],
                planes: u16::from_le_bytes([e[4], e[5]]),
                bits: u16::from_le_bytes([e[6], e[7]]),
                data: Vec::new(),
            },
            u16::from_le_bytes([e[12], e[13]]),
        ));
    }
    Ok(out)
}

// ---------------------------------------------------------------- PE

struct Section {
    virtual_address: u32,
    virtual_size: u32,
    raw_pointer: u32,
    raw_size: u32,
}

/// File offset of `rva` and how many bytes are readable from there inside the section.
fn rva_to_offset(sections: &[Section], rva: u32) -> Option<(u64, u64)> {
    sections.iter().find_map(|s| {
        let size = s.virtual_size.max(s.raw_size);
        let rel = rva.checked_sub(s.virtual_address)?;
        if rel >= size || rel >= s.raw_size {
            return None;
        }
        Some((
            u64::from(s.raw_pointer) + u64::from(rel),
            u64::from(s.raw_size - rel),
        ))
    })
}

fn read_pe<R: Read + Seek>(src: &mut Source<R>, pe: u64) -> Result<Vec<IconGroup>, ExeError> {
    let coff = src.bytes(pe + 4, 20)?;
    let section_count = usize::from(u16le(&coff, 2)?);
    let optional_size = usize::from(u16le(&coff, 16)?);
    if section_count == 0 || section_count > 96 {
        return Err(ExeError::Bad("sections"));
    }
    let optional = src.bytes(pe + 24, optional_size.min(256))?;
    let dirs_at = match u16le(&optional, 0)? {
        0x10B => 96,
        0x20B => 112,
        _ => return Err(ExeError::Bad("optional header")),
    };
    if u32le(&optional, dirs_at - 4)? < 3 {
        return Err(ExeError::NoIcons);
    }
    let rsrc_rva = u32le(&optional, dirs_at + 16)?;
    let rsrc_size = u32le(&optional, dirs_at + 20)?;
    if rsrc_rva == 0 || rsrc_size == 0 {
        return Err(ExeError::NoIcons);
    }
    let table = src.bytes(pe + 24 + optional_size as u64, section_count * 40)?;
    let mut sections = Vec::new();
    for i in 0..section_count {
        let o = i * 40;
        sections.push(Section {
            virtual_size: u32le(&table, o + 8)?,
            virtual_address: u32le(&table, o + 12)?,
            raw_size: u32le(&table, o + 16)?,
            raw_pointer: u32le(&table, o + 20)?,
        });
    }
    let (base, _) = rva_to_offset(&sections, rsrc_rva).ok_or(ExeError::Bad("rsrc section"))?;

    // The tree: type -> name/id -> language -> data entry.
    let mut icon_data: HashMap<u32, (u32, u32)> = HashMap::new();
    let mut group_data: Vec<(u32, u32)> = Vec::new();
    let types = pe_dir(src, base, 0)?;
    for (kind, target) in types {
        if kind != RT_ICON && kind != RT_GROUP_ICON {
            continue;
        }
        if target & 0x8000_0000 == 0 {
            continue;
        }
        let names = pe_dir(src, base, target & 0x7FFF_FFFF)?;
        for (name, target) in names {
            if target & 0x8000_0000 == 0 {
                continue;
            }
            // The first language only.
            let langs = pe_dir(src, base, target & 0x7FFF_FFFF)?;
            let Some(&(_, leaf)) = langs.first() else {
                continue;
            };
            if leaf & 0x8000_0000 != 0 {
                continue;
            }
            let entry = src.bytes(base + u64::from(leaf), 8)?;
            let found = (u32le(&entry, 0)?, u32le(&entry, 4)?);
            if kind == RT_ICON {
                if name & 0x8000_0000 == 0 {
                    if icon_data.len() >= MAX_ICON_RESOURCES {
                        return Err(ExeError::Bad("too many icons"));
                    }
                    icon_data.insert(name, found);
                }
            } else if group_data.len() < MAX_GROUPS {
                group_data.push(found);
            }
        }
    }

    let read_resource = |src: &mut Source<R>, (rva, size): (u32, u32), max: u32| {
        if size == 0 || size > max {
            return Err(ExeError::Bad("resource size"));
        }
        let (off, avail) = rva_to_offset(&sections, rva).ok_or(ExeError::Bad("resource rva"))?;
        if u64::from(size) > avail {
            return Err(ExeError::Truncated);
        }
        src.bytes(off, size as usize)
    };
    let mut groups = Vec::new();
    for found in group_data {
        let Ok(dir_bytes) = read_resource(src, found, 16 * 1024) else {
            continue;
        };
        let Ok(dir) = parse_group_dir(&dir_bytes) else {
            continue;
        };
        let mut entries = Vec::new();
        for (mut entry, id) in dir {
            if let Some(&res) = icon_data.get(&u32::from(id))
                && let Ok(data) = read_resource(src, res, MAX_ICON_BYTES)
            {
                entry.data = data;
                entries.push(entry);
            }
        }
        if !entries.is_empty() {
            groups.push(IconGroup { entries });
        }
    }
    Ok(groups)
}

/// The entries of the resource directory at `offset` (from the section start):
/// (name or id, offset or data entry).
fn pe_dir<R: Read + Seek>(
    src: &mut Source<R>,
    base: u64,
    offset: u32,
) -> Result<Vec<(u32, u32)>, ExeError> {
    let head = src.bytes(base + u64::from(offset), 16)?;
    let count = usize::from(u16le(&head, 12)?) + usize::from(u16le(&head, 14)?);
    if count > MAX_DIR_ENTRIES {
        return Err(ExeError::Bad("directory too large"));
    }
    let raw = src.bytes(base + u64::from(offset) + 16, count * 8)?;
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        out.push((u32le(&raw, i * 8)?, u32le(&raw, i * 8 + 4)?));
    }
    Ok(out)
}

// ---------------------------------------------------------------- NE

fn read_ne<R: Read + Seek>(src: &mut Source<R>, ne: u64) -> Result<Vec<IconGroup>, ExeError> {
    let header = src.bytes(ne, 64)?;
    let table_at = usize::from(u16le(&header, 0x24)?);
    let names_at = usize::from(u16le(&header, 0x26)?);
    if table_at == 0 || names_at <= table_at {
        return Err(ExeError::NoIcons);
    }
    let table_len = (names_at - table_at).min(MAX_NE_TABLE);
    let table = src.bytes(ne + table_at as u64, table_len)?;
    let shift = u32::from(u16le(&table, 0)?);
    if shift > 15 {
        return Err(ExeError::Bad("alignment"));
    }
    // (offset, length) in bytes, by icon id; groups in order.
    let mut icons: HashMap<u16, (u64, usize)> = HashMap::new();
    let mut group_res: Vec<(u64, usize)> = Vec::new();
    let mut pos = 2;
    loop {
        let kind = u16le(&table, pos)?;
        if kind == 0 {
            break;
        }
        let count = usize::from(u16le(&table, pos + 2)?);
        pos += 8;
        for _ in 0..count {
            let offset = u64::from(u16le(&table, pos)?) << shift;
            let length = (usize::from(u16le(&table, pos + 2)?)) << shift;
            let id = u16le(&table, pos + 6)?;
            pos += 12;
            match kind {
                0x8003 if id & 0x8000 != 0 => {
                    if icons.len() >= MAX_ICON_RESOURCES {
                        return Err(ExeError::Bad("too many icons"));
                    }
                    icons.insert(id & 0x7FFF, (offset, length));
                }
                0x800E if group_res.len() < MAX_GROUPS => group_res.push((offset, length)),
                _ => {}
            }
        }
    }
    let read = |src: &mut Source<R>, (off, len): (u64, usize), max: usize| {
        if len == 0 || len > max {
            return Err(ExeError::Bad("resource size"));
        }
        src.bytes(off, len)
    };
    let mut groups = Vec::new();
    for res in group_res {
        let Ok(bytes) = read(src, res, 16 * 1024) else {
            continue;
        };
        let Ok(dir) = parse_group_dir(&bytes) else {
            continue;
        };
        let mut entries = Vec::new();
        for (mut entry, id) in dir {
            if let Some(&res) = icons.get(&(id & 0x7FFF))
                && let Ok(data) = read(src, res, MAX_ICON_BYTES as usize)
            {
                entry.data = data;
                entries.push(entry);
            }
        }
        if !entries.is_empty() {
            groups.push(IconGroup { entries });
        }
    }
    Ok(groups)
}

// ---------------------------------------------------------------- extracting

/// Saves every group as `STEM_01.ico` (all sizes) and `STEM_01.png` (the largest size) in
/// `dir`. Names that exist are not overwritten (`free_name` counts up). `exists` and `write`
/// are parameters so tests need no disk. Returns the ICO files written.
pub fn extract_all(
    groups: &[IconGroup],
    stem: &str,
    dir: &Path,
    exists: &dyn Fn(&Path) -> bool,
    write: &dyn Fn(&Path, &[u8]) -> std::io::Result<()>,
) -> std::io::Result<Vec<std::path::PathBuf>> {
    let mut written = Vec::new();
    for (i, group) in groups.iter().enumerate() {
        let base = format!("{stem}_{:02}", i + 1);
        let ico = crate::files::free_name(dir, &format!("{base}.ico"), exists);
        write(&ico, &group.to_ico())?;
        // The PNG follows the ICO's name ("x_01 (2).ico" -> "x_01 (2).png").
        if let Some(image) = group.largest_image() {
            let png_name = ico.with_extension("png");
            let png_name = png_name
                .file_name()
                .map(|n| n.to_string_lossy().into_owned());
            let mut png = Vec::new();
            if image
                .write_to(&mut std::io::Cursor::new(&mut png), ImageFormat::Png)
                .is_ok()
                && let Some(name) = png_name
            {
                write(&crate::files::free_name(dir, &name, exists), &png)?;
            }
        }
        written.push(ico);
    }
    Ok(written)
}

/// Reads `path` and saves its icons into `dir` (real disk, never overwriting).
pub fn extract_file(path: &Path, dir: &Path) -> Result<Vec<std::path::PathBuf>, ExeError> {
    let mut file = File::open(path).map_err(|e| ExeError::Io(e.to_string()))?;
    let len = file
        .metadata()
        .map_err(|e| ExeError::Io(e.to_string()))?
        .len();
    let groups = read_groups(&mut file, len)?;
    let stem = path
        .file_stem()
        .map_or_else(|| "icon".to_owned(), |s| s.to_string_lossy().into_owned());
    extract_all(&groups, &stem, dir, &|p| p.exists(), &|p, bytes| {
        use std::io::Write;
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(p)?
            .write_all(bytes)
    })
    .map_err(|e| ExeError::Io(e.to_string()))
}

// ---------------------------------------------------------------- the viewer's entry

/// Opens `path` and returns the first icon group that decodes, its largest size, as an image
/// for the viewer.
pub fn decode_file(path: &Path) -> Result<DecodedImage, DecodeError> {
    let mut file = File::open(path).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => DecodeError::NotFound,
        _ => DecodeError::Io(e.to_string()),
    })?;
    let len = file
        .metadata()
        .map_err(|e| DecodeError::Io(e.to_string()))?
        .len();
    let groups = read_groups(&mut file, len).map_err(|e| match e {
        ExeError::NotExe | ExeError::NoIcons => DecodeError::Unsupported,
        ExeError::Io(m) => DecodeError::Io(m),
        other => DecodeError::Corrupt(format!("{other:?}")),
    })?;
    for group in &groups {
        if let Some(img) = group.largest_image() {
            let size = [img.width() as usize, img.height() as usize];
            return Ok(DecodedImage {
                image: super::generic::to_color_image(img, None),
                original_size: size,
                orientation: Orientation::Normal,
                format: "EXE icon",
                has_alpha: true,
                file_size: len,
                decode_ms: 0.0,
                animation_source: None,
                refinable: false,
                high_depth: false,
            });
        }
    }
    Err(DecodeError::Corrupt("no icon could be decoded".into()))
}

#[cfg(test)]
mod tests;
