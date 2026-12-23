//! "Change EXIF date": opening the dialog, running the change as a batch, developer actions.

use std::path::PathBuf;

#[cfg(feature = "dev-tools")]
use eframe::egui;

use super::RustViewApp;
#[cfg(feature = "dev-tools")]
use crate::files::batch::DateJob;
use crate::meta::dates::Civil;
#[cfg(feature = "dev-tools")]
use crate::meta::dates::{Edit, Field};
use crate::ui::exif_date_dialog::ExifDateDialog;

/// How many files' dates the dialog reads for its preview.
const PREVIEW: usize = 5;

/// Now, as a local wall clock time (for a first value when a file has no date).
pub(super) fn now_local() -> Civil {
    let unix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    Civil::from_secs(unix + crate::platform::local_offset(unix)).unwrap_or(Civil {
        year: 2000,
        month: 1,
        day: 1,
        hour: 0,
        minute: 0,
        second: 0,
    })
}

/// "+1h", "-2d", "+1h30m", "90s": a signed shift in seconds (developer actions).
#[cfg(any(test, feature = "dev-tools"))]
pub fn parse_shift(text: &str) -> Option<i64> {
    let (sign, rest) = match text.as_bytes().first()? {
        b'-' => (-1, &text[1..]),
        b'+' => (1, &text[1..]),
        _ => (1, text),
    };
    let mut total = 0i64;
    let mut number = String::new();
    for c in rest.chars() {
        if c.is_ascii_digit() {
            number.push(c);
            continue;
        }
        let unit = match c {
            'd' => 86_400,
            'h' => 3600,
            'm' => 60,
            's' => 1,
            _ => return None,
        };
        total += number.parse::<i64>().ok()? * unit;
        number.clear();
    }
    (number.is_empty() && total != 0).then_some(sign * total)
}

impl RustViewApp {
    /// The files the date change acts on: the grid's selection, else the shown file.
    fn date_targets(&self) -> Vec<PathBuf> {
        match &self.grid {
            Some(g) => g.targets(self.folder.as_ref()),
            None => self.wanted.iter().cloned().collect(),
        }
    }

    /// Opens the dialog for `targets`.
    pub(super) fn open_exif_date_dialog(&mut self, targets: Vec<PathBuf>) {
        if targets.is_empty() || self.grid_op.is_some() {
            return;
        }
        let preview: Vec<_> = targets
            .iter()
            .take(PREVIEW)
            .map(|p| {
                let name = crate::files::name_of(p);
                (name, crate::meta::read_dates(p))
            })
            .collect();
        self.files.exif_date = Some(ExifDateDialog::new(targets, preview, now_local()));
    }

    /// The menu item / action on the shown file (or the grid's selection).
    pub(super) fn exif_date_action(&mut self) {
        let targets = self.date_targets();
        self.open_exif_date_dialog(targets);
    }

    /// Developer actions: `exif-date-dialog`, `exif-date-dialog-shift:+1h`,
    /// `exif-date-shift:+1h`, `exif-date-set:2024-05-01 12:00:00` (the last two do it at
    /// once, on the shown file or the selection: copies of images only!).
    #[cfg(feature = "dev-tools")]
    pub(super) fn dev_exif_date(&mut self, name: &str, ctx: &egui::Context) -> bool {
        let edit_of = |arg: &str, shift: bool| -> Option<Edit> {
            if shift {
                parse_shift(arg).map(Edit::Shift)
            } else {
                let (d, t) = arg.split_once(' ')?;
                Civil::parse_loose(d, t).map(Edit::Set)
            }
        };
        if name == "exif-date-dialog" {
            self.exif_date_action();
            return true;
        }
        if let Some(arg) = name.strip_prefix("exif-date-dialog-shift:") {
            self.exif_date_action();
            if let (Some(d), Some(e)) = (self.files.exif_date.as_mut(), edit_of(arg, true)) {
                d.dev_set(e);
            }
            return true;
        }
        let (arg, shift) = if let Some(a) = name.strip_prefix("exif-date-shift:") {
            (a, true)
        } else if let Some(a) = name.strip_prefix("exif-date-set:") {
            (a, false)
        } else {
            return false;
        };
        let Some(edit) = edit_of(arg, shift) else {
            log::warn!("bad developer action {name}");
            return true;
        };
        let job = DateJob {
            fields: Field::ALL.to_vec(),
            edit,
            set_mtime: false,
        };
        let targets = self.date_targets();
        self.start_exif_dates(targets, job);
        ctx.request_repaint();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shifts_parse() {
        assert_eq!(parse_shift("+1h"), Some(3600));
        assert_eq!(parse_shift("-2d"), Some(-172_800));
        assert_eq!(parse_shift("+1h30m"), Some(5400));
        assert_eq!(parse_shift("90s"), Some(90));
        assert_eq!(parse_shift("+1"), None);
        assert_eq!(parse_shift("+0h"), None);
        assert_eq!(parse_shift("x"), None);
        assert_eq!(parse_shift(""), None);
    }
}
