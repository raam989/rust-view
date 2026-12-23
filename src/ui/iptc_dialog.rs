//! The "Edit IPTC" window: title, description, keywords, author and copyright of one file
//! (all prefilled) or of several (a "change" tick per field).

use std::path::PathBuf;

use eframe::egui::{self, RichText};

use super::dialogs::Answer;
use crate::files::batch::IptcJob;
use crate::i18n::{t, t_count};
use crate::meta::iptc::Iptc;
use crate::meta::iptc_write::{IptcEdit, KeywordMode, parse_keywords};
use crate::theme::Palette;

/// The five fields in window order.
const FIELDS: [(&str, u8); 5] = [
    ("iptc.f_title", crate::meta::iptc::TITLE),
    ("iptc.f_caption", crate::meta::iptc::CAPTION),
    ("iptc.f_keywords", crate::meta::iptc::KEYWORDS),
    ("iptc.f_byline", crate::meta::iptc::BYLINE),
    ("iptc.f_copyright", crate::meta::iptc::COPYRIGHT),
];

pub struct IptcDialog {
    pub targets: Vec<PathBuf>,
    /// The texts in the boxes (keywords comma separated).
    text: [String; 5],
    /// One file: the texts as the file has them (only changed fields are written).
    initial: [String; 5],
    /// Several files: the field is changed.
    change: [bool; 5],
    mode: KeywordMode,
    keep_date: bool,
}

impl IptcDialog {
    /// `current`: the IPTC of the file (one target only); `keep_date`: the saved choice.
    pub fn new(targets: Vec<PathBuf>, current: Option<&Iptc>, keep_date: bool) -> Self {
        let mut text: [String; 5] = Default::default();
        if let (Some(iptc), 1) = (current, targets.len()) {
            for (slot, (_, number)) in text.iter_mut().zip(FIELDS) {
                *slot = iptc
                    .texts(number)
                    .join(if number == FIELDS[2].1 { ", " } else { "\n" });
            }
            // The first value only for the single value fields.
            for i in [0, 1, 3, 4] {
                text[i] = iptc.text(FIELDS[i].1).unwrap_or_default();
            }
        }
        Self {
            targets,
            initial: text.clone(),
            text,
            change: [false; 5],
            mode: KeywordMode::Add,
            keep_date,
        }
    }

    fn multi(&self) -> bool {
        self.targets.len() > 1
    }

    /// The change the inputs describe (None: nothing to do yet).
    pub fn job(&self) -> Option<IptcJob> {
        let on = |i: usize| {
            if self.multi() {
                self.change[i]
            } else {
                self.text[i].trim() != self.initial[i].trim()
            }
        };
        let field = |i: usize| on(i).then(|| self.text[i].clone());
        let mode = if self.multi() {
            self.mode
        } else {
            KeywordMode::Replace
        };
        let edit = IptcEdit {
            title: field(0),
            caption: field(1),
            keywords: on(2).then(|| (parse_keywords(&self.text[2]), mode)),
            byline: field(3),
            copyright: field(4),
        };
        (edit != IptcEdit::default()).then_some(IptcJob {
            edit,
            keep_date: self.keep_date,
        })
    }

    pub fn show(&mut self, ctx: &egui::Context, palette: &Palette) -> Answer<IptcJob> {
        let mut answer = Answer::Open;
        let multi = self.multi();
        let modal = egui::Modal::new(egui::Id::unique("iptc")).show(ctx, |ui| {
            ui.set_width(460.0);
            ui.label(RichText::new(t("iptc.title")));
            ui.label(
                RichText::new(t_count("iptc.files", self.targets.len(), &[])).color(palette.grey),
            );
            let hint = if multi {
                "iptc.hint_batch"
            } else {
                "iptc.hint_single"
            };
            ui.label(RichText::new(t(hint)).size(11.0).color(palette.grey));
            ui.add_space(8.0);
            for (i, (key, _)) in FIELDS.iter().enumerate() {
                if multi {
                    ui.checkbox(&mut self.change[i], t(key));
                } else {
                    ui.label(t(key));
                }
                let edit = match i {
                    1 => egui::TextEdit::multiline(&mut self.text[i]).desired_rows(4),
                    _ => egui::TextEdit::singleline(&mut self.text[i]),
                };
                let edit = if i == 2 {
                    edit.hint_text(t("iptc.kw_hint"))
                } else {
                    edit
                };
                // Typing into a field of several files ticks it.
                if ui.add(edit.desired_width(f32::INFINITY)).changed() {
                    self.change[i] = true;
                }
                if i == 2 && multi {
                    ui.horizontal(|ui| {
                        ui.radio_value(&mut self.mode, KeywordMode::Add, t("iptc.kw_add"));
                        ui.radio_value(&mut self.mode, KeywordMode::Replace, t("iptc.kw_replace"));
                    });
                }
                ui.add_space(4.0);
            }
            ui.checkbox(&mut self.keep_date, t("iptc.keep_date"));
            ui.add_space(10.0);
            let job = self.job();
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let ok =
                        egui::Button::new(RichText::new(t("iptc.ok")).color(palette.accent_fg))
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

    /// Developer view: the batch window with the title ticked and the keyword mode "add".
    #[cfg(feature = "dev-tools")]
    pub fn dev_batch_demo(&mut self) {
        self.change[0] = true;
        self.text[0] = "Teszt cím".into(); // unicode sample
        self.mode = KeywordMode::Add;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::meta::iptc::Dataset;

    fn iptc() -> Iptc {
        let ds = |number, data: &str| Dataset {
            record: 2,
            number,
            data: data.as_bytes().to_vec(),
        };
        Iptc {
            datasets: vec![
                Dataset {
                    record: 1,
                    number: crate::meta::iptc::CHARSET,
                    data: vec![0x1B, 0x25, 0x47],
                },
                ds(5, "Title"),
                ds(25, "a"),
                ds(25, "b"),
            ],
        }
    }

    #[test]
    fn single_file_writes_only_what_changed() {
        let mut d = IptcDialog::new(vec!["a.jpg".into()], Some(&iptc()), true);
        assert_eq!(d.text[0], "Title");
        assert_eq!(d.text[2], "a, b");
        assert!(d.job().is_none());
        d.text[2] = "b; c".into();
        let job = d.job().unwrap();
        assert_eq!(job.edit.title, None);
        assert_eq!(
            job.edit.keywords,
            Some((vec!["b".into(), "c".into()], KeywordMode::Replace))
        );
        // Emptying a field is a change too (it removes the field).
        d.text[2] = "a, b".into();
        d.text[0].clear();
        assert_eq!(d.job().unwrap().edit.title, Some(String::new()));
    }

    #[test]
    fn several_files_need_ticks() {
        let mut d = IptcDialog::new(vec!["a.jpg".into(), "b.jpg".into()], None, false);
        assert!(d.job().is_none());
        d.text[3] = "me".into();
        assert!(d.job().is_none(), "typing without a tick does nothing here");
        d.change[3] = true;
        d.change[2] = true;
        d.text[2] = "x".into();
        d.mode = KeywordMode::Add;
        let job = d.job().unwrap();
        assert_eq!(job.edit.byline.as_deref(), Some("me"));
        assert_eq!(
            job.edit.keywords,
            Some((vec!["x".into()], KeywordMode::Add))
        );
        assert!(!job.keep_date);
    }
}
