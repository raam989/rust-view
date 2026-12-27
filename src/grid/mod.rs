//! The thumbnail grid (T): the folder of the viewer as a scrollable wall of thumbnails.
//!
//! Parts: `layout` (pure math), `queue` (request list), `pool` (generator threads),
//! `generate` (one thumbnail), `store` (disk cache), `textures` (GPU copies), `input` (keys).
//!
//! M8.2 / M8.3 build on `GridState`: `focus` / `focus_path` is the focused file (the info
//! panel shows it), `sel` is the multi-selection (by path, so it survives re-listing); `targets` is what an
//! operation acts on.

mod generate;
mod input;
pub mod layout;
pub(crate) mod menu;
mod pool;
mod queue;
mod select;
pub mod store;
mod textures;

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, Sense, Shape, Stroke, vec2};

use crate::editor::icons::{self, Icon};
use crate::folder::{Filter, Folder};
use crate::i18n::{t, t_args, t_count};
use crate::marks::Mark;
use crate::media::Kind;
use crate::theme::Palette;
use crate::ui::places_menu::PlacesSource;
use crate::viewer::Checkerboard;
use generate::Source;
pub use input::GridAction;

/// The mark of a file, as far as it is known.
pub type MarkOf<'a> = dyn Fn(&Path) -> Option<Mark> + 'a;
use input::{Command, SizeChange};
use layout::GAP;
pub use pool::Pool;
use queue::Job;
use select::Mods;
pub use select::Selection;
use textures::{Lookup, Textures};

/// Time per frame the UI thread may spend uploading finished thumbnails.
const UPLOAD_BUDGET: Duration = Duration::from_millis(8);
/// Rows kept ready above and below the visible ones.
const SPARE_ROWS: usize = 1;

/// How the grid wants to end.
#[derive(Debug, PartialEq)]
pub enum Exit {
    /// Show this file in the viewer.
    Open(PathBuf),
    /// Back to the viewer (on the focused file).
    Close,
    /// Esc with nothing else to do: closes the grid, or leaves the search results.
    Escape,
    /// A file operation on the selected files (or the focused one): the app does it.
    Do(GridAction),
    /// I: the info panel on / off.
    ToggleInfo,
    /// Something from the recent or favourite lists of the menu.
    Place(crate::places::Command),
}

/// "3-7" -> (3, 7) (developer actions).
#[cfg(feature = "dev-tools")]
fn range_arg(text: &str) -> Option<(usize, usize)> {
    let (a, b) = text.split_once('-')?;
    Some((a.parse().ok()?, b.parse().ok()?))
}

/// A running batch, shown in the toolbar (set by the app).
pub struct Progress {
    pub label: String,
    pub done: usize,
    pub total: usize,
}

/// A rubber band drag in progress. Positions are relative to the scrolling content.
struct Drag {
    start: [f32; 2],
    cur: [f32; 2],
    /// The selection when the drag began, if ⌘ was held (the band adds to it).
    base: Option<HashSet<PathBuf>>,
    /// Set by a developer action: stays until the next real input.
    demo: bool,
}

/// Counters for the timing log.
#[derive(Default)]
struct Stats {
    from_disk: usize,
    generated: usize,
    failed: usize,
}

/// The header's sign of the filter: funnel icon and name, a click turns it off.
fn filter_chip(ui: &mut egui::Ui, label: &str, color: egui::Color32) -> egui::Response {
    let icon_size = vec2(14.0, 14.0);
    let id = egui::IdSalt::new("grid_filter_icon");
    let button = egui::Button::new((egui::Atom::custom(id, icon_size), label.to_owned()));
    let out = button.atom_ui(ui);
    if let Some(rect) = out.rect(id) {
        icons::paint(ui.painter(), rect, Icon::Filter, color);
    }
    out.response
}

pub struct GridState {
    /// Position of the focused tile in the folder.
    pub focus: usize,
    /// The focused file. The truth when the folder is listed again.
    pub focus_path: Option<PathBuf>,
    /// The selected files and the anchor of ranges (M8.2).
    pub sel: select::Selection,
    /// A batch is running (the app fills this; the toolbar shows it with a Cancel button).
    pub progress: Option<Progress>,
    /// The user pressed Cancel (the app reads and clears it).
    pub cancel_requested: bool,
    /// The window is kept above the others: the check mark in the menu (the app fills this).
    pub always_on_top: bool,
    /// For the menu: "move pictures marked for the Trash" is possible.
    pub can_trash_rejected: bool,
    /// The grid shows search results: the header text (the app fills this).
    pub search_label: Option<String>,
    /// The mark filter in effect (the app fills this through the folder).
    filter: Filter,
    /// Marks are still being read (the app fills this).
    pub reading_marks: bool,
    /// Search root: the status text shows each file's folder relative to it.
    pub search_root: Option<PathBuf>,
    /// The user pressed "Back" next to the search header (the app reads and clears it).
    pub back_requested: bool,
    drag: Option<Drag>,
    /// Developer action: draw the context menu at a fixed place.
    demo_menu: bool,
    /// Tile size in points.
    pub tile: u32,
    textures: Textures,
    /// Finished thumbnails waiting for their (rate limited) upload.
    backlog: VecDeque<pool::Done>,
    /// The wish list last given to the pool.
    sent: Vec<Job>,
    /// Files that changed since the grid opened, with their change count (see `Job`).
    generations: HashMap<PathBuf, u32>,
    scroll_to_focus: bool,
    /// The tiles on screen in the last frame (positions in the folder).
    shown: std::ops::Range<usize>,
    /// Columns and visible rows of the last frame (for the keys).
    cols: usize,
    cell: [f32; 2],
    page_rows: usize,
    /// The view of the folder the selection was last checked against.
    listed: u64,
    /// The folder listing the focus was last checked against.
    listed_files: u64,
    opened: Instant,
    first_frame_logged: bool,
    /// All visible thumbnails are in place.
    pub settled: bool,
    stats: Stats,
}

impl GridState {
    /// `focus`: the file shown in the viewer, where the focus starts.
    pub fn new(focus: Option<PathBuf>, tile: u32) -> Self {
        Self {
            focus: 0,
            focus_path: focus,
            sel: select::Selection::default(),
            progress: None,
            cancel_requested: false,
            always_on_top: false,
            can_trash_rejected: false,
            search_label: None,
            filter: Filter::All,
            reading_marks: false,
            search_root: None,
            back_requested: false,
            drag: None,
            demo_menu: false,
            tile: layout::clamp_tile(tile),
            textures: Textures::new(textures::BUDGET),
            backlog: VecDeque::new(),
            sent: Vec::new(),
            generations: HashMap::new(),
            shown: 0..0,
            scroll_to_focus: true,
            cols: 1,
            cell: [100.0, 100.0],
            page_rows: 1,
            listed: 0,
            listed_files: 0,
            opened: Instant::now(),
            first_frame_logged: false,
            settled: false,
            stats: Stats::default(),
        }
    }

    /// Moves the focus to `path` and brings it into view.
    pub fn focus_on(&mut self, path: PathBuf) {
        self.focus_path = Some(path);
        self.scroll_to_focus = true;
    }

    pub fn scroll_to_focus(&mut self) {
        self.scroll_to_focus = true;
    }

    /// The file changed on disk: its thumbnail is made again.
    /// Files got new names (`old -> new`, names may swap): focus and selection follow.
    pub fn renamed(&mut self, map: &std::collections::HashMap<PathBuf, PathBuf>) {
        let go = |p: &PathBuf| map.get(p).unwrap_or(p).clone();
        self.focus_path = self.focus_path.as_ref().map(go);
        self.sel.anchor = self.sel.anchor.as_ref().map(go);
        self.sel.items = self.sel.items.iter().map(go).collect();
    }

    pub fn invalidate(&mut self, path: &Path) {
        self.textures.remove(path);
        *self.generations.entry(path.to_path_buf()).or_default() += 1;
        self.backlog.retain(|d| d.job.path != path);
        self.sent.clear();
    }

    fn generation(&self, path: &Path) -> u32 {
        self.generations.get(path).copied().unwrap_or(0)
    }

    /// Developer actions (`--action grid-size:N`, `grid-end`, `grid-home`, `grid-focus:N`,
    /// `grid-down:N`). Returns false for an unknown name.
    #[cfg(feature = "dev-tools")]
    pub fn dev_command(&mut self, name: &str, paths: &[PathBuf]) -> bool {
        let len = paths.len();
        let number = |s: &str| s.parse::<usize>().ok();
        let last = len.saturating_sub(1);
        if let Some(n) = name.strip_prefix("grid-size:").and_then(number) {
            self.tile = layout::clamp_tile(n as u32);
        } else if name == "grid-select-all" {
            self.sel.select_all(paths);
        } else if let Some((a, b)) = name.strip_prefix("grid-select:").and_then(range_arg) {
            self.sel.click(paths, a, a, Mods::default());
            let shift = Mods {
                command: false,
                shift: true,
            };
            self.sel.click(paths, b, a, shift);
        } else if let Some((a, b)) = name.strip_prefix("grid-rubber:").and_then(range_arg) {
            let centre = |i: usize| {
                let [x, y] = layout::cell_origin(i, self.cols, self.cell);
                [x + self.cell[0] / 2.0, y + self.cell[1] / 2.0]
            };
            self.drag = Some(Drag {
                start: centre(a),
                cur: centre(b),
                base: None,
                demo: true,
            });
        } else if name == "grid-menu" {
            self.demo_menu = true;
        } else if name == "grid-end" {
            self.focus = last;
        } else if name == "grid-home" {
            self.focus = 0;
        } else if let Some(n) = name.strip_prefix("grid-focus:").and_then(number) {
            self.focus = n.min(last);
        } else if let Some(n) = name.strip_prefix("grid-down:").and_then(number) {
            for _ in 0..n {
                self.focus = layout::move_focus(
                    self.focus,
                    layout::Move::Down,
                    self.cols,
                    self.page_rows,
                    len,
                );
            }
        } else {
            return false;
        }
        self.focus_path = None;
        self.scroll_to_focus = true;
        true
    }

    /// Draws the grid and handles its input. `keyboard`: no window has the keyboard.
    #[allow(clippy::too_many_arguments)]
    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        folder: Option<&Folder>,
        pool: &Pool,
        palette: &Palette,
        checker: &Checkerboard,
        keyboard: bool,
        mark_of: &MarkOf,
        places: &PlacesSource<'_>,
    ) -> Option<Exit> {
        let ctx = ui.ctx().clone();
        self.textures.next_frame();
        self.receive(pool, &ctx);

        let len = folder.map_or(0, Folder::len);
        self.filter = folder.map_or(Filter::All, Folder::filter);
        self.sync_focus(folder);

        let paths: &[PathBuf] = folder.map_or(&[], Folder::paths);
        let view = folder.map_or(0, Folder::view_revision);
        if view != self.listed {
            self.listed = view;
            self.sel.retain_listed(paths);
        }
        let mut exit = None;
        for command in input::read(&ctx, keyboard) {
            match command {
                Command::Move(mv) => {
                    let to = layout::move_focus(self.focus, mv, self.cols, self.page_rows, len);
                    self.focus_to(paths, to);
                    self.sel.click(paths, to, to, Mods::default());
                }
                Command::Extend(mv) => {
                    let to = layout::move_focus(self.focus, mv, self.cols, self.page_rows, len);
                    self.sel.extend(paths, self.focus, to);
                    self.focus_to(paths, to);
                }
                Command::SelectAll => self.sel.select_all(paths),
                Command::Act(action) => exit = Some(Exit::Do(action)),
                Command::Escape if keyboard && self.sel.len() > 1 => self.sel.clear(),
                Command::Escape => exit = Some(Exit::Escape),
                Command::Open => exit = self.focused_path(folder).map(Exit::Open).or(exit),
                Command::Close => exit = Some(Exit::Close),
                Command::ToggleInfo => exit = Some(Exit::ToggleInfo),
                Command::Size(change) => {
                    let new = match change {
                        SizeChange::Steps(n) => {
                            (self.tile as i32 + n * layout::TILE_STEP as i32).max(0) as u32
                        }
                        SizeChange::Factor(f) => (self.tile as f32 * f).round() as u32,
                    };
                    self.set_tile(new);
                }
            }
        }

        egui::Panel::top("grid_toolbar").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(t("grid.size"));
                let mut tile = self.tile;
                let slider = egui::Slider::new(&mut tile, layout::MIN_TILE..=layout::MAX_TILE)
                    .show_value(false);
                ui.spacing_mut().slider_width = 160.0;
                if crate::theme::with_rails(ui, |ui| ui.add(slider)).changed() {
                    self.set_tile(tile);
                }
                if let Some(label) = &self.search_label {
                    ui.separator();
                    if ui.button(t("search.back")).clicked() {
                        self.back_requested = true;
                    }
                    ui.label(egui::RichText::new(label).color(palette.text));
                }
                if let Some(key) = self.filter.label_key() {
                    ui.separator();
                    if filter_chip(ui, &t(key), palette.text)
                        .on_hover_text(t("filter.off_tip"))
                        .clicked()
                    {
                        exit = Some(Exit::Do(GridAction::Filter(Filter::All)));
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if let Some(p) = &self.progress {
                        if ui.button(t("files.cancel")).clicked() {
                            self.cancel_requested = true;
                        }
                        let frac = p.done as f32 / p.total.max(1) as f32;
                        ui.add(
                            egui::ProgressBar::new(frac)
                                .desired_width(140.0)
                                .text(format!("{} / {}", p.done, p.total)),
                        );
                        ui.label(egui::RichText::new(&p.label).color(palette.grey));
                        return;
                    }
                    let text = if self.sel.len() > 1 {
                        t_count("grid.selected", self.sel.len(), &[])
                    } else {
                        match self.focus_path.as_deref().and_then(Path::file_name) {
                            Some(name) if len > 0 => {
                                let mut shown = name.to_string_lossy().into_owned();
                                if let (Some(root), Some(dir)) = (
                                    &self.search_root,
                                    self.focus_path.as_deref().and_then(Path::parent),
                                ) {
                                    let rel = dir.strip_prefix(root).unwrap_or(dir);
                                    let rel = rel.to_string_lossy();
                                    shown = if rel.is_empty() {
                                        format!("./{shown}")
                                    } else {
                                        format!("{rel}/{shown}")
                                    };
                                }
                                t_args(
                                    "grid.status",
                                    &[
                                        ("index", &(self.focus + 1).to_string()),
                                        ("count", &len.to_string()),
                                        ("name", &shown),
                                    ],
                                )
                            }
                            _ => t_args("grid.count", &[("count", &len.to_string())]),
                        }
                    };
                    ui.label(egui::RichText::new(text).color(palette.grey));
                });
            });
        });

        let area = ui.available_rect_before_wrap();
        ui.painter().rect_filled(area, 0.0, palette.bg);
        match folder {
            None => self.message(ui, area, palette, &t("grid.loading")),
            Some(f) if f.all().is_empty() => self.message(ui, area, palette, &t("grid.empty")),
            Some(f) if f.len() == 0 => {
                if self.reading_marks {
                    self.message(ui, area, palette, &t("filter.reading"));
                } else {
                    self.message(ui, area, palette, &t("filter.none"));
                    let button =
                        Rect::from_center_size(area.center() + vec2(0.0, 40.0), vec2(260.0, 32.0));
                    if ui.put(button, egui::Button::new(t("filter.off"))).clicked() {
                        exit = Some(Exit::Do(GridAction::Filter(Filter::All)));
                    }
                }
            }
            Some(f) => {
                if let Some(e) = self.scroll_area(ui, f, pool, palette, checker, mark_of, places) {
                    exit = Some(e);
                }
            }
        }

        if self.demo_menu {
            let targets = self.targets(folder);
            menu::demo(
                &ctx,
                area.min + vec2(260.0, 120.0),
                &targets,
                menu::Flags {
                    always_on_top: self.always_on_top,
                    can_trash_rejected: self.can_trash_rejected,
                },
                mark_of,
                self.filter,
                places,
            );
        }
        self.textures.evict();
        if !self.backlog.is_empty() {
            ctx.request_repaint();
        }
        exit
    }

    /// Takes finished thumbnails from the pool and uploads some of them.
    fn receive(&mut self, pool: &Pool, ctx: &egui::Context) {
        self.backlog.extend(pool.poll());
        let start = Instant::now();
        while let Some(done) = self.backlog.pop_front() {
            if done.job.generation != self.generation(&done.job.path) {
                // Made before the file changed: asked again with the new generation.
                continue;
            }
            match done.thumb {
                Some(thumb) => {
                    self.textures
                        .insert(ctx, &done.job.path, done.job.tier, thumb);
                    match done.source {
                        Source::Disk => self.stats.from_disk += 1,
                        Source::Generated => self.stats.generated += 1,
                    }
                }
                None => {
                    self.textures.insert_failed(&done.job.path);
                    self.stats.failed += 1;
                }
            }
            if start.elapsed() > UPLOAD_BUDGET {
                break;
            }
        }
    }

    /// Moves the focus to `to` (and the view to it).
    fn focus_to(&mut self, paths: &[PathBuf], to: usize) {
        if to != self.focus || self.focus_path.is_none() {
            self.focus = to;
            self.focus_path = paths.get(to).cloned();
            self.scroll_to_focus = true;
        }
    }

    /// What an operation acts on: the selected files in folder order, or the focused file
    /// if nothing is selected.
    pub fn targets(&self, folder: Option<&Folder>) -> Vec<PathBuf> {
        let Some(folder) = folder else {
            return Vec::new();
        };
        let selected = self.sel.in_order(folder.paths());
        if selected.is_empty() {
            self.focused_path(Some(folder)).into_iter().collect()
        } else {
            selected
        }
    }

    /// The selected files in folder order (empty when nothing is selected).
    pub fn selection(&self, folder: Option<&Folder>) -> Vec<PathBuf> {
        folder.map_or_else(Vec::new, |f| self.sel.in_order(f.paths()))
    }

    /// Keeps `focus` and `focus_path` in step when the folder is listed again.
    fn sync_focus(&mut self, folder: Option<&Folder>) {
        let Some(folder) = folder else { return };
        let listed_again = folder.revision() != self.listed_files;
        self.listed_files = folder.revision();
        let len = folder.len();
        if len == 0 {
            return;
        }
        match &self.focus_path {
            Some(path) if folder.get(self.focus) != Some(path) => {
                self.focus = folder.index_of(path).unwrap_or(self.focus.min(len - 1));
                self.scroll_to_focus |= listed_again;
            }
            Some(_) => {}
            None => self.focus = self.focus.min(len - 1),
        }
        self.focus_path = folder.get(self.focus).cloned();
    }

    /// The tiles on screen in the last frame.
    pub fn shown(&self) -> std::ops::Range<usize> {
        self.shown.clone()
    }

    pub fn focused_path(&self, folder: Option<&Folder>) -> Option<PathBuf> {
        folder?.get(self.focus).cloned()
    }

    fn set_tile(&mut self, tile: u32) {
        let tile = layout::clamp_tile(tile);
        if tile != self.tile {
            self.tile = tile;
            self.scroll_to_focus = true; // the columns change: keep the focus in view
        }
    }

    fn message(&self, ui: &egui::Ui, area: Rect, palette: &Palette, text: &str) {
        ui.painter().text(
            area.center(),
            Align2::CENTER_CENTER,
            text,
            FontId::proportional(16.0),
            palette.grey,
        );
    }

    /// The scrolling part: lays out only the visible rows.
    #[allow(clippy::too_many_arguments)]
    fn scroll_area(
        &mut self,
        ui: &mut egui::Ui,
        folder: &Folder,
        pool: &Pool,
        palette: &Palette,
        checker: &Checkerboard,
        mark_of: &MarkOf,
        places: &PlacesSource<'_>,
    ) -> Option<Exit> {
        let ppp = ui.ctx().pixels_per_point();
        let tier = layout::tier_for(self.tile, ppp);
        let tile = self.tile as f32;
        let len = folder.len();
        let mut exit = None;
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show_viewport(ui, |ui, viewport| {
                let width = ui.available_width();
                let cols = layout::columns(width, tile);
                let cell = layout::cell_size(width, cols, tile);
                let total_rows = layout::rows(len, cols);
                self.cols = cols;
                self.cell = cell;
                self.page_rows = ((viewport.height() / cell[1]).floor() as usize).max(1);
                let (content, _) = ui.allocate_exact_size(
                    vec2(width, total_rows as f32 * cell[1] + GAP),
                    Sense::hover(),
                );
                let visible =
                    layout::visible_rows(viewport.min.y, viewport.height(), cell[1], total_rows);
                let spare = layout::with_spare(visible.clone(), SPARE_ROWS, total_rows);
                let cell_rect = |i: usize| {
                    let [x, y] = layout::cell_origin(i, cols, cell);
                    Rect::from_min_size(content.min + vec2(x, y), vec2(cell[0], cell[1]))
                };
                if self.scroll_to_focus && self.focus < len {
                    ui.scroll_to_rect(cell_rect(self.focus), None);
                    self.scroll_to_focus = false;
                }

                // What to produce: visible tiles first, then the spare rows below, then above.
                let shown = layout::items_of_rows(visible.clone(), cols, len);
                self.shown = shown.clone();
                let below = layout::items_of_rows(visible.end..spare.end, cols, len);
                let above = layout::items_of_rows(spare.start..visible.start, cols, len);
                let queued: HashSet<(&Path, u32)> = self
                    .backlog
                    .iter()
                    .map(|d| (d.job.path.as_path(), d.job.tier))
                    .collect();
                let mut wanted = Vec::new();
                let mut visible_missing = 0;
                for (n, i) in shown.clone().chain(below).chain(above.rev()).enumerate() {
                    let Some(path) = folder.get(i) else { continue };
                    self.textures.touch(path);
                    if crate::media::kind(path) != Some(Kind::Image)
                        || self.textures.satisfied(path, tier)
                    {
                        continue;
                    }
                    if n < shown.len() {
                        visible_missing += 1;
                    }
                    if !queued.contains(&(path.as_path(), tier)) {
                        wanted.push(Job {
                            path: path.clone(),
                            tier,
                            generation: self.generation(path),
                        });
                    }
                }
                drop(queued);
                if wanted != self.sent {
                    pool.set_wanted(wanted.clone());
                    self.sent = wanted;
                }
                self.note_progress(
                    visible_missing + usize::from(!self.backlog.is_empty()),
                    shown.len(),
                    len,
                );

                // One interaction over the whole content: clicks, double click, drag and the
                // right-click menu all find their tile by position.
                let paths = folder.paths();
                let origin = content.min;
                let rel = |p: Pos2| [p.x - origin.x, p.y - origin.y];
                let response = ui.interact(
                    content,
                    ui.scope_id().with("content"),
                    Sense::click_and_drag(),
                );
                let mods = ui.input(|i| Mods {
                    command: i.modifiers.command,
                    shift: i.modifiers.shift,
                });
                let at =
                    |pos: Option<Pos2>| pos.and_then(|p| select::tile_at(rel(p), cols, cell, len));
                let pointer = response.interact_pointer_pos();
                if response.secondary_clicked() {
                    if let Some(i) = at(pointer) {
                        let old = self.focus;
                        self.focus_to(paths, i);
                        if !self.sel.contains(&paths[i]) {
                            self.sel.click(paths, i, old, Mods::default());
                        }
                    }
                } else if response.double_clicked() {
                    if let Some(i) = at(pointer) {
                        exit = Some(Exit::Open(paths[i].clone()));
                    }
                } else if response.clicked() {
                    match at(pointer) {
                        Some(i) => {
                            let old = self.focus;
                            self.sel.click(paths, i, old, mods);
                            self.focus_to(paths, i);
                        }
                        None if !mods.command && !mods.shift => self.sel.clear(),
                        None => {}
                    }
                }
                self.rubber_band(ui, &response, rel, mods, [cols, len], cell, viewport, paths);
                let hover = if self.drag.is_some() {
                    None
                } else {
                    at(response.hover_pos())
                };
                if let Some(i) = hover {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    if self.search_root.is_some() {
                        response
                            .clone()
                            .on_hover_text(paths[i].to_string_lossy().into_owned());
                    }
                }
                let filter = self.filter;
                let targets = self.sel.in_order(paths);
                let mut chosen = None;
                response.context_menu(|ui| {
                    let flags = menu::Flags {
                        always_on_top: self.always_on_top,
                        can_trash_rejected: self.can_trash_rejected,
                    };
                    chosen = menu::show(ui, &targets, flags, mark_of, filter, places);
                });
                match chosen {
                    Some(menu::Choice::Open) => {
                        exit = targets.first().cloned().map(Exit::Open);
                    }
                    Some(menu::Choice::Do(action)) => exit = Some(Exit::Do(action)),
                    Some(menu::Choice::Place(command)) => exit = Some(Exit::Place(command)),
                    None => {}
                }

                for i in shown {
                    let Some(path) = folder.get(i) else { continue };
                    let look = TileLook {
                        focused: i == self.focus,
                        selected: self.sel.contains(path),
                        hovered: hover == Some(i),
                        mark: mark_of(path),
                    };
                    self.paint_tile(
                        ui.painter(),
                        cell_rect(i),
                        tile,
                        path,
                        tier,
                        look,
                        palette,
                        checker,
                    );
                }
                if let Some(d) = &self.drag {
                    let band = Rect::from_two_pos(
                        origin + vec2(d.start[0], d.start[1]),
                        origin + vec2(d.cur[0], d.cur[1]),
                    );
                    ui.painter().rect(
                        band,
                        2.0,
                        palette.accent.gamma_multiply(0.15),
                        Stroke::new(1.0, palette.accent),
                        egui::StrokeKind::Inside,
                    );
                }
            });
        exit
    }

    /// The rubber band: starts when a drag begins (on a tile or on empty space), selects the
    /// tiles it touches while it grows, scrolls the view near the top and bottom edge.
    #[allow(clippy::too_many_arguments)]
    fn rubber_band(
        &mut self,
        ui: &egui::Ui,
        response: &egui::Response,
        rel: impl Fn(Pos2) -> [f32; 2],
        mods: Mods,
        [cols, len]: [usize; 2],
        cell: [f32; 2],
        viewport: Rect,
        paths: &[PathBuf],
    ) {
        if response.drag_started_by(egui::PointerButton::Primary)
            && let Some(origin) = ui.input(|i| i.pointer.press_origin())
        {
            self.drag = Some(Drag {
                start: rel(origin),
                cur: rel(origin),
                base: mods.command.then(|| self.sel.items.clone()),
                demo: false,
            });
        }
        let Some(drag) = self.drag.as_mut() else {
            return;
        };
        if !drag.demo {
            if response.dragged() {
                if let Some(p) = ui.input(|i| i.pointer.latest_pos()) {
                    drag.cur = rel(p);
                    let edge = 24.0;
                    if drag.cur[1] < viewport.min.y + edge {
                        ui.scroll_with_delta(vec2(0.0, 14.0));
                    } else if drag.cur[1] > viewport.max.y - edge {
                        ui.scroll_with_delta(vec2(0.0, -14.0));
                    }
                    ui.ctx().request_repaint();
                }
            } else {
                self.drag = None;
                return;
            }
        }
        let hits = select::rubber_hits(drag.start, drag.cur, cols, cell, len);
        self.sel.rubber(paths, &hits, drag.base.as_ref());
    }

    /// Logs the first frame and the moment the visible thumbnails are all there.
    fn note_progress(&mut self, missing: usize, visible: usize, len: usize) {
        if !self.first_frame_logged {
            self.first_frame_logged = true;
            log::info!(
                "grid: first frame {:.1} ms ({len} files, {visible} visible)",
                self.opened.elapsed().as_secs_f64() * 1000.0
            );
        }
        let settled = missing == 0;
        if settled && !self.settled {
            log::info!(
                "grid: {visible} visible thumbnails done in {:.1} ms (disk {}, generated {}, failed {}, textures {} MB)",
                self.opened.elapsed().as_secs_f64() * 1000.0,
                self.stats.from_disk,
                self.stats.generated,
                self.stats.failed,
                self.textures.memory_bytes() / (1024 * 1024),
            );
        }
        self.settled = settled;
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_tile(
        &self,
        painter: &egui::Painter,
        cell: Rect,
        tile: f32,
        path: &Path,
        tier: u32,
        look: TileLook,
        palette: &Palette,
        checker: &Checkerboard,
    ) {
        let radius = 6.0;
        let frame = cell.shrink(GAP / 2.0 - 1.0);
        let (fill, stroke) = match (look.focused, look.selected) {
            (true, true) => (0.35, Some(2.0)),
            (true, false) => (0.22, Some(2.0)),
            (false, true) => (0.35, Some(1.0)),
            (false, false) => (0.0, None),
        };
        if let Some(width) = stroke {
            painter.rect(
                frame,
                radius,
                palette.accent.gamma_multiply(fill),
                Stroke::new(width, palette.accent),
                egui::StrokeKind::Inside,
            );
        } else if look.hovered {
            painter.rect_filled(frame, radius, palette.control);
        }
        let square = Rect::from_min_size(
            Pos2::new(cell.center().x - tile / 2.0, cell.top() + GAP / 2.0 + 2.0),
            vec2(tile, tile),
        );
        let kind = crate::media::kind(path);
        // Where the picture (or what stands for it) is: the mark goes into its corner.
        let mut picture = square.shrink(tile * 0.08);
        match (kind, self.textures.lookup(path, tier)) {
            (Some(Kind::Image), Lookup::Ready(tex)) => {
                let scale = tile / tex.size[0].max(tex.size[1]).max(1) as f32;
                let size = vec2(tex.size[0] as f32 * scale, tex.size[1] as f32 * scale);
                let rect = Rect::from_min_size(
                    Pos2::new(square.center().x - size.x / 2.0, square.bottom() - size.y),
                    size,
                );
                picture = rect;
                if tex.has_alpha {
                    checker.paint(painter, rect);
                }
                painter.image(
                    tex.handle.id(),
                    rect,
                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                    Color32::WHITE,
                );
            }
            (Some(Kind::Image), Lookup::Failed) => {
                painter.rect_filled(square.shrink(tile * 0.08), 4.0, palette.control);
                painter.text(
                    square.center(),
                    Align2::CENTER_CENTER,
                    "!",
                    FontId::proportional(tile * 0.3),
                    palette.danger,
                );
            }
            (Some(Kind::Image), Lookup::Missing) => {
                painter.rect_filled(square.shrink(tile * 0.08), 4.0, palette.control);
            }
            (kind, _) => self.paint_media_icon(painter, square, kind, path, palette),
        }

        if let Some(mark) = look.mark {
            paint_mark_badge(painter, picture, square, tile, mark);
        }

        // The file name, centred under its tile, shortened in the middle to the tile width.
        let name = crate::files::name_of(path);
        let font = FontId::proportional(12.0);
        let color = if look.focused {
            palette.text
        } else {
            palette.grey
        };
        let width_of = |s: &str| {
            painter
                .layout_no_wrap(s.to_owned(), font.clone(), color)
                .size()
                .x
        };
        let shown = layout::elide_middle(&name, |s| width_of(s) <= tile);
        let galley = painter.layout_no_wrap(shown, font, color);
        let pos = Pos2::new(
            square.center().x - galley.size().x / 2.0,
            square.bottom() + 3.0,
        );
        painter.galley(pos, galley, color);
    }

    /// Icon tile of a video or audio file: its extension, with a play mark or sound bars.
    fn paint_media_icon(
        &self,
        painter: &egui::Painter,
        square: Rect,
        kind: Option<Kind>,
        path: &Path,
        palette: &Palette,
    ) {
        let body = square.shrink(square.width() * 0.08);
        painter.rect_filled(body, 6.0, palette.control);
        let ext = path
            .extension()
            .map(|e| e.to_string_lossy().to_uppercase())
            .unwrap_or_default();
        let unit = body.width();
        painter.text(
            body.center() + vec2(0.0, unit * 0.2),
            Align2::CENTER_CENTER,
            ext,
            FontId::proportional((unit * 0.16).max(10.0)),
            palette.grey,
        );
        let mark = Pos2::new(body.center().x, body.center().y - unit * 0.14);
        let s = unit * 0.14;
        if kind == Some(Kind::Video) {
            painter.add(Shape::convex_polygon(
                vec![
                    mark + vec2(-s * 0.7, -s),
                    mark + vec2(-s * 0.7, s),
                    mark + vec2(s * 1.1, 0.0),
                ],
                palette.accent,
                Stroke::NONE,
            ));
        } else {
            for (n, h) in [0.5, 1.0, 0.7, 0.9, 0.4].into_iter().enumerate() {
                let x = mark.x + (n as f32 - 2.0) * s * 0.55;
                painter.rect_filled(
                    Rect::from_center_size(Pos2::new(x, mark.y), vec2(s * 0.32, s * 2.0 * h)),
                    1.5,
                    palette.accent,
                );
            }
        }
    }
}

/// The mark in the top right corner of a tile's picture: white on a dark disc with a light
/// rim, readable over any picture and in both themes.
fn paint_mark_badge(painter: &egui::Painter, picture: Rect, square: Rect, tile: f32, mark: Mark) {
    let size = (tile * 0.16).clamp(18.0, 28.0);
    // A very low picture (a panorama) leaves no corner of its own: stay in the square.
    let top = (picture.top() + 3.0).min(square.bottom() - size - 2.0);
    let badge = Rect::from_min_size(
        Pos2::new(picture.right() - size - 3.0, top),
        vec2(size, size),
    );
    painter.circle(
        badge.center(),
        size / 2.0,
        Color32::from_black_alpha(180),
        Stroke::new(1.0, Color32::from_white_alpha(140)),
    );
    let icon = match mark {
        Mark::Favourite => Icon::Star,
        Mark::Rejected => Icon::Trash,
    };
    icons::paint(painter, badge.shrink(size * 0.18), icon, Color32::WHITE);
}

#[derive(Clone, Copy)]
struct TileLook {
    focused: bool,
    selected: bool,
    hovered: bool,
    mark: Option<Mark>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use generate::Thumb;

    fn thumb() -> Thumb {
        Thumb {
            image: egui::ColorImage::new([100, 100], vec![Color32::RED; 10_000]),
            has_alpha: false,
        }
    }

    #[test]
    fn textures_evict_the_least_recently_used_but_not_what_is_shown() {
        let ctx = egui::Context::default();
        // each 100x100 thumbnail is 40 000 bytes; the budget holds two
        let mut tex = Textures::new(90_000);
        let names: Vec<PathBuf> = ["a", "b", "c", "d"].iter().map(PathBuf::from).collect();
        for n in &names {
            tex.next_frame();
            tex.insert(&ctx, n, 192, thumb());
        }
        assert_eq!(tex.memory_bytes(), 160_000);
        tex.next_frame();
        tex.touch(&names[0]); // "a" is on screen again, "b" is the oldest
        tex.evict();
        assert!(tex.satisfied(&names[0], 192), "shown: stays");
        assert!(!tex.satisfied(&names[1], 192), "oldest: gone");
        assert!(!tex.satisfied(&names[2], 192));
        assert!(tex.satisfied(&names[3], 192), "newest of the rest stays");
        assert_eq!(tex.memory_bytes(), 80_000);
        // another tier counts as a separate thumbnail, a failure ends the requests
        assert!(!tex.satisfied(&names[0], 384));
        assert!(matches!(tex.lookup(&names[0], 384), Lookup::Ready(_)));
        tex.insert_failed(Path::new("x"));
        assert!(tex.satisfied(Path::new("x"), 384));
        assert!(matches!(tex.lookup(Path::new("x"), 192), Lookup::Failed));
        tex.remove(&names[0]);
        assert!(matches!(tex.lookup(&names[0], 192), Lookup::Missing));
    }

    #[test]
    #[cfg(feature = "dev-tools")]
    fn dev_commands_move_the_focus() {
        let fifty: Vec<PathBuf> = (0..50).map(|i| PathBuf::from(format!("f{i}"))).collect();
        let mut g = GridState::new(None, 160);
        assert!(g.dev_command("grid-size:200", &fifty));
        assert_eq!(g.tile, 200);
        assert!(g.dev_command("grid-size:5", &fifty));
        assert_eq!(g.tile, layout::MIN_TILE);
        assert!(g.dev_command("grid-end", &fifty));
        assert_eq!(g.focus, 49);
        assert!(g.dev_command("grid-focus:7", &fifty));
        assert_eq!(g.focus, 7);
        assert!(!g.dev_command("nonsense", &fifty));
        assert!(g.dev_command("grid-select:3-5", &fifty));
        assert_eq!(g.sel.len(), 3);
        assert!(g.dev_command("grid-select-all", &fifty));
        assert_eq!(g.sel.len(), 50);
    }
}
