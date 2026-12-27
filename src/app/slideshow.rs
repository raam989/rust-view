//! The slideshow in the app (W / ⇧W): the window, the running mode, input, overlay.
//!
//! The core (play order, timer) is `crate::slideshow`; here it meets the viewer.

use std::collections::HashSet;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use eframe::egui;

use super::RustViewApp;
use crate::i18n::t;
use crate::slideshow::{Order, Playlist, SlideshowOptions, Timer, VideoMode};
use crate::ui::dialogs::Answer;
use crate::ui::slideshow_dialog::SlideshowDialog;
use crate::viewer::input::Action;

/// How long the hint and the mouse cursor stay after the last mouse move.
const HINT_SECONDS: f32 = 2.0;
/// A video counts as finished this close to its end (mpv keeps the last frame, paused).
const VIDEO_END_MARGIN: f64 = 0.25;

/// What the slideshow will show, collected when W was pressed.
struct Source {
    /// (file, its index in the folder)
    items: Vec<(PathBuf, usize)>,
    /// Position in `items` to start at.
    start: usize,
}

/// The open slideshow window.
pub(super) struct Setup {
    dialog: SlideshowDialog,
    source: Source,
}

/// Developer action `slideshow-demo`: counts the switches and logs the times.
struct Demo {
    switches_left: usize,
    last_shown: Option<Instant>,
    latencies_ms: Vec<f64>,
}

/// A slideshow that is running.
pub(super) struct Running {
    items: Vec<(PathBuf, usize)>,
    playlist: Playlist,
    timer: Timer,
    options: SlideshowOptions,
    /// The timer's clock starts here.
    started: Instant,
    /// The image requested last, until it is drawn for the first time.
    awaiting: Option<PathBuf>,
    requested: Instant,
    /// The slideshow switched to full screen (so it leaves it again).
    entered_fullscreen: bool,
    last_motion: Instant,
    /// The folder changed under us: stop at the next frame.
    stop_requested: bool,
    _awake: crate::platform::AwakeGuard,
    demo: Option<Demo>,
}

impl Running {
    /// The file the playlist shows after the current one (for the preloader).
    pub(super) fn next_path(&self) -> Option<PathBuf> {
        let current = self.playlist.current();
        self.playlist
            .peek_next()
            .filter(|&i| Some(i) != current)
            .map(|i| self.items[i].0.clone())
    }
}

impl RustViewApp {
    /// W / ⇧W in the viewer: the whole folder, from the shown file.
    pub(super) fn slideshow_from_viewer(&mut self, now: bool, ctx: &egui::Context) {
        if self.slideshow.is_some() {
            self.stop_slideshow(ctx);
            return;
        }
        if self.editing() || self.modal_busy() {
            return;
        }
        let Some(folder) = &self.folder else { return };
        let items: Vec<(PathBuf, usize)> = folder.paths().iter().cloned().zip(0..).collect();
        let start = self.index.unwrap_or(0);
        self.slideshow_begin(Source { items, start }, now, ctx);
    }

    /// W / ⇧W in the grid: the selected files (two or more), else the whole folder.
    pub(super) fn slideshow_from_grid(&mut self, now: bool, ctx: &egui::Context) {
        if self.slideshow.is_some() {
            self.stop_slideshow(ctx);
            return;
        }
        if self.modal_busy() {
            return;
        }
        let (Some(grid), Some(folder)) = (&self.grid, &self.folder) else {
            return;
        };
        let selected: HashSet<PathBuf> = grid.selection(Some(folder)).into_iter().collect();
        let focus = grid.focused_path(Some(folder));
        let use_selection = selected.len() >= 2;
        let mut items = Vec::new();
        for (i, path) in folder.paths().iter().enumerate() {
            if !use_selection || selected.contains(path) {
                items.push((path.clone(), i));
            }
        }
        let start = if use_selection {
            0
        } else {
            focus
                .and_then(|f| items.iter().position(|(p, _)| *p == f))
                .unwrap_or(0)
        };
        self.slideshow_begin(Source { items, start }, now, ctx);
    }

    /// Opens the window, or (⇧W) starts at once.
    fn slideshow_begin(&mut self, mut source: Source, now: bool, ctx: &egui::Context) {
        if source.items.is_empty() {
            return;
        }
        let options = self.settings.slideshow.sanitized();
        if now {
            self.start_slideshow(
                std::mem::take(&mut source.items),
                source.start,
                options,
                ctx,
            );
        } else {
            self.files.slideshow = Some(Setup {
                dialog: SlideshowDialog::new(options, source.items.len()),
                source,
            });
        }
    }

    /// The window's frame (called from `files_ui`).
    pub(super) fn slideshow_dialog_ui(&mut self, ctx: &egui::Context) {
        let palette = self.theme.palette;
        let Some(setup) = self.files.slideshow.as_mut() else {
            return;
        };
        match setup.dialog.show(ctx, &palette) {
            Answer::Open => {}
            Answer::Cancel => self.files.slideshow = None,
            Answer::Done(options) => {
                let Some(setup) = self.files.slideshow.take() else {
                    return;
                };
                self.settings.slideshow = options;
                self.settings.save();
                let Source { items, start } = setup.source;
                self.start_slideshow(items, start, options, ctx);
            }
        }
    }

    /// Starts the run. `items`: (file, folder index); `start`: position in `items`.
    fn start_slideshow(
        &mut self,
        mut items: Vec<(PathBuf, usize)>,
        mut start: usize,
        options: SlideshowOptions,
        ctx: &egui::Context,
    ) {
        if options.videos == VideoMode::Skip {
            let start_path = items.get(start).map(|(p, _)| p.clone());
            items.retain(|(p, _)| !crate::media::is_playable(p));
            start = start_path
                .and_then(|s| items.iter().position(|(p, _)| *p == s))
                .unwrap_or(0);
        }
        if items.is_empty() {
            return;
        }
        let random = options.order == Order::Random;
        let playlist = Playlist::new(
            items.len(),
            start,
            random,
            options.looping,
            crate::slideshow::playlist::time_seed(),
        );
        let fullscreen = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
        let enter_fullscreen = options.fullscreen && !fullscreen;
        if enter_fullscreen {
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(true));
        }
        let first = playlist.current().unwrap_or(0);
        let now = Instant::now();
        log::info!(
            "slideshow: start, {} files, {:.1} s, {}",
            items.len(),
            options.interval,
            if random { "random" } else { "sorted" }
        );
        // A folder still being listed would open its grid under the slideshow.
        self.opening = None;
        self.slideshow = Some(Running {
            items,
            playlist,
            timer: Timer::new(options.interval_duration()),
            options,
            started: now,
            awaiting: None,
            requested: now,
            entered_fullscreen: enter_fullscreen,
            last_motion: now,
            stop_requested: false,
            _awake: crate::platform::AwakeGuard::new("Rust-View slideshow"),
            demo: None,
        });
        self.input.slideshow = true;
        self.reset_playback(ctx.input(|i| i.time));
        if let Some(player) = self.video.player() {
            player.set_speed(1.0);
        }
        if self.grid.take().is_some()
            && let Some(pool) = &self.thumbs
        {
            pool.set_wanted(Vec::new());
        }
        self.slide_goto(first);
    }

    /// Shows playlist entry `i`: the timer waits until the image is drawn.
    fn slide_goto(&mut self, i: usize) {
        let Some(s) = self.slideshow.as_mut() else {
            return;
        };
        let (path, folder_index) = s.items[i].clone();
        s.timer.wait_for_image();
        s.awaiting = Some(path.clone());
        s.requested = Instant::now();
        self.direction = 1;
        // A filtered view can have grown or shrunk since the playlist was made.
        let now_at = self.folder.as_ref().and_then(|f| f.index_of(&path));
        self.index = Some(now_at.unwrap_or(folder_index));
        if self.wanted.as_ref() == Some(&path) && self.cache.contains(&path) {
            self.prefetch_neighbours();
        } else {
            self.show(path);
        }
    }

    /// Steps by hand or when the time is up. Returns false at the end of a non-looping list.
    fn slide_step(&mut self, forward: bool) -> bool {
        let Some(s) = self.slideshow.as_mut() else {
            return false;
        };
        let next = if forward {
            s.playlist.next()
        } else {
            s.playlist.prev()
        };
        match next {
            Some(i) => {
                self.slide_goto(i);
                true
            }
            None => false,
        }
    }

    pub(super) fn stop_slideshow(&mut self, ctx: &egui::Context) {
        let Some(s) = self.slideshow.take() else {
            return;
        };
        log::info!("slideshow: stop");
        self.input.slideshow = false;
        if s.entered_fullscreen {
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
        }
        self.sync_filter();
        self.prefetch_neighbours();
    }

    /// The folder was listed again during the run (a watcher rescan): the show goes on if
    /// every file of the playlist is still there; the folder positions are refreshed.
    pub(super) fn slideshow_folder_rescanned(&mut self, folder: &crate::folder::Folder) {
        let Some(s) = self.slideshow.as_mut() else {
            return;
        };
        let at: std::collections::HashMap<&std::path::Path, usize> = folder
            .paths()
            .iter()
            .enumerate()
            .map(|(i, p)| (p.as_path(), i))
            .collect();
        let listed: HashSet<&PathBuf> = folder.all().iter().collect();
        if s.items.iter().all(|(p, _)| listed.contains(p)) {
            for (p, i) in &mut s.items {
                *i = at.get(p.as_path()).copied().unwrap_or(0);
            }
        } else {
            s.stop_requested = true;
        }
    }

    /// A different folder is opened during the run: stop.
    pub(super) fn slideshow_folder_changed(&mut self) {
        if let Some(s) = self.slideshow.as_mut() {
            s.stop_requested = true;
        }
    }

    /// An input action while a slideshow runs. Returns true if it was handled (or ignored).
    pub(super) fn slideshow_action(&mut self, action: Action, ctx: &egui::Context) -> bool {
        if self.slideshow.is_none() {
            return false;
        }
        match action {
            Action::Escape | Action::Slideshow | Action::SlideshowNow => self.stop_slideshow(ctx),
            Action::SlideshowPause | Action::TogglePause => self.slideshow_toggle_pause(),
            Action::Next => {
                self.slide_step(true);
            }
            Action::Prev => {
                self.slide_step(false);
            }
            Action::ToggleFullscreen => return false,
            _ => {}
        }
        true
    }

    fn slideshow_toggle_pause(&mut self) {
        let media = self.drawn_is_media();
        let Some(s) = self.slideshow.as_mut() else {
            return;
        };
        let now = s.started.elapsed();
        if s.timer.is_paused() {
            s.timer.resume(now);
        } else {
            s.timer.pause(now);
        }
        let paused = s.timer.is_paused();
        if media
            && let Some(player) = self.video.player()
            && player.props.paused != paused
        {
            player.toggle_pause();
        }
    }

    /// Once per frame, at its end: starts the timer when the image was drawn, and switches
    /// when the time is up. `painted`: the file drawn this frame.
    pub(super) fn slideshow_step(&mut self, ctx: &egui::Context, painted: Option<&PathBuf>) {
        let media = self.drawn_is_media();
        let video_playable = self.video.unavailable().is_none();
        let video_done = media
            && video_playable
            && self.video.player().is_some_and(|p| {
                p.props.error.is_some()
                    || p.props
                        .duration
                        .is_some_and(|d| p.props.loaded && p.props.time >= d - VIDEO_END_MARGIN)
            });
        let Some(s) = self.slideshow.as_mut() else {
            return;
        };
        if s.stop_requested {
            self.stop_slideshow(ctx);
            return;
        }
        let now = s.started.elapsed();
        if let (Some(p), Some(a)) = (painted, &s.awaiting)
            && p == a
        {
            s.awaiting = None;
            s.timer.image_shown(now);
            if let Some(d) = s.demo.as_mut() {
                let latency = s.requested.elapsed().as_secs_f64() * 1000.0;
                let since = d.last_shown.map(|t| t.elapsed().as_secs_f64() * 1000.0);
                // The first image (the start) was decoded long before: not counted.
                if d.last_shown.is_some() {
                    d.latencies_ms.push(latency);
                }
                d.last_shown = Some(Instant::now());
                log::info!(
                    "slideshow-demo: shown {} after {latency:.1} ms{}",
                    p.file_name()
                        .map(|n| n.to_string_lossy())
                        .unwrap_or_default(),
                    since.map_or(String::new(), |ms| format!(
                        ", {ms:.0} ms since the previous"
                    ))
                );
            }
        }
        // Demo: enough switches seen, report and quit.
        if let Some(d) = s.demo.as_mut()
            && s.awaiting.is_none()
            && d.switches_left == 0
        {
            let mut v = d.latencies_ms.clone();
            v.sort_by(|a, b| a.total_cmp(b));
            let median = v.get(v.len() / 2).copied().unwrap_or(0.0);
            log::info!(
                "slideshow-demo: done, {} switches, median request-to-drawn {median:.1} ms",
                v.len()
            );
            self.stop_slideshow(ctx);
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        if s.awaiting.is_some() {
            return; // the next frame comes when the decode finishes (the loader wakes us)
        }
        let due = if media && video_playable && s.options.videos == VideoMode::PlayToEnd {
            ctx.request_repaint_after(Duration::from_millis(250));
            video_done
        } else {
            if let Some(rest) = s.timer.remaining(now) {
                ctx.request_repaint_after(rest);
            }
            s.timer.due(now)
        };
        if !due {
            return;
        }
        if let Some(d) = s.demo.as_mut() {
            d.switches_left = d.switches_left.saturating_sub(1);
        }
        if !self.slide_step(true) {
            log::info!("slideshow: end of the list");
            self.stop_slideshow(ctx);
        }
        ctx.request_repaint();
    }

    /// The hint line (after a mouse move), the file name, and the hidden cursor.
    pub(super) fn slideshow_overlay(
        &mut self,
        ctx: &egui::Context,
        painter: &egui::Painter,
        area: egui::Rect,
    ) {
        let Some(s) = self.slideshow.as_mut() else {
            return;
        };
        if ctx.input(|i| i.pointer.delta() != egui::Vec2::ZERO || i.pointer.any_pressed()) {
            s.last_motion = Instant::now();
        }
        let idle = s.last_motion.elapsed().as_secs_f32();
        let show_hint = idle < HINT_SECONDS;
        let paused = s.timer.is_paused();
        if show_hint {
            ctx.request_repaint_after(Duration::from_secs_f32(HINT_SECONDS - idle + 0.02));
        } else {
            ctx.set_cursor_icon(egui::CursorIcon::None);
        }
        let font = egui::FontId::proportional(14.0);
        let label = |text: String, pos: egui::Pos2, align: egui::Align2| {
            let galley = painter.layout_no_wrap(text, font.clone(), egui::Color32::WHITE);
            let rect = align
                .anchor_size(pos, galley.size())
                .expand2(egui::vec2(10.0, 5.0));
            painter.rect_filled(rect, 6.0, egui::Color32::from_black_alpha(170));
            painter.galley(
                rect.min + egui::vec2(10.0, 5.0),
                galley,
                egui::Color32::WHITE,
            );
        };
        if s.options.show_name
            && let Some(path) = self.drawn.as_ref()
        {
            let name = crate::files::name_of(path);
            label(
                name,
                egui::pos2(area.min.x + 16.0, area.max.y - 16.0),
                egui::Align2::LEFT_BOTTOM,
            );
        }
        let text = match (paused, show_hint) {
            (true, true) => Some(format!(
                "{} · {}",
                t("slideshow.paused"),
                t("slideshow.hint")
            )),
            (true, false) => Some(t("slideshow.paused")),
            (false, true) => Some(t("slideshow.hint")),
            (false, false) => None,
        };
        if let Some(text) = text {
            label(
                text,
                egui::pos2(area.center().x, area.min.y + 24.0),
                egui::Align2::CENTER_TOP,
            );
        }
    }

    /// Developer action `slideshow-demo[:N]`: 0.5 s per image, N switches (default 8), then
    /// quits; the log has the switch times. Not saved to settings.json.
    #[cfg(feature = "dev-tools")]
    pub(super) fn dev_slideshow(&mut self, name: &str, ctx: &egui::Context) -> bool {
        let Some(rest) = name.strip_prefix("slideshow-demo") else {
            return false;
        };
        let switches = rest
            .strip_prefix(':')
            .and_then(|n| n.parse().ok())
            .unwrap_or(8usize);
        // The folder list may still be coming: try again next frame.
        let Some(folder) = &self.folder else {
            self.dev.actions.insert(0, name.to_owned());
            return true;
        };
        let items: Vec<(PathBuf, usize)> = folder.paths().iter().cloned().zip(0..).collect();
        let start = self.index.unwrap_or(0);
        let options = SlideshowOptions {
            interval: 0.5,
            fullscreen: false,
            show_name: true,
            looping: true,
            ..SlideshowOptions::default()
        };
        self.start_slideshow(items, start, options, ctx);
        if let Some(s) = self.slideshow.as_mut() {
            s.demo = Some(Demo {
                switches_left: switches,
                last_shown: None,
                latencies_ms: Vec::new(),
            });
        }
        true
    }
}
