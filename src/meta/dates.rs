//! EXIF date fields: parsing, date arithmetic (no date crate) and rewriting them in place.
//!
//! The three fields are fixed-size ASCII ("YYYY:MM:DD HH:MM:SS" + NUL, 20 bytes), so a new
//! value is written over the old one and nothing else in the file moves or changes.

use crate::files::lossless;

/// Characters of a date value (without the closing NUL).
pub const LEN: usize = 19;

/// Which date field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Field {
    /// DateTimeOriginal: when the photo was taken.
    Original,
    /// DateTimeDigitized: when it was digitized.
    Digitized,
    /// DateTime: the last modification.
    Modified,
}

impl Field {
    pub const ALL: [Field; 3] = [Field::Original, Field::Digitized, Field::Modified];

    fn tag(self) -> u16 {
        match self {
            Field::Original => 0x9003,
            Field::Digitized => 0x9004,
            Field::Modified => 0x0132,
        }
    }
}

/// A calendar date and time of day (no time zone: "wall clock" time, as EXIF stores it).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Civil {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
}

/// Days since 1970-01-01 of a calendar date (proleptic Gregorian).
pub fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The calendar date (year, month, day) of a day count since 1970-01-01.
pub fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        _ => 28,
    }
}

impl Civil {
    fn valid(self) -> bool {
        (1..=9999).contains(&self.year)
            && (1..=12).contains(&self.month)
            && (1..=days_in_month(self.year, self.month)).contains(&self.day)
            && self.hour < 24
            && self.minute < 60
            && self.second < 60
    }

    /// Reads "YYYY:MM:DD HH:MM:SS" (exactly that shape). None for blanks, zeros, nonsense.
    pub fn parse_exif(text: &str) -> Option<Civil> {
        let b = text.as_bytes();
        if b.len() != LEN || b[4] != b':' || b[7] != b':' || b[10] != b' ' {
            return None;
        }
        if b[13] != b':' || b[16] != b':' {
            return None;
        }
        let num = |a: usize, z: usize| -> Option<u32> {
            let s = &text[a..z];
            s.bytes()
                .all(|c| c.is_ascii_digit())
                .then(|| s.parse().ok())?
        };
        let c = Civil {
            year: num(0, 4)? as i32,
            month: num(5, 7)?,
            day: num(8, 10)?,
            hour: num(11, 13)?,
            minute: num(14, 16)?,
            second: num(17, 19)?,
        };
        c.valid().then_some(c)
    }

    /// Reads what a person types: a date "2024-05-01" (also with ":", "/" or ".") and a
    /// time "12:30" or "12:30:15".
    pub fn parse_loose(date: &str, time: &str) -> Option<Civil> {
        let split = |s: &str| -> Vec<u32> {
            s.trim()
                .split(|c: char| ['-', ':', '/', '.', ' '].contains(&c))
                .filter(|p| !p.is_empty())
                .map(|p| p.parse().ok())
                .collect::<Option<Vec<_>>>()
                .unwrap_or_default()
        };
        let d = split(date);
        let t = split(time);
        if d.len() != 3 || !(2..=3).contains(&t.len()) {
            return None;
        }
        let c = Civil {
            year: i32::try_from(d[0]).ok()?,
            month: d[1],
            day: d[2],
            hour: t[0],
            minute: t[1],
            second: t.get(2).copied().unwrap_or(0),
        };
        c.valid().then_some(c)
    }

    /// "YYYY:MM:DD HH:MM:SS", as stored in the file.
    pub fn to_exif(self) -> String {
        format!(
            "{:04}:{:02}:{:02} {:02}:{:02}:{:02}",
            self.year, self.month, self.day, self.hour, self.minute, self.second
        )
    }

    /// "YYYY-MM-DD HH:MM:SS", for people.
    pub fn to_display(self) -> String {
        format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
            self.year, self.month, self.day, self.hour, self.minute, self.second
        )
    }

    /// Seconds since 1970-01-01 00:00:00 of this wall clock time (counted as if UTC).
    pub fn to_secs(self) -> i64 {
        days_from_civil(self.year.into(), self.month.into(), self.day.into()) * 86_400
            + i64::from(self.hour * 3600 + self.minute * 60 + self.second)
    }

    /// The inverse of `to_secs`. None outside the years 1..=9999.
    pub fn from_secs(secs: i64) -> Option<Civil> {
        let (y, m, d) = civil_from_days(secs.div_euclid(86_400));
        let rest = secs.rem_euclid(86_400) as u32;
        let c = Civil {
            year: i32::try_from(y).ok()?,
            month: m as u32,
            day: d as u32,
            hour: rest / 3600,
            minute: rest % 3600 / 60,
            second: rest % 60,
        };
        c.valid().then_some(c)
    }

    /// This date moved by `delta` seconds (negative: earlier).
    pub fn shifted(self, delta: i64) -> Option<Civil> {
        Civil::from_secs(self.to_secs().checked_add(delta)?)
    }
}

/// What to do with the date values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edit {
    /// Every chosen field gets this date.
    Set(Civil),
    /// Every chosen field moves by this many seconds.
    Shift(i64),
}

impl Edit {
    /// The new value for an existing one. None: a shift cannot be applied.
    pub fn apply(&self, old: &str) -> Option<String> {
        match self {
            Edit::Set(c) => Some(c.to_exif()),
            Edit::Shift(delta) => Civil::parse_exif(old)?.shifted(*delta).map(|c| c.to_exif()),
        }
    }
}

/// Why a file's dates cannot be changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Skip {
    /// Neither a JPEG nor a TIFF-based file.
    Unsupported,
    /// No EXIF data, or none of the chosen fields in it.
    NoField,
    /// The chosen fields hold values that are not dates (blank, zeros), so nothing to shift.
    Invalid,
}

/// Where a date value sits in the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Slot {
    pub field: Field,
    /// File offset of the first character.
    pub offset: usize,
}

/// One value to change: its place, the old bytes and the new text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub slot: Slot,
    pub old: [u8; LEN],
    pub new: String,
}

/// The old bytes of one date slot, for the undo (`restore`).
pub type Saved = (Slot, [u8; LEN]);

impl Change {
    /// What `restore` needs to put the old bytes back.
    pub fn saved(&self) -> Saved {
        (self.slot, self.old)
    }
}

/// A TIFF structure inside `bytes[base..end]` (offsets in it count from `base`).
struct Tiff<'a> {
    bytes: &'a [u8],
    base: usize,
    end: usize,
    little: bool,
}

impl Tiff<'_> {
    fn u16(&self, at: usize) -> Option<usize> {
        let s = self.bytes.get(at..at + 2).filter(|_| at + 2 <= self.end)?;
        let a = [s[0], s[1]];
        Some(usize::from(if self.little {
            u16::from_le_bytes(a)
        } else {
            u16::from_be_bytes(a)
        }))
    }

    fn u32(&self, at: usize) -> Option<usize> {
        let s = self.bytes.get(at..at + 4).filter(|_| at + 4 <= self.end)?;
        let a = [s[0], s[1], s[2], s[3]];
        Some(if self.little {
            u32::from_le_bytes(a)
        } else {
            u32::from_be_bytes(a)
        } as usize)
    }

    /// The entries of the IFD at `offset` (relative to the header): (tag, type, count,
    /// absolute position of the 4 value bytes).
    fn entries(&self, offset: usize) -> Vec<(usize, usize, usize, usize)> {
        let at = self.base + offset;
        let n = self.u16(at).unwrap_or(0).min(1024);
        (0..n)
            .filter_map(|i| {
                let e = at + 2 + i * 12;
                Some((self.u16(e)?, self.u16(e + 2)?, self.u32(e + 4)?, e + 8))
            })
            .collect()
    }

    fn slots(&self) -> Vec<Slot> {
        let mut out = Vec::new();
        let Some(ifd0) = self.u32(self.base + 4) else {
            return out;
        };
        let mut exif_ifd = None;
        let add = |entries: &[(usize, usize, usize, usize)], out: &mut Vec<Slot>| {
            for &(tag, typ, count, value_at) in entries {
                let Some(field) = Field::ALL.into_iter().find(|f| usize::from(f.tag()) == tag)
                else {
                    continue;
                };
                // ASCII (type 2), 20 bytes: the value is stored where the entry points.
                if typ != 2 || count != LEN + 1 {
                    continue;
                }
                let Some(rel) = self.u32(value_at) else {
                    continue;
                };
                let offset = self.base + rel;
                if offset + LEN < self.end.min(self.bytes.len()) {
                    out.push(Slot { field, offset });
                }
            }
        };
        let e0 = self.entries(ifd0);
        for &(tag, typ, _, value_at) in &e0 {
            if tag == 0x8769 && typ == 4 {
                exif_ifd = self.u32(value_at);
            }
        }
        add(&e0, &mut out);
        if let Some(off) = exif_ifd {
            add(&self.entries(off), &mut out);
        }
        out
    }
}

/// The TIFF header at `base`: byte order, or None if it is not one.
fn tiff_at(bytes: &[u8], base: usize, end: usize) -> Option<Tiff<'_>> {
    let h = bytes.get(base..base + 4)?;
    let little = match h {
        [b'I', b'I', 42, 0] => true,
        [b'M', b'M', 0, 42] => false,
        _ => return None,
    };
    Some(Tiff {
        bytes,
        base,
        end,
        little,
    })
}

/// Finds the date values of a JPEG (EXIF in the APP1 segment) or of a TIFF-based file.
pub fn find_slots(bytes: &[u8]) -> Result<Vec<Slot>, Skip> {
    if bytes.starts_with(&[0xFF, 0xD8]) {
        let (base, end) = lossless::exif_tiff(bytes).ok_or(Skip::NoField)?;
        let tiff = tiff_at(bytes, base, end).ok_or(Skip::NoField)?;
        Ok(tiff.slots())
    } else if let Some(tiff) = tiff_at(bytes, 0, bytes.len()) {
        Ok(tiff.slots())
    } else {
        Err(Skip::Unsupported)
    }
}

fn raw_at(bytes: &[u8], slot: Slot) -> [u8; LEN] {
    let mut raw = [0; LEN];
    raw.copy_from_slice(&bytes[slot.offset..slot.offset + LEN]);
    raw
}

fn text_at(bytes: &[u8], slot: Slot) -> String {
    String::from_utf8_lossy(&raw_at(bytes, slot)).into_owned()
}

/// The date values the file has, as written in it.
pub fn read(bytes: &[u8]) -> Result<Vec<(Field, String)>, Skip> {
    Ok(find_slots(bytes)?
        .into_iter()
        .map(|s| (s.field, text_at(bytes, s)))
        .collect())
}

/// What `edit` would change in the chosen `fields`. Fields the file lacks are left out;
/// an error if nothing can be changed at all.
pub fn plan(bytes: &[u8], fields: &[Field], edit: &Edit) -> Result<Vec<Change>, Skip> {
    let slots: Vec<Slot> = find_slots(bytes)?
        .into_iter()
        .filter(|s| fields.contains(&s.field))
        .collect();
    if slots.is_empty() {
        return Err(Skip::NoField);
    }
    let changes: Vec<Change> = slots
        .into_iter()
        .filter_map(|slot| {
            let old = raw_at(bytes, slot);
            let new = edit.apply(&String::from_utf8_lossy(&old))?;
            Some(Change { slot, old, new })
        })
        .collect();
    if changes.is_empty() {
        Err(Skip::Invalid)
    } else {
        Ok(changes)
    }
}

/// Writes the new values over the old ones. Only these bytes change.
pub fn apply(bytes: &mut [u8], changes: &[Change]) {
    for c in changes {
        let at = c.slot.offset;
        bytes[at..at + LEN].copy_from_slice(&c.new.as_bytes()[..LEN]);
    }
}

/// Puts the saved old bytes back (the undo). A value is restored only where the file still
/// has a date slot at that very offset; returns how many were restored.
pub fn restore(bytes: &mut [u8], saved: &[Saved]) -> usize {
    let Ok(slots) = find_slots(bytes) else {
        return 0;
    };
    let mut n = 0;
    for (slot, raw) in saved {
        if slots.contains(slot) {
            bytes[slot.offset..slot.offset + LEN].copy_from_slice(raw);
            n += 1;
        }
    }
    n
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn c(y: i32, mo: u32, d: u32, h: u32, mi: u32, s: u32) -> Civil {
        Civil {
            year: y,
            month: mo,
            day: d,
            hour: h,
            minute: mi,
            second: s,
        }
    }

    /// A JPEG with an EXIF segment holding the given date strings (None: field absent).
    /// IFD0: DateTime; Exif IFD: DateTimeOriginal, DateTimeDigitized. Little or big endian.
    pub(crate) fn jpeg_with_dates(
        little: bool,
        modified: Option<&str>,
        original: Option<&str>,
        digitized: Option<&str>,
    ) -> Vec<u8> {
        let w16 = |v: u16| {
            if little {
                v.to_le_bytes()
            } else {
                v.to_be_bytes()
            }
        };
        let w32 = |v: u32| {
            if little {
                v.to_le_bytes()
            } else {
                v.to_be_bytes()
            }
        };
        let mut tiff = Vec::new();
        tiff.extend_from_slice(if little { b"II*\0" } else { b"MM\0*" });
        tiff.extend_from_slice(&w32(8));
        // IFD0 at 8: entries (DateTime?, ExifIFD pointer)
        let n0 = 1 + u16::from(modified.is_some());
        let ifd0_len = 2 + usize::from(n0) * 12 + 4;
        let exif_ifd_at = 8 + ifd0_len;
        let n1 = u16::from(original.is_some()) + u16::from(digitized.is_some());
        let ifd1_len = 2 + usize::from(n1) * 12 + 4;
        let mut data_at = exif_ifd_at + ifd1_len;
        let mut blobs: Vec<u8> = Vec::new();
        let mut entry = |tag: u16, text: &str, out: &mut Vec<u8>| {
            out.extend_from_slice(&w16(tag));
            out.extend_from_slice(&w16(2));
            out.extend_from_slice(&w32(20));
            out.extend_from_slice(&w32(data_at as u32));
            blobs.extend_from_slice(text.as_bytes());
            blobs.push(0);
            data_at += 20;
        };
        let mut ifd0 = Vec::new();
        ifd0.extend_from_slice(&w16(n0));
        // Tag order: 0x0132 before 0x8769.
        let mut e0 = Vec::new();
        if let Some(m) = modified {
            entry(0x0132, m, &mut e0);
        }
        e0.extend_from_slice(&w16(0x8769));
        e0.extend_from_slice(&w16(4));
        e0.extend_from_slice(&w32(1));
        e0.extend_from_slice(&w32(exif_ifd_at as u32));
        ifd0.extend_from_slice(&e0);
        ifd0.extend_from_slice(&w32(0));
        let mut ifd1 = Vec::new();
        ifd1.extend_from_slice(&w16(n1));
        if let Some(o) = original {
            entry(0x9003, o, &mut ifd1);
        }
        if let Some(d) = digitized {
            entry(0x9004, d, &mut ifd1);
        }
        ifd1.extend_from_slice(&w32(0));
        tiff.extend_from_slice(&ifd0);
        tiff.extend_from_slice(&ifd1);
        tiff.extend_from_slice(&blobs);
        let mut app1 = vec![0xFF, 0xE1];
        app1.extend_from_slice(&((2 + 6 + tiff.len()) as u16).to_be_bytes());
        app1.extend_from_slice(b"Exif\0\0");
        app1.extend_from_slice(&tiff);
        let base = crate::files::lossless::tests::quadrants(16, 16, None);
        let mut out = base[..2].to_vec();
        out.extend_from_slice(&app1);
        out.extend_from_slice(&base[2..]);
        out
    }

    #[test]
    fn days_and_back() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(2000, 3, 1), 11_017);
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(-1), (1969, 12, 31));
        for z in [-800_000, -1, 0, 59, 60, 11_016, 11_017, 19_000, 2_000_000] {
            let (y, m, d) = civil_from_days(z);
            assert_eq!(days_from_civil(y, m, d), z);
        }
    }

    #[test]
    fn leap_years_and_month_ends() {
        let t = |a: Civil, secs: i64| a.shifted(secs).unwrap();
        // 2024 is a leap year, 1900 and 2100 are not, 2000 is.
        assert_eq!(
            t(c(2024, 2, 28, 12, 0, 0), 86_400),
            c(2024, 2, 29, 12, 0, 0)
        );
        assert_eq!(t(c(2023, 2, 28, 12, 0, 0), 86_400), c(2023, 3, 1, 12, 0, 0));
        assert_eq!(t(c(2100, 2, 28, 0, 0, 0), 86_400), c(2100, 3, 1, 0, 0, 0));
        assert_eq!(t(c(2000, 2, 28, 0, 0, 0), 86_400), c(2000, 2, 29, 0, 0, 0));
        assert_eq!(t(c(2024, 1, 31, 23, 59, 59), 1), c(2024, 2, 1, 0, 0, 0));
        assert_eq!(t(c(2024, 12, 31, 23, 59, 59), 1), c(2025, 1, 1, 0, 0, 0));
    }

    #[test]
    fn negative_shifts_cross_boundaries() {
        let t = |a: Civil, secs: i64| a.shifted(secs).unwrap();
        assert_eq!(t(c(2025, 1, 1, 0, 0, 0), -1), c(2024, 12, 31, 23, 59, 59));
        assert_eq!(
            t(c(2025, 1, 1, 1, 0, 0), -2 * 3600),
            c(2024, 12, 31, 23, 0, 0)
        );
        assert_eq!(t(c(2024, 3, 1, 0, 0, 0), -86_400), c(2024, 2, 29, 0, 0, 0));
        assert_eq!(
            t(c(2024, 3, 1, 0, 0, 0), -366 * 86_400),
            c(2023, 3, 1, 0, 0, 0)
        );
        // Out of range gives None.
        assert!(c(1, 1, 1, 0, 0, 0).shifted(-1).is_none());
        assert!(c(9999, 12, 31, 23, 59, 59).shifted(1).is_none());
    }

    #[test]
    fn parsing() {
        assert_eq!(
            Civil::parse_exif("2024:05:01 12:30:15"),
            Some(c(2024, 5, 1, 12, 30, 15))
        );
        assert_eq!(Civil::parse_exif("0000:00:00 00:00:00"), None);
        assert_eq!(Civil::parse_exif("                   "), None);
        assert_eq!(Civil::parse_exif("2023:02:29 00:00:00"), None);
        assert_eq!(Civil::parse_exif("2024:05:01 24:00:00"), None);
        assert_eq!(Civil::parse_exif("2024-05-01 12:30:15"), None);
        assert_eq!(
            Civil::parse_loose("2024-05-01", "12:30"),
            Some(c(2024, 5, 1, 12, 30, 0))
        );
        assert_eq!(
            Civil::parse_loose("2024.5.1", "1:2:3"),
            Some(c(2024, 5, 1, 1, 2, 3))
        );
        assert_eq!(Civil::parse_loose("2024-13-01", "12:30"), None);
        assert_eq!(Civil::parse_loose("hello", "12:30"), None);
        assert_eq!(c(2024, 5, 1, 12, 30, 15).to_exif(), "2024:05:01 12:30:15");
    }

    #[test]
    fn finds_and_edits_only_the_date_bytes() {
        for little in [true, false] {
            let jpeg = jpeg_with_dates(
                little,
                Some("2020:01:01 00:00:00"),
                Some("2024:05:01 12:00:00"),
                Some("2024:05:01 12:00:05"),
            );
            assert_eq!(read(&jpeg).unwrap().len(), 3);
            let edit = Edit::Shift(3600);
            let changes = plan(&jpeg, &Field::ALL, &edit).unwrap();
            let mut out = jpeg.clone();
            apply(&mut out, &changes);
            assert_eq!(out.len(), jpeg.len());
            let diff: Vec<usize> = (0..jpeg.len()).filter(|&i| jpeg[i] != out[i]).collect();
            // Every changed byte lies inside one of the three 19-character values.
            assert!(!diff.is_empty());
            for i in &diff {
                assert!(
                    changes
                        .iter()
                        .any(|c| (c.slot.offset..c.slot.offset + LEN).contains(i))
                );
            }
            let after = read(&out).unwrap();
            assert!(after.contains(&(Field::Original, "2024:05:01 13:00:00".into())));
            assert!(after.contains(&(Field::Modified, "2020:01:01 01:00:00".into())));
            // Undo: the old texts back, byte for byte.
            let mut back = out.clone();
            let saved: Vec<Saved> = changes.iter().map(Change::saved).collect();
            assert_eq!(restore(&mut back, &saved), 3);
            assert_eq!(back, jpeg);
        }
    }

    #[test]
    fn restore_is_byte_exact_for_non_ascii_old_values() {
        // 17 ASCII characters plus a two-byte letter: 19 bytes, but not a valid date.
        let odd = "2024:05:01 12:00:é";
        assert_eq!(odd.len(), LEN);
        let jpeg = jpeg_with_dates(true, None, Some(odd), None);
        let set = Edit::Set(c(2025, 1, 2, 3, 4, 5));
        let changes = plan(&jpeg, &Field::ALL, &set).unwrap();
        let mut out = jpeg.clone();
        apply(&mut out, &changes);
        assert_ne!(out, jpeg);
        let saved: Vec<Saved> = changes.iter().map(Change::saved).collect();
        assert_eq!(restore(&mut out, &saved), 1);
        assert_eq!(out, jpeg);
    }

    #[test]
    fn restore_gives_a_field_that_appears_twice_each_its_own_old_value() {
        // DateTime in IFD0 is relabelled DateTimeOriginal: the field now has two slots.
        let mut jpeg = jpeg_with_dates(
            true,
            Some("2020:01:01 00:00:00"),
            Some("2024:05:01 12:00:00"),
            None,
        );
        let tiff = jpeg.windows(4).position(|w| w == b"II*\0").unwrap();
        // IFD0 starts at 8: count (2 bytes), then the first entry's tag.
        jpeg[tiff + 10..tiff + 12].copy_from_slice(&0x9003u16.to_le_bytes());
        let slots = find_slots(&jpeg).unwrap();
        assert_eq!(slots.len(), 2);
        assert!(slots.iter().all(|s| s.field == Field::Original));
        let changes = plan(&jpeg, &[Field::Original], &Edit::Shift(3600)).unwrap();
        assert_eq!(changes.len(), 2);
        let mut out = jpeg.clone();
        apply(&mut out, &changes);
        let saved: Vec<Saved> = changes.iter().map(Change::saved).collect();
        assert_eq!(restore(&mut out, &saved), 2);
        assert_eq!(out, jpeg);
        // Slots that are not at a saved offset are never written.
        let mut other = jpeg_with_dates(true, None, Some("2024:05:01 12:00:00"), None);
        let copy = other.clone();
        assert_eq!(restore(&mut other, &saved), 0);
        assert_eq!(other, copy);
    }

    #[test]
    fn only_chosen_fields_change() {
        let jpeg = jpeg_with_dates(
            true,
            Some("2020:01:01 00:00:00"),
            Some("2024:05:01 12:00:00"),
            None,
        );
        let changes = plan(&jpeg, &[Field::Original], &Edit::Shift(60)).unwrap();
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].new, "2024:05:01 12:01:00");
        // Asking for a field the file lacks.
        assert_eq!(
            plan(&jpeg, &[Field::Digitized], &Edit::Shift(60)),
            Err(Skip::NoField)
        );
    }

    #[test]
    fn skip_rules() {
        // No EXIF at all.
        let plain = crate::files::lossless::tests::quadrants(16, 16, None);
        assert_eq!(
            plan(&plain, &Field::ALL, &Edit::Shift(1)),
            Err(Skip::NoField)
        );
        // Not a JPEG or TIFF.
        assert_eq!(
            plan(b"\x89PNG\r\n\x1a\nxxxx", &Field::ALL, &Edit::Shift(1)),
            Err(Skip::Unsupported)
        );
        // Zeros / blanks cannot be shifted, but can be set.
        let zero = jpeg_with_dates(true, None, Some("0000:00:00 00:00:00"), None);
        assert_eq!(
            plan(&zero, &Field::ALL, &Edit::Shift(1)),
            Err(Skip::Invalid)
        );
        let set = Edit::Set(c(2024, 5, 1, 12, 0, 0));
        assert_eq!(
            plan(&zero, &Field::ALL, &set).unwrap()[0].new,
            "2024:05:01 12:00:00"
        );
        let blank = jpeg_with_dates(false, None, Some("                   "), None);
        assert_eq!(
            plan(&blank, &Field::ALL, &Edit::Shift(1)),
            Err(Skip::Invalid)
        );
    }

    #[test]
    fn tiff_files_work_too() {
        // A little endian TIFF file whose IFD0 has DateTime only.
        let mut t = b"II*\0".to_vec();
        t.extend_from_slice(&8u32.to_le_bytes());
        t.extend_from_slice(&1u16.to_le_bytes());
        t.extend_from_slice(&0x0132u16.to_le_bytes());
        t.extend_from_slice(&2u16.to_le_bytes());
        t.extend_from_slice(&20u32.to_le_bytes());
        t.extend_from_slice(&26u32.to_le_bytes());
        t.extend_from_slice(&0u32.to_le_bytes());
        t.extend_from_slice(b"2024:05:01 12:00:00\0");
        let changes = plan(&t, &Field::ALL, &Edit::Shift(-86_400)).unwrap();
        let mut out = t.clone();
        apply(&mut out, &changes);
        assert_eq!(&out[26..45], b"2024:04:30 12:00:00");
    }
}
