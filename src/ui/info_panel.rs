//! The info panel (I): the metadata of the shown file in groups, values selectable.

use eframe::egui::{self, Align2, FontId, RichText, Sense, vec2};

use crate::i18n::{decimal, file_size, t, t_args};
use crate::marks::Mark;
use crate::meta::{self, DateValue, Info};
use crate::theme::Palette;

/// Width reserved for the labels.
const LABEL_W: f32 = 96.0;

/// One line: label and value (and an address the value links to).
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub label: String,
    pub value: String,
    pub link: Option<String>,
}

/// A titled group of rows.
#[derive(Debug, Clone, PartialEq)]
pub struct Group {
    pub title: String,
    pub rows: Vec<Row>,
}

/// What the user did in the panel.
pub enum Event {
    OpenUrl(String),
}

/// A number written with the language's decimal separator ("2.8" -> "2,8").
fn local(number: &str) -> String {
    number.replace('.', &t("format.decimal_separator"))
}

fn date_text(d: &DateValue) -> String {
    match &d.offset {
        Some(o) => format!("{} {o}", d.text),
        None => d.text.clone(),
    }
}

/// "2024-05-01 12:30:15" in local time from Unix seconds.
fn local_time(unix: i64) -> String {
    let wall = unix + crate::platform::local_offset(unix);
    crate::meta::dates::Civil::from_secs(wall)
        .map(|c| c.to_display())
        .unwrap_or_default()
}

/// The groups to show; groups without anything in them are left out. `mark`: the file's.
pub fn groups(info: &Info, mark: Option<Mark>) -> Vec<Group> {
    let mut out = Vec::new();
    let group = |out: &mut Vec<Group>, title: &str, rows: Vec<(&str, Option<String>)>| {
        let rows: Vec<Row> = rows
            .into_iter()
            .filter_map(|(label, value)| {
                Some(Row {
                    label: t(label),
                    value: value.filter(|v| !v.is_empty())?,
                    link: None,
                })
            })
            .collect();
        if !rows.is_empty() {
            out.push(Group {
                title: t(title),
                rows,
            });
        }
    };

    let f = &info.file;
    group(
        &mut out,
        "info.g_file",
        vec![
            ("info.name", Some(f.name.clone())),
            (
                "info.mark",
                mark.map(|m| {
                    t(match m {
                        Mark::Favourite => "marks.favourite",
                        Mark::Rejected => "marks.rejected",
                    })
                }),
            ),
            ("info.folder", Some(f.folder.clone())),
            ("info.size", (f.size > 0).then(|| file_size(f.size))),
            ("info.modified", f.modified.map(local_time)),
            ("info.format", Some(f.format.clone())),
            (
                "info.pixels",
                f.pixels.map(|[w, h]| {
                    let mp = f64::from(w) * f64::from(h) / 1e6;
                    format!("{w} × {h} ({} MP)", decimal(mp))
                }),
            ),
            ("info.profile", f.profile.clone()),
            (
                "info.depth",
                f.bit_depth
                    .map(|n| t_args("info.bits", &[("n", &n.to_string())])),
            ),
        ],
    );

    let c = &info.camera;
    group(
        &mut out,
        "info.g_camera",
        vec![
            ("info.make", c.make.clone()),
            ("info.model", c.model.clone()),
            ("info.lens", c.lens.clone()),
        ],
    );

    let e = &info.exposure;
    group(
        &mut out,
        "info.g_exposure",
        vec![
            (
                "info.time",
                e.time
                    .map(|(n, d)| format!("{} s", local(&meta::exposure_time_text(n, d)))),
            ),
            (
                "info.aperture",
                e.f_number
                    .map(|v| format!("f/{}", local(&format!("{v:.1}")))),
            ),
            ("info.iso", e.iso.map(|v| format!("ISO {v}"))),
            (
                "info.focal",
                e.focal_length
                    .map(|v| format!("{} mm", local(&format!("{v:.1}")))),
            ),
            ("info.focal35", e.focal_35.map(|v| format!("{v} mm"))),
            (
                "info.flash",
                e.flash.map(|v| {
                    t(if v & 1 == 1 {
                        "info.flash_fired"
                    } else {
                        "info.flash_off"
                    })
                }),
            ),
            (
                "info.bias",
                e.bias.map(|v| format!("{} EV", local(&format!("{v:+.1}")))),
            ),
            (
                "info.metering",
                e.metering.map(|m| {
                    let key = if m <= 6 {
                        format!("info.metering_{m}")
                    } else {
                        "info.metering_255".to_owned()
                    };
                    t(&key)
                }),
            ),
        ],
    );

    let d = &info.dates;
    group(
        &mut out,
        "info.g_dates",
        vec![
            ("info.taken", d.original.as_ref().map(date_text)),
            ("info.digitized", d.digitized.as_ref().map(date_text)),
            ("info.changed", d.modified.as_ref().map(date_text)),
        ],
    );

    if let Some(g) = &info.gps {
        let mut rows = vec![
            ("info.lat", Some(local(&meta::dms_text(g.lat, 'N', 'S')))),
            ("info.lon", Some(local(&meta::dms_text(g.lon, 'E', 'W')))),
            ("info.decimal", Some(format!("{:.6}, {:.6}", g.lat, g.lon))),
            (
                "info.altitude",
                g.altitude
                    .map(|a| format!("{} m", local(&format!("{a:.0}")))),
            ),
        ];
        // The link row: its value is the text of the link, the address goes with it.
        rows.push(("info.open_map", Some(t("info.open_map"))));
        group(&mut out, "info.g_gps", rows);
        if let Some(last) = out.last_mut().and_then(|g| g.rows.last_mut()) {
            last.label = String::new();
            last.link = Some(meta::map_url(g.lat, g.lon));
        }
    }

    let i = &info.iptc;
    group(
        &mut out,
        "info.g_iptc",
        vec![
            ("info.i_title", i.title.clone()),
            ("info.i_caption", i.caption.clone()),
            ("info.i_keywords", Some(i.keywords.join(", "))),
            ("info.i_byline", i.byline.clone()),
            ("info.i_copyright", i.copyright.clone()),
        ],
    );
    out
}

fn row(ui: &mut egui::Ui, r: &Row, palette: &Palette) -> Option<Event> {
    let mut event = None;
    ui.horizontal_top(|ui| {
        let galley = ui.painter().layout(
            r.label.clone(),
            FontId::proportional(12.0),
            palette.grey,
            LABEL_W - 6.0,
        );
        let (rect, _) = ui.allocate_exact_size(vec2(LABEL_W, galley.size().y), Sense::hover());
        ui.painter().galley(rect.min, galley, palette.grey);
        if let Some(url) = &r.link {
            if ui.link(&r.value).clicked() {
                event = Some(Event::OpenUrl(url.clone()));
            }
        } else {
            ui.add(egui::Label::new(&r.value).selectable(true).wrap());
        }
    });
    event
}

/// The panel's content (scrolling). `info`: None while it is being read.
pub fn show(
    ui: &mut egui::Ui,
    info: Option<&Info>,
    mark: Option<Mark>,
    palette: &Palette,
) -> Option<Event> {
    let mut event = None;
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.add_space(4.0);
            let Some(info) = info else {
                ui.painter().text(
                    ui.next_widget_position(),
                    Align2::LEFT_TOP,
                    t("info.loading"),
                    FontId::proportional(13.0),
                    palette.grey,
                );
                return;
            };
            for (n, g) in groups(info, mark).iter().enumerate() {
                if n > 0 {
                    ui.add_space(10.0);
                }
                ui.label(
                    RichText::new(g.title.to_uppercase())
                        .size(10.0)
                        .color(palette.grey),
                );
                ui.add_space(2.0);
                for r in &g.rows {
                    if let Some(e) = row(ui, r, palette) {
                        event = Some(e);
                    }
                }
            }
            ui.add_space(8.0);
        });
    event
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::meta::{Camera, Gps};

    #[test]
    fn empty_groups_are_left_out() {
        let mut info = Info::default();
        info.file.name = "a.jpg".into();
        assert_eq!(groups(&info, None).len(), 1);
        // The mark is a line of the file group, only when there is one.
        let rows = |mark| groups(&info, mark)[0].rows.len();
        assert_eq!(rows(Some(Mark::Rejected)), rows(None) + 1);
        info.camera = Camera {
            make: Some("Canon".into()),
            ..Default::default()
        };
        info.gps = Some(Gps {
            lat: 1.0,
            lon: 2.0,
            altitude: None,
        });
        info.iptc.keywords = vec!["a".into(), "b".into()];
        let g = groups(&info, None);
        assert_eq!(g.len(), 4); // file, camera, location, description
        // The map link is the last row of the location group.
        let loc = &g[2];
        assert!(
            loc.rows
                .last()
                .unwrap()
                .link
                .as_deref()
                .unwrap()
                .contains("mlat=1.000000")
        );
    }
}
