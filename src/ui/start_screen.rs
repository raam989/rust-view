//! The empty window: the two "open" buttons, the drop hint, then the favourite folders and
//! the recent folders and files.

use eframe::egui::{self, CursorIcon, FontId, Rect, RichText, Sense, pos2, vec2};

use crate::i18n::t;
use crate::places::{Command, Entry, Lists};
use crate::theme::Palette;
use crate::viewer::info_bar::elide_middle;

const CARD_WIDTH: f32 = 560.0;
const MARGIN: f32 = 12.0;
const ROW: f32 = 24.0;
const BUTTON: f32 = 30.0;

/// Recent folders (and files) listed in a window of this height; the favourites are all
/// listed, so that any of them can be taken off here.
fn recent_rows(height: f32) -> usize {
    if height < 420.0 {
        3
    } else if height < 650.0 {
        5
    } else {
        crate::recent::LIMIT
    }
}

#[derive(Default)]
pub struct Drawn {
    pub command: Option<Command>,
    /// Where the buttons and rows ended up.
    #[cfg(test)]
    pub rects: Vec<Rect>,
}

impl Drawn {
    fn placed(&mut self, _rect: Rect) {
        #[cfg(test)]
        self.rects.push(_rect);
    }
}

/// Draws the screen into `area`.
pub fn show(ui: &mut egui::Ui, area: Rect, palette: &Palette, lists: &Lists) -> Drawn {
    let mut drawn = Drawn::default();
    let inner = area.shrink(MARGIN);
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner));
    child.set_clip_rect(inner.intersect(ui.clip_rect()));
    let height_id = egui::Id::NULL.with("start_screen_height");
    let last: f32 = child.data(|d| d.get_temp(height_id)).unwrap_or(0.0);
    egui::ScrollArea::vertical()
        .id_salt("start_screen")
        .auto_shrink([false, false])
        .show(&mut child, |ui| {
            ui.add_space(((inner.height() - last) / 2.0).max(0.0));
            let top = ui.cursor().top();
            ui.vertical_centered(|ui| card(ui, palette, lists, area.height(), &mut drawn));
            let height = ui.cursor().top() - top;
            if (height - last).abs() > 0.5 {
                ui.data_mut(|d| d.insert_temp(height_id, height));
                ui.ctx().request_discard("the start screen is centred");
            }
        });
    drawn
}

fn card(ui: &mut egui::Ui, palette: &Palette, lists: &Lists, window: f32, drawn: &mut Drawn) {
    let width = (ui.available_width() - 2.0 * MARGIN - 2.0).clamp(100.0, CARD_WIDTH);
    let radius = ui.visuals().window_corner_radius;
    egui::Frame::new()
        .fill(palette.panel)
        .stroke(egui::Stroke::new(1.0, palette.border))
        .corner_radius(radius)
        .inner_margin(MARGIN)
        .show(ui, |ui| {
            ui.set_width(width);
            ui.spacing_mut().item_spacing.y = 2.0;
            open_buttons(ui, width, drawn);
            ui.add_space(6.0);
            ui.label(
                RichText::new(t("viewer.drop_hint"))
                    .size(13.0)
                    .color(palette.grey),
            );
            let rows = recent_rows(window);
            group(
                ui,
                palette,
                "places.favourites",
                &lists.favourites,
                true,
                drawn,
            );
            let folders = &lists.folders[..lists.folders.len().min(rows)];
            group(ui, palette, "places.recent_folders", folders, false, drawn);
            let files = &lists.files[..lists.files.len().min(rows)];
            group(ui, palette, "places.recent_files", files, false, drawn);
            if !lists.folders.is_empty() || !lists.files.is_empty() {
                ui.add_space(8.0);
                let clear = ui.button(t("places.clear"));
                drawn.placed(clear.rect);
                if clear.clicked() {
                    drawn.command = Some(Command::ClearRecent);
                }
            }
        });
}

fn open_buttons(ui: &mut egui::Ui, width: f32, drawn: &mut Drawn) {
    let (row, _) = ui.allocate_exact_size(vec2(width, BUTTON), Sense::hover());
    let each = ((width - 8.0) / 2.0).min(220.0);
    for (side, key, command) in [
        (-1.0, "open_file.menu", Command::OpenDialog),
        (1.0, "open_folder.menu", Command::FolderDialog),
    ] {
        let centre = row.center() + vec2(side * (each + 8.0) / 2.0, 0.0);
        let rect = Rect::from_center_size(centre, vec2(each, BUTTON));
        let button = ui.put(rect, egui::Button::new(t(key)).truncate());
        drawn.placed(button.rect);
        if button.clicked() {
            drawn.command = Some(command);
        }
    }
}

/// A titled list; nothing when it is empty.
fn group(
    ui: &mut egui::Ui,
    palette: &Palette,
    title: &str,
    entries: &[Entry],
    removable: bool,
    drawn: &mut Drawn,
) {
    if entries.is_empty() {
        return;
    }
    ui.add_space(10.0);
    let title = RichText::new(t(title).to_uppercase())
        .size(10.0)
        .strong()
        .color(palette.grey);
    let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 16.0), Sense::hover());
    let galley = egui::WidgetText::from(title).into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        head.width(),
        egui::TextStyle::Body,
    );
    ui.painter().galley(head.left_top(), galley, palette.grey);
    drawn.placed(head);

    let width = ui.available_width();
    let font = FontId::proportional(13.0);
    let small = FontId::proportional(11.0);
    let painter = ui.painter().clone();
    let measure = |text: &str, font: &FontId| {
        painter
            .layout_no_wrap(text.to_owned(), font.clone(), palette.text)
            .size()
            .x
    };
    // The room for a parent path: what the name leaves of the row, at least half.
    let cross = if removable { ROW } else { 0.0 };
    let shown = crate::places::parents(entries, &|p| {
        elide_middle(p, (width - cross) * 0.5 - 16.0, |s| measure(s, &small))
    });
    for (i, (entry, parent)) in entries.iter().zip(shown).enumerate() {
        let (row, _) = ui.allocate_exact_size(vec2(width, ROW), Sense::hover());
        drawn.placed(row);
        let main = Rect::from_min_max(row.min, pos2(row.right() - cross, row.bottom()));
        let sense = if entry.missing {
            Sense::hover()
        } else {
            Sense::click()
        };
        let id = ui.scope_id().with((title_key(removable), &entry.path, i));
        let mut response = ui
            .interact(main, id, sense)
            .on_hover_text(entry.path.to_string_lossy());
        if response.hovered() && !entry.missing {
            ui.painter().rect_filled(
                main,
                ui.visuals().widgets.hovered.corner_radius,
                palette.control_hover,
            );
            response = response.on_hover_cursor(CursorIcon::PointingHand);
        }
        if response.clicked() {
            drawn.command = Some(Command::Open(entry.path.clone()));
        }

        let color = if entry.missing {
            palette.grey
        } else {
            palette.text
        };
        let inside = main.shrink2(vec2(6.0, 0.0));
        let note = entry.missing.then(|| t("places.unavailable"));
        let note_width = note.as_ref().map_or(0.0, |n| measure(n, &small) + 8.0);
        let parent_width = measure(&parent, &small);
        let free = inside.width() - note_width;
        let name_room = (free - parent_width - 10.0).max(free * 0.5 - 10.0);
        let name = elide_middle(&entry.name, name_room, |s| measure(s, &font));
        let used = painter.text(
            inside.left_center(),
            egui::Align2::LEFT_CENTER,
            name,
            font.clone(),
            color,
        );
        let room = inside.right() - note_width - used.right() - 10.0;
        let parent = elide_middle(&parent, room.max(0.0), |s| measure(s, &small));
        painter.text(
            pos2(used.right() + 10.0, inside.center().y),
            egui::Align2::LEFT_CENTER,
            parent,
            small.clone(),
            palette.grey,
        );
        if let Some(note) = note {
            painter.text(
                inside.right_center(),
                egui::Align2::RIGHT_CENTER,
                note,
                small.clone(),
                palette.grey,
            );
        }

        if removable {
            let remove = Command::RemoveFavourite(entry.path.clone());
            let rect = Rect::from_min_max(pos2(main.right(), row.top()), row.max);
            let button = ui
                .put(rect, egui::Button::new("×").frame_when_inactive(false))
                .on_hover_text(t("places.remove"));
            if button.clicked() {
                drawn.command = Some(remove.clone());
            }
            response.context_menu(|ui| {
                if ui.button(t("places.remove")).clicked() {
                    drawn.command = Some(remove.clone());
                    ui.close();
                }
            });
        }
    }
}

/// Keeps the ids of the favourite rows apart from the recent ones.
fn title_key(removable: bool) -> &'static str {
    if removable { "favourite" } else { "recent" }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recent::Recent;
    use std::path::PathBuf;

    fn many(prefix: &str, n: usize) -> Vec<PathBuf> {
        (0..n)
            .map(|i| {
                PathBuf::from("/Volumes").join(format!(
                    "a very long disk name/with/deeply/nested/folders/{prefix}/\
                     a name that is far too long for any window at all {i:02}"
                ))
            })
            .collect()
    }

    fn draw(size: egui::Vec2, lists: &Lists) -> Vec<Rect> {
        let ctx = egui::Context::default();
        let theme = crate::theme::theme_for("VD", "dark", true);
        let mut rects = Vec::new();
        for _ in 0..3 {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, size)),
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                let area = ui.max_rect();
                rects = show(ui, area, &theme.palette, lists).rects;
            });
            output.textures_delta.clear();
        }
        rects
    }

    fn check(size: egui::Vec2, lists: &Lists, expected: usize) {
        let rects = draw(size, lists);
        assert_eq!(rects.len(), expected, "{size}");
        for (i, a) in rects.iter().enumerate() {
            assert!(a.left() >= 0.0 && a.right() <= size.x, "{a} at {size}");
            for b in &rects[i + 1..] {
                assert!(!a.shrink(0.5).intersects(b.shrink(0.5)), "{a} {b} {size}");
            }
        }
    }

    #[test]
    fn nothing_overlaps_in_small_and_large_windows() {
        let mut recent = Recent::default();
        recent.files = many("files", 10);
        recent.folders = many("folders", 10);
        let favourites = many("favourites", 25);
        let lists = crate::places::lists(&recent, true, &favourites, None, &|p| {
            p.to_string_lossy().ends_with('3')
        });
        // Two buttons, three titles, the rows and "Clear list".
        let expected = |recent_rows: usize| 2 + 3 + 25 + 2 * recent_rows + 1;
        check(vec2(480.0, 320.0), &lists, expected(3));
        check(vec2(800.0, 600.0), &lists, expected(5));
        check(vec2(1280.0, 900.0), &lists, expected(10));
        check(vec2(480.0, 320.0), &Lists::default(), 2);
    }
}
