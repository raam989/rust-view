//! The "Change EXIF date" window: set the dates to one value or shift them, with a preview
//! of the first files.

use std::path::PathBuf;

use eframe::egui::{self, RichText};

use super::dialogs::Answer;
use crate::files::batch::DateJob;
use crate::i18n::{t, t_count};
use crate::meta::dates::{Civil, Edit, Field};
use crate::theme::Palette;

/// How many files the preview lists.
const PREVIEW: usize = 5;

/// A file name and its date values (None: no EXIF dates in it).
pub type PreviewFile = (String, Option<Vec<(Field, String)>>);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Set,
    Shift,
}

pub struct ExifDateDialog {
    pub targets: Vec<PathBuf>,
    /// The first files and their date values as they are now (None: no EXIF date at all).
    preview: Vec<PreviewFile>,
    pub mode: Mode,
    date: String,
    time: String,
    /// Days, hours, minutes, seconds.
    shift: [i64; 4],
    fields: [bool; 3],
    set_mtime: bool,
}

impl ExifDateDialog {
    /// `preview`: the dates of the first files (read by the caller); the "Set to" fields
    /// start from the first file's date taken.
    pub fn new(targets: Vec<PathBuf>, preview: Vec<PreviewFile>, now: Civil) -> Self {
        let start = preview
            .first()
            .and_then(|(_, dates)| dates.as_ref())
            .and_then(|dates| {
                let by = |f| dates.iter().find(|(x, _)| *x == f);
                by(Field::Original).or_else(|| dates.first())
            })
            .and_then(|(_, text)| Civil::parse_exif(text))
            .unwrap_or(now);
        let shown = start.to_display();
        let (date, time) = shown.split_once(' ').unwrap_or((&shown, "00:00:00"));
        Self {
            targets,
            preview,
            mode: Mode::Set,
            date: date.to_owned(),
            time: time.to_owned(),
            shift: [0; 4],
            fields: [true; 3],
            set_mtime: false,
        }
    }

    /// The edit the inputs describe, if they are valid.
    pub fn edit(&self) -> Option<Edit> {
        match self.mode {
            Mode::Set => Civil::parse_loose(&self.date, &self.time).map(Edit::Set),
            Mode::Shift => {
                let [d, h, m, s] = self.shift;
                let secs = d
                    .checked_mul(86_400)?
                    .checked_add(h.checked_mul(3600)?)?
                    .checked_add(m.checked_mul(60)?)?
                    .checked_add(s)?;
                (secs != 0).then_some(Edit::Shift(secs))
            }
        }
    }

    pub fn job(&self) -> Option<DateJob> {
        let fields: Vec<Field> = Field::ALL
            .into_iter()
            .zip(self.fields)
            .filter_map(|(f, on)| on.then_some(f))
            .collect();
        if fields.is_empty() {
            return None;
        }
        Some(DateJob {
            fields,
            edit: self.edit()?,
            set_mtime: self.set_mtime,
        })
    }

    /// Preview line of one file: the old and the new value of the first chosen field it has.
    fn preview_line(&self, dates: &Option<Vec<(Field, String)>>) -> Option<(String, String)> {
        let job = self.job()?;
        let dates = dates.as_ref()?;
        let (_, old) = job
            .fields
            .iter()
            .find_map(|f| dates.iter().find(|(x, _)| x == f))?;
        let new = job.edit.apply(old)?;
        let show = |s: &str| Civil::parse_exif(s).map_or_else(|| s.to_owned(), |c| c.to_display());
        Some((show(old), show(&new)))
    }

    pub fn show(&mut self, ctx: &egui::Context, palette: &Palette) -> Answer<DateJob> {
        let mut answer = Answer::Open;
        let modal = egui::Modal::new(egui::Id::unique("exif_date")).show(ctx, |ui| {
            ui.set_width(440.0);
            ui.label(RichText::new(t("exifdate.title")));
            ui.label(
                RichText::new(t_count("exifdate.files", self.targets.len(), &[]))
                    .color(palette.grey),
            );
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.mode, Mode::Set, t("exifdate.mode_set"));
                ui.selectable_value(&mut self.mode, Mode::Shift, t("exifdate.mode_shift"));
            });
            ui.add_space(6.0);
            match self.mode {
                Mode::Set => {
                    ui.horizontal(|ui| {
                        ui.label(t("exifdate.date"));
                        ui.add(
                            egui::TextEdit::singleline(&mut self.date)
                                .desired_width(100.0)
                                .hint_text("2024-05-01"),
                        );
                        ui.label(t("exifdate.time"));
                        ui.add(
                            egui::TextEdit::singleline(&mut self.time)
                                .desired_width(80.0)
                                .hint_text("12:30:00"),
                        );
                    });
                }
                Mode::Shift => {
                    ui.horizontal(|ui| {
                        let names = ["days", "hours", "minutes", "seconds"];
                        for (value, name) in self.shift.iter_mut().zip(names) {
                            ui.label(t(&format!("exifdate.{name}")));
                            ui.add(egui::DragValue::new(value).range(-100_000..=100_000));
                        }
                    });
                }
            }
            ui.add_space(8.0);
            ui.label(
                RichText::new(t("exifdate.fields"))
                    .size(11.0)
                    .color(palette.grey),
            );
            for (on, key) in self.fields.iter_mut().zip([
                "exifdate.f_original",
                "exifdate.f_digitized",
                "exifdate.f_modified",
            ]) {
                ui.checkbox(on, t(key));
            }
            ui.add_space(4.0);
            ui.checkbox(&mut self.set_mtime, t("exifdate.set_mtime"));
            ui.add_space(8.0);
            ui.label(
                RichText::new(t("exifdate.preview"))
                    .size(11.0)
                    .color(palette.grey),
            );
            for (name, dates) in &self.preview {
                let text = match self.preview_line(dates) {
                    Some((old, new)) => format!("{name}:  {old}  →  {new}"),
                    None if self.job().is_none() => name.clone(),
                    None => format!("{name}:  {}", t("exifdate.no_date")),
                };
                ui.add(egui::Label::new(text).truncate());
            }
            if self.targets.len() > PREVIEW {
                ui.label(
                    RichText::new(t_count("exifdate.more", self.targets.len() - PREVIEW, &[]))
                        .color(palette.grey),
                );
            }
            let job = self.job();
            if job.is_none() && self.fields.iter().any(|&f| f) && self.mode == Mode::Set {
                ui.add_space(4.0);
                ui.label(RichText::new(t("exifdate.invalid")).color(palette.danger));
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let ok =
                        egui::Button::new(RichText::new(t("exifdate.ok")).color(palette.accent_fg))
                            .fill(palette.accent);
                    if ui.add_enabled(job.is_some(), ok).clicked()
                        && let Some(job) = job
                    {
                        answer = Answer::Done(job);
                    }
                    if ui.button(t("files.cancel")).clicked() {
                        answer = Answer::Cancel;
                    }
                });
            });
        });
        if modal.should_close() && matches!(answer, Answer::Open) {
            answer = Answer::Cancel;
        }
        answer
    }

    /// Developer view: set the inputs.
    #[cfg(any(test, feature = "dev-tools"))]
    pub fn dev_set(&mut self, edit: Edit) {
        match edit {
            Edit::Set(c) => {
                self.mode = Mode::Set;
                let shown = c.to_display();
                let (d, tm) = shown.split_once(' ').unwrap_or((&shown, "00:00:00"));
                self.date = d.to_owned();
                self.time = tm.to_owned();
            }
            Edit::Shift(secs) => {
                self.mode = Mode::Shift;
                self.shift = [
                    secs / 86_400,
                    secs % 86_400 / 3600,
                    secs % 3600 / 60,
                    secs % 60,
                ];
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dialog() -> ExifDateDialog {
        let now = Civil::parse_exif("2030:01:01 00:00:00").unwrap();
        ExifDateDialog::new(
            vec![PathBuf::from("a.jpg")],
            vec![(
                "a.jpg".into(),
                Some(vec![(Field::Original, "2024:05:01 12:30:15".into())]),
            )],
            now,
        )
    }

    #[test]
    fn starts_from_the_first_file_and_builds_jobs() {
        let mut d = dialog();
        assert_eq!(d.date, "2024-05-01");
        assert_eq!(d.time, "12:30:15");
        let job = d.job().unwrap();
        assert_eq!(job.fields, Field::ALL.to_vec());
        assert!(matches!(job.edit, Edit::Set(c) if c.hour == 12));
        d.dev_set(Edit::Shift(-(86_400 + 3600 + 61)));
        assert_eq!(d.shift, [-1, -1, -1, -1]);
        assert_eq!(d.edit(), Some(Edit::Shift(-(86_400 + 3600 + 60 + 1))));
        let (old, new) = d.preview_line(&d.preview[0].1).unwrap();
        assert_eq!(
            (old.as_str(), new.as_str()),
            ("2024-05-01 12:30:15", "2024-04-30 11:29:14")
        );
        // A zero shift or no fields: nothing to do.
        d.shift = [0; 4];
        assert!(d.job().is_none());
        d.shift = [1, 0, 0, 0];
        d.fields = [false; 3];
        assert!(d.job().is_none());
        d.fields = [true, false, false];
        d.mode = Mode::Set;
        d.date = "2024-02-30".into();
        assert!(d.job().is_none());
    }
}
