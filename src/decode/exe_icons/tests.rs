use std::io::Cursor;
use std::path::PathBuf;

use super::*;

/// A PNG icon image of a single colour.
fn png(side: u32, rgb: [u8; 3]) -> Vec<u8> {
    let img = image::RgbaImage::from_pixel(side, side, image::Rgba([rgb[0], rgb[1], rgb[2], 255]));
    let mut out = Vec::new();
    image::DynamicImage::ImageRgba8(img)
        .write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
        .unwrap();
    out
}

/// The directory bytes of an icon group: (side, icon id) per entry.
fn group_dir(entries: &[(u8, u16, usize)]) -> Vec<u8> {
    let mut b = vec![0, 0, 1, 0];
    b.extend((entries.len() as u16).to_le_bytes());
    for &(side, id, bytes) in entries {
        b.extend([side, side, 0, 0, 1, 0, 32, 0]);
        b.extend((bytes as u32).to_le_bytes());
        b.extend(id.to_le_bytes());
    }
    b
}

/// The test content: two groups. Group 100 has 16 px (id 1) and 32 px (id 2), group 101 has
/// 48 px (id 3).
struct Icons {
    images: Vec<(u16, Vec<u8>)>,
    groups: Vec<(u16, Vec<u8>)>,
}

fn icons() -> Icons {
    let (a, b, c) = (
        png(16, [255, 0, 0]),
        png(32, [0, 255, 0]),
        png(48, [0, 0, 255]),
    );
    let groups = vec![
        (100, group_dir(&[(16, 1, a.len()), (32, 2, b.len())])),
        (101, group_dir(&[(48, 3, c.len())])),
    ];
    Icons {
        images: vec![(1, a), (2, b), (3, c)],
        groups,
    }
}

fn le32(v: &mut Vec<u8>, x: u32) {
    v.extend(x.to_le_bytes());
}

/// A directory with `entries` (id, target) pairs.
fn dir(entries: &[(u32, u32)]) -> Vec<u8> {
    // 12 bytes of times and version, 0 named entries, then the id entries.
    let mut b = vec![0; 14];
    b.extend((entries.len() as u16).to_le_bytes());
    for &(id, target) in entries {
        le32(&mut b, id);
        le32(&mut b, target);
    }
    b
}

/// The `.rsrc` section: type dirs, name dirs, language dirs, data entries, data.
fn rsrc(icons: &Icons, rva: u32) -> Vec<u8> {
    // Resources in order: all icon images, then all groups.
    let items: Vec<(u32, u32, &Vec<u8>)> = icons
        .images
        .iter()
        .map(|(id, d)| (3, u32::from(*id), d))
        .chain(icons.groups.iter().map(|(id, d)| (14, u32::from(*id), d)))
        .collect();
    // Layout: root | type3 dir | type14 dir | per item: lang dir, data entry | data
    let n_img = icons.images.len();
    let n_grp = icons.groups.len();
    let root_len = 16 + 2 * 8;
    let type3_at = root_len;
    let type3_len = 16 + n_img * 8;
    let type14_at = type3_at + type3_len;
    let type14_len = 16 + n_grp * 8;
    let items_at = type14_at + type14_len;
    let per_item = (16 + 8) + 16; // language dir with one entry + data entry
    let data_at = items_at + items.len() * per_item;
    let mut blob = Vec::new();
    // root: types 3 and 14, both subdirectories
    blob.extend(dir(&[
        (3, 0x8000_0000 | type3_at as u32),
        (14, 0x8000_0000 | type14_at as u32),
    ]));
    // name dirs (each name points to its language dir)
    let lang_at = |i: usize| items_at + i * per_item;
    blob.extend(dir(&icons
        .images
        .iter()
        .enumerate()
        .map(|(i, (id, _))| (u32::from(*id), 0x8000_0000 | lang_at(i) as u32))
        .collect::<Vec<_>>()));
    blob.extend(dir(&icons
        .groups
        .iter()
        .enumerate()
        .map(|(i, (id, _))| (u32::from(*id), 0x8000_0000 | lang_at(n_img + i) as u32))
        .collect::<Vec<_>>()));
    let mut data = Vec::new();
    for (i, (_, _, d)) in items.iter().enumerate() {
        let entry_at = lang_at(i) + 24;
        blob.extend(dir(&[(0x409, entry_at as u32)])); // language, leaf = data entry
        le32(&mut blob, rva + (data_at + data.len()) as u32);
        le32(&mut blob, d.len() as u32);
        le32(&mut blob, 0);
        le32(&mut blob, 0);
        data.extend(d.iter());
        while data.len() % 4 != 0 {
            data.push(0);
        }
    }
    assert_eq!(blob.len(), data_at);
    blob.extend(data);
    blob
}

/// A minimal PE file (`plus`: PE32+ instead of PE32).
fn make_pe(icons: &Icons, plus: bool) -> Vec<u8> {
    let rva = 0x1000u32;
    let section = rsrc(icons, rva);
    let optional_size: u16 = if plus { 240 } else { 224 };
    let mut f = vec![0u8; 64];
    f[..2].copy_from_slice(b"MZ");
    f[0x3C] = 0x40;
    f.extend(b"PE\0\0");
    // COFF: machine, sections, time, symtab, nsyms, optional size, characteristics
    f.extend([0x4C, 0x01, 1, 0]);
    f.extend([0; 12]);
    f.extend(optional_size.to_le_bytes());
    f.extend([0x02, 0x01]);
    let mut opt = vec![0u8; usize::from(optional_size)];
    opt[..2].copy_from_slice(&(if plus { 0x20Bu16 } else { 0x10B }).to_le_bytes());
    let dirs_at = if plus { 112 } else { 96 };
    opt[dirs_at - 4..dirs_at].copy_from_slice(&16u32.to_le_bytes());
    opt[dirs_at + 16..dirs_at + 20].copy_from_slice(&rva.to_le_bytes());
    opt[dirs_at + 20..dirs_at + 24].copy_from_slice(&(section.len() as u32).to_le_bytes());
    f.extend(opt);
    let raw_pointer = (f.len() + 40).div_ceil(0x200) * 0x200;
    let mut sec = [0u8; 40];
    sec[..6].copy_from_slice(b".rsrc\0");
    sec[8..12].copy_from_slice(&(section.len() as u32).to_le_bytes());
    sec[12..16].copy_from_slice(&rva.to_le_bytes());
    sec[16..20].copy_from_slice(&(section.len() as u32).to_le_bytes());
    sec[20..24].copy_from_slice(&(raw_pointer as u32).to_le_bytes());
    f.extend(sec);
    f.resize(raw_pointer, 0);
    f.extend(section);
    f
}

/// A minimal NE file with the same icons.
fn make_ne(icons: &Icons) -> Vec<u8> {
    let shift = 4u16; // 16-byte units
    let mut f = vec![0u8; 64];
    f[..2].copy_from_slice(b"MZ");
    f[0x3C] = 0x40;
    let ne = f.len();
    f.extend([0u8; 64]);
    f[ne..ne + 2].copy_from_slice(b"NE");
    // The table, then the data after it, all 16-aligned.
    let infos = icons.images.len() + icons.groups.len();
    let table_len = 2 + (8 + 12 * icons.images.len()) + (8 + 12 * icons.groups.len()) + 2;
    let table_at = 64usize;
    f[ne + 0x24..ne + 0x26].copy_from_slice(&(table_at as u16).to_le_bytes());
    f[ne + 0x26..ne + 0x28].copy_from_slice(&((table_at + table_len) as u16).to_le_bytes());
    let mut table = Vec::new();
    table.extend(shift.to_le_bytes());
    let mut data = Vec::new();
    let base = (ne + table_at + table_len).div_ceil(16) * 16;
    let mut place = |items: &[(u16, Vec<u8>)], kind: u16, table: &mut Vec<u8>| {
        table.extend(kind.to_le_bytes());
        table.extend((items.len() as u16).to_le_bytes());
        table.extend([0; 4]);
        for (id, d) in items {
            let at = base + data.len();
            table.extend(((at >> shift) as u16).to_le_bytes());
            table.extend((d.len().div_ceil(16) as u16).to_le_bytes());
            table.extend([0, 0]);
            table.extend((0x8000 | id).to_le_bytes());
            table.extend([0; 4]);
            data.extend(d);
            while data.len() % 16 != 0 {
                data.push(0);
            }
        }
    };
    place(&icons.images, 0x8003, &mut table);
    place(&icons.groups, 0x800E, &mut table);
    table.extend([0, 0]);
    assert_eq!(table.len(), table_len);
    assert!(infos > 0);
    f.extend(table);
    f.resize(base, 0);
    f.extend(data);
    f
}

fn read(bytes: &[u8]) -> Result<Vec<IconGroup>, ExeError> {
    read_groups(&mut Cursor::new(bytes), bytes.len() as u64)
}

fn check_groups(groups: &[IconGroup]) {
    assert_eq!(groups.len(), 2);
    assert_eq!(groups[0].entries.len(), 2);
    assert_eq!(groups[1].entries.len(), 1);
    let first = groups[0].largest_image().unwrap();
    assert_eq!((first.width(), first.height()), (32, 32));
    let second = groups[1].largest_image().unwrap();
    assert_eq!((second.width(), second.height()), (48, 48));
    // The whole ICO decodes too (the image crate picks a size).
    let ico = groups[0].to_ico();
    assert!(image::load_from_memory_with_format(&ico, ImageFormat::Ico).is_ok());
}

#[test]
fn reads_icons_from_a_pe32() {
    check_groups(&read(&make_pe(&icons(), false)).unwrap());
}

#[test]
fn reads_icons_from_a_pe32_plus() {
    check_groups(&read(&make_pe(&icons(), true)).unwrap());
}

#[test]
fn reads_icons_from_an_ne() {
    check_groups(&read(&make_ne(&icons())).unwrap());
}

#[test]
fn decode_file_shows_the_first_groups_largest_icon() {
    let dir = std::env::temp_dir().join(format!("rv-exe-icons-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("prog.exe");
    std::fs::write(&path, make_pe(&icons(), false)).unwrap();
    let d = decode_file(&path).unwrap();
    assert_eq!(d.original_size, [32, 32]);
    assert_eq!(d.format, "EXE icon");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn not_a_program_and_no_icons() {
    assert_eq!(read(b"hello"), Err(ExeError::Truncated));
    assert_eq!(read(&[0u8; 200]), Err(ExeError::NotExe));
    let none = Icons {
        images: vec![],
        groups: vec![],
    };
    assert!(read(&make_pe(&none, false)).is_err());
}

#[test]
fn extension_check() {
    assert!(is_exe_path(Path::new("a/Setup.EXE")));
    assert!(is_exe_path(Path::new("icons.icl")));
    assert!(!is_exe_path(Path::new("photo.jpg")));
    assert!(!is_exe_path(Path::new("exe")));
}

#[test]
fn every_truncation_is_an_error_not_a_panic() {
    for bytes in [make_pe(&icons(), false), make_ne(&icons())] {
        for cut in 0..bytes.len() {
            let _ = read(&bytes[..cut]);
        }
    }
}

#[test]
fn random_damage_never_panics() {
    // A tiny xorshift: the same damage on every run.
    let mut state = 0x2545_F491_4F6C_DD1Du64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for original in [
        make_pe(&icons(), false),
        make_pe(&icons(), true),
        make_ne(&icons()),
    ] {
        for _ in 0..3000 {
            let mut bytes = original.clone();
            for _ in 0..1 + next() % 6 {
                let i = (next() % bytes.len() as u64) as usize;
                bytes[i] = if next() % 3 == 0 { 0xFF } else { next() as u8 };
            }
            // Headers are where the damage hurts most: hit them often.
            let i = (next() % 0x300) as usize % bytes.len();
            bytes[i] ^= 1 << (next() % 8);
            if let Ok(groups) = read(&bytes) {
                for g in groups {
                    let _ = g.largest_image();
                    let _ = g.to_ico();
                }
            }
        }
    }
}

#[test]
fn huge_counts_are_refused() {
    let mut pe = make_pe(&icons(), false);
    // Blow up the root directory's id-entry count (the first directory of the section).
    let at = pe.len() - rsrc(&icons(), 0x1000).len();
    pe[at + 14] = 0xFF;
    pe[at + 15] = 0xFF;
    assert!(read(&pe).is_err());
}

#[test]
fn extraction_names_and_collisions() {
    use std::cell::RefCell;
    let groups = read(&make_pe(&icons(), false)).unwrap();
    let files: RefCell<Vec<(PathBuf, Vec<u8>)>> = RefCell::new(Vec::new());
    let taken = ["/out/prog_01.ico"];
    let exists = |p: &Path| {
        taken.contains(&p.to_str().unwrap()) || files.borrow().iter().any(|(f, _)| f == p)
    };
    let write = |p: &Path, b: &[u8]| {
        files.borrow_mut().push((p.to_path_buf(), b.to_vec()));
        Ok(())
    };
    let ico = extract_all(&groups, "prog", Path::new("/out"), &exists, &write).unwrap();
    let names: Vec<String> = files
        .borrow()
        .iter()
        .map(|(p, _)| p.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        names,
        [
            "prog_01 (2).ico",
            "prog_01 (2).png",
            "prog_02.ico",
            "prog_02.png"
        ]
    );
    assert_eq!(ico.len(), 2);
    // The ICO has both sizes, the PNG is the largest.
    let files = files.borrow();
    let ico_img = image::load_from_memory_with_format(&files[0].1, ImageFormat::Ico).unwrap();
    assert!(ico_img.width() >= 16);
    let png_img = image::load_from_memory_with_format(&files[1].1, ImageFormat::Png).unwrap();
    assert_eq!((png_img.width(), png_img.height()), (32, 32));
    assert_eq!(u16::from_le_bytes([files[0].1[4], files[0].1[5]]), 2);
}

/// `RV_EXE_DIR=<folder> cargo test --release real_files -- --ignored --nocapture`: reads
/// every EXE / DLL / ICL in the folder and prints what came out (no panic is the point).
#[test]
#[ignore]
fn real_files() {
    let Ok(dir) = std::env::var("RV_EXE_DIR") else {
        return;
    };
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if !is_exe_path(&path) {
            continue;
        }
        let mut file = std::fs::File::open(&path).unwrap();
        let len = file.metadata().unwrap().len();
        match read_groups(&mut file, len) {
            Ok(g) => println!("{}: {} groups", path.display(), g.len()),
            Err(e) => println!("{}: {e:?}", path.display()),
        }
    }
}

/// `RV_EXE_FILE=<file> RV_EXE_OUT=<folder> cargo test real_extract -- --ignored --nocapture`
#[test]
#[ignore]
fn real_extract() {
    let (Ok(file), Ok(out)) = (std::env::var("RV_EXE_FILE"), std::env::var("RV_EXE_OUT")) else {
        return;
    };
    let written = extract_file(Path::new(&file), Path::new(&out)).unwrap();
    println!("{} icons", written.len());
}
