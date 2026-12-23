//! Main application state.

mod batch_dialog;
mod bench;
#[cfg(feature = "dev-tools")]
mod dev;
mod dev_options;
mod edit;
mod exe_icons;
mod exif_date;
mod file_search;
mod files;
mod grid_mode;
mod grid_ops;
mod info_panel;
mod iptc_edit;
mod print;
mod screenshot;
mod slideshow;
mod window_fit;

use bench::BenchRun;
pub use dev_options::DevOptions;

use std::path::PathBuf;
use std::sync::mpsc::Receiver;

use eframe::egui;

use crate::bench::Bench;
use crate::cache::{Cache, Entry};
use crate::editor::retouch::RegionShape;
use crate::folder::Folder;
use crate::i18n::t;
use crate::loader::{Done, Kind, Loader};
use crate::open_queue;
use crate::settings::Settings;
use crate::theme::Theme;
use crate::video::{Video, controls};
use crate::viewer::info_bar::{Info, InfoBar};
use crate::viewer::input::{self, Action, InputState};
use crate::viewer::view::{Frame, View};
use crate::viewer::{Checkerboard, ShownImage};

const MB: usize = 1024 * 1024;

/// The translation key of a decode error code.
fn error_key(code: &str) -> &'static str {
    match code {
        "ERR_FILE_NOT_FOUND" => "error.file_not_found",
        "ERR_READ_FAILED" => "error.read_failed",
        "ERR_UNSUPPORTED_FORMAT" => "error.unsupported_format",
        "ERR_IMAGE_TOO_LARGE" => "error.image_too_large",
        _ => "error.corrupt_image",
    }
}

pub struct RustViewApp {
    loader: Loader,
    cache: Cache,
    /// The file we want on screen (it may still be decoding).
    wanted: Option<PathBuf>,
    /// A file from the OS that is about to be opened this frame: its decode may be done
    /// already and must not be dropped as "not needed".
    incoming: Option<PathBuf>,
    /// The file actually drawn. While the wanted one decodes, the previous image stays.
    drawn: Option<PathBuf>,
    view: View,
    input: InputState,
    folder: Option<Folder>,
    folder_rx: Option<Receiver<Folder>>,
    /// The folder is a list of search results (`folder` is a virtual folder).
    search: Option<file_search::SearchView>,
    /// Position of `wanted` in `folder`.
    index: Option<usize>,
    settings: Settings,
    /// The drawing settings as last written to settings.json.
    draw_saved: crate::editor::draw_tool::DrawSettings,
    effects_saved: crate::editor::effect_tool::EffectSettings,
    settings_open: bool,
    /// Esc (or Enter / F) asked to leave full screen and the window has not reported being
    /// windowed since. Until then the window counts as windowed: macOS reports the change
    /// only at the end of its animation, and a second Esc meanwhile must close the app.
    fullscreen_left: bool,
    /// The Help window (⌘? / F1) and the text of its search field.
    help_open: bool,
    about_open: bool,
    help_search: String,
    /// "Default image viewer" in Settings and the File types window.
    default_apps: crate::default_viewer::DefaultApps,
    theme: Theme,
    /// (style, mode, system dark) the current theme was made from.
    theme_source: (String, String, bool),
    info_bar: InfoBar,
    /// Last paging direction (+1 / -1): prefetching follows it.
    direction: isize,
    title: String,
    checkerboard: Checkerboard,
    bench: Option<BenchRun>,
    frames: u32,
    /// Newly cached images to draw once invisibly (see `ShownImage::warm_up`).
    to_warm: Vec<PathBuf>,
    dev: DevOptions,
    /// Frame at which the screenshot was requested; set to done by the callback.
    #[cfg(feature = "dev-tools")]
    screenshot_state: Option<(u32, std::sync::Arc<std::sync::atomic::AtomicBool>)>,
    /// Video and audio playback (mpv, loaded when the first video comes near).
    video: Video,
    /// File size of the shown video / audio file (images carry their own).
    media_file_size: Option<u64>,
    /// Trash, rename, rotation...: dialogs, toast, undo list, folder watching.
    files: files::FileState,
    /// The editor (when open), its dialogs and saving.
    edit: edit::EditState,
    /// The thumbnail grid, while it is open (T).
    grid: Option<crate::grid::GridState>,
    /// The thumbnail generator threads: started when the grid is first opened.
    thumbs: Option<crate::grid::Pool>,
    /// Size of the thumbnail cache shown in the settings window.
    thumb_status: crate::grid::store::CacheStatus,
    settings_was_open: bool,
    /// The grid's batch (trash, copy, move, turn) that is running.
    grid_op: Option<grid_ops::Running>,
    /// Developer action: show a progress bar in the grid.
    dev_progress: bool,
    /// The info panel (I): reading the metadata in the background.
    meta_panel: info_panel::InfoPanel,
    /// Icons being saved from an EXE / DLL / ICL file (M10.6).
    icons_job: Option<exe_icons::Job>,
    /// A picture being loaded for printing, and a confirmed print (M10.5).
    print_loading: Option<print::Loading>,
    /// Quit was asked while a batch or save runs: the window closes when they are done.
    close_after_jobs: bool,
    /// The settings changed and are not written yet (a slider is still being dragged).
    settings_dirty: bool,
    print_ready: Option<print::Ready>,
    /// A screenshot being taken (M10.4): the result and whether to copy it.
    capture: Option<screenshot::Pending>,
    /// A slideshow that is running (M10.2).
    slideshow: Option<slideshow::Running>,
}

impl RustViewApp {
    /// `loader`, `video` and `wanted` come from `main`: decoding (or loading mpv) may
    /// already be running.
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        loader: Loader,
        video: Video,
        wanted: Option<PathBuf>,
        mut bench: Option<Bench>,
        dev: DevOptions,
    ) -> Self {
        if let Some(b) = bench.as_mut() {
            b.mark("window_ready");
        }
        crate::wake::set_context(cc.egui_ctx.clone());
        cc.egui_ctx.options_mut(|o| o.zoom_with_keyboard = false);
        let wanted_size = wanted
            .as_deref()
            .filter(|p| crate::media::is_playable(p))
            .and_then(|p| std::fs::metadata(p).ok())
            .map(|m| m.len());
        let settings = Settings::load(bench.is_some() || dev.is_dev_run());
        let reopen_editor =
            settings.edit_reopen && settings.edit_open && bench.is_none() && !dev.is_dev_run();
        let order = crate::folder::Order {
            by: settings.sort_by,
            descending: settings.sort_descending,
            show: settings.show,
        };
        let folder_rx = wanted
            .as_deref()
            .map(|w| Folder::scan_in_background(w, order));
        crate::i18n::set_language(&settings.language);
        let system_dark = cc.egui_ctx.system_theme() != Some(egui::Theme::Light);
        let theme =
            crate::theme::theme_for(&settings.theme_style, &settings.theme_mode, system_dark);
        theme.apply(&cc.egui_ctx);
        let theme_source = (
            settings.theme_style.clone(),
            settings.theme_mode.clone(),
            system_dark,
        );
        Self {
            loader,
            cache: Cache::new(settings.cache_mb as usize * MB),
            wanted,
            incoming: None,
            drawn: None,
            view: View::default(),
            input: InputState::default(),
            folder: None,
            folder_rx,
            search: None,
            index: None,
            draw_saved: settings.draw.clone(),
            effects_saved: settings.effects.clone(),
            settings,
            settings_open: dev.open_settings,
            fullscreen_left: false,
            help_open: false,
            about_open: false,
            help_search: String::new(),
            default_apps: Default::default(),
            theme,
            theme_source,
            info_bar: InfoBar::default(),
            direction: 1,
            title: String::new(),
            checkerboard: Checkerboard::new(&cc.egui_ctx),
            bench: bench.map(BenchRun::new),
            frames: 0,
            to_warm: Vec::new(),
            dev,
            #[cfg(feature = "dev-tools")]
            screenshot_state: None,
            media_file_size: wanted_size,
            video,
            files: files::FileState::default(),
            edit: edit::EditState::with_sticky(reopen_editor),
            grid: None,
            thumbs: None,
            thumb_status: Default::default(),
            settings_was_open: false,
            grid_op: None,
            dev_progress: false,
            meta_panel: Default::default(),
            capture: None,
            icons_job: None,
            print_loading: None,
            close_after_jobs: false,
            settings_dirty: false,
            print_ready: None,
            slideshow: None,
        }
    }

    /// The drawn file is a video or audio file.
    fn drawn_is_media(&self) -> bool {
        self.drawn.as_deref().is_some_and(crate::media::is_playable)
    }

    /// Opens a file from outside (argument, Finder, drop): its folder is listed again.
    fn open(&mut self, path: PathBuf) {
        log::info!("open: {}", path.display());
        self.slideshow_folder_changed();
        self.close_grid(None);
        self.search = None;
        self.folder = None;
        self.index = None;
        self.folder_rx = Some(Folder::scan_in_background(&path, self.order()));
        self.show(path);
    }

    /// ⌘O: asks for a file with the system dialog (blocks until closed, like the folder
    /// pickers) and opens it as if it came from Finder.
    fn open_file_dialog(&mut self) {
        if self.editing() || self.modal_busy() {
            return;
        }
        let start = self
            .wanted
            .as_deref()
            .and_then(std::path::Path::parent)
            .map(std::path::Path::to_path_buf);
        let mut known: Vec<&str> = crate::decode::IMAGE_EXTENSIONS.to_vec();
        known.extend(crate::media::VIDEO_EXTENSIONS);
        known.extend(crate::media::AUDIO_EXTENSIONS);
        known.extend(crate::decode::exe_icons::EXTENSIONS);
        let mut dialog = rfd::FileDialog::new()
            .set_title(t("open_file.title"))
            .add_filter(t("open_file.supported"), &known)
            .add_filter(t("open_file.all"), &["*"]);
        if let Some(dir) = start.filter(|d| d.is_dir()) {
            dialog = dialog.set_directory(dir);
        }
        if let Some(path) = dialog.pick_file() {
            self.open(path);
        }
    }

    /// Starts showing `path`: from the cache if there, otherwise decoded in the background.
    fn show(&mut self, path: PathBuf) {
        if crate::media::is_playable(&path) {
            self.media_file_size = std::fs::metadata(&path).ok().map(|m| m.len());
            self.video.play(&path);
        } else {
            self.video.stop();
            if !self.cache.contains(&path) {
                self.loader.request(path.clone());
            }
        }
        self.files.remember(&path);
        self.wanted = Some(path);
        self.prefetch_neighbours();
    }

    /// Paths around the current image, nearest first, in the paging direction.
    fn neighbours(&self) -> Vec<PathBuf> {
        if let Some(s) = &self.slideshow {
            return s.next_path().into_iter().collect();
        }
        let (Some(folder), Some(index)) = (&self.folder, self.index) else {
            return Vec::new();
        };
        let d = self.direction;
        [d, 2 * d, -d]
            .into_iter()
            .filter_map(|step| folder.step(index, step, self.settings.wrap))
            .filter(|&i| i != index)
            .filter_map(|i| folder.get(i).cloned())
            .collect()
    }

    fn prefetch_neighbours(&mut self) {
        let (media, images): (Vec<PathBuf>, Vec<PathBuf>) = self
            .neighbours()
            .into_iter()
            .partition(|p| crate::media::is_playable(p));
        if !media.is_empty() {
            self.video.ensure_loading();
        }
        let paths = images
            .into_iter()
            .filter(|p| !self.cache.contains(p))
            .collect();
        self.loader.prefetch(paths);
    }

    /// Paths that must stay in the cache.
    fn keep_list(&self) -> Vec<PathBuf> {
        let mut keep = self.neighbours();
        keep.extend(self.wanted.iter().cloned());
        keep.extend(self.drawn.iter().cloned());
        keep.extend(self.incoming.iter().cloned());
        keep
    }

    fn receive_folder(&mut self) {
        let Some(folder) = self.folder_rx.as_ref().and_then(|rx| rx.try_recv().ok()) else {
            return;
        };
        self.folder_rx = None;
        self.slideshow_folder_rescanned(&folder);
        let old_index = self.index;
        let new_index = self.wanted.as_deref().and_then(|w| folder.index_of(w));
        let len = folder.len();
        self.folder = Some(folder);
        self.index = new_index;
        self.ensure_watch();
        if new_index.is_none()
            && let Some(gone) = self.wanted.clone().filter(|w| !w.exists())
        {
            self.cache.remove(&gone);
            if len == 0 {
                self.video.stop();
                self.wanted = None;
                self.drawn = None;
            } else {
                let i = old_index.unwrap_or(0).min(len - 1);
                if let Some(next) = self.folder.as_ref().and_then(|f| f.get(i)).cloned() {
                    self.index = Some(i);
                    self.show(next);
                }
            }
            return;
        }
        self.prefetch_neighbours();
    }

    /// Pages by `delta` (or to the first / last image with `absolute`).
    fn go(&mut self, delta: isize, absolute: Option<usize>) {
        let (Some(folder), Some(index)) = (&self.folder, self.index) else {
            return;
        };
        let target = match absolute {
            Some(i) => (i < folder.len()).then_some(i),
            None => folder.step(index, delta, self.settings.wrap),
        };
        if let Some(target) = target.filter(|&t| t != index)
            && let Some(path) = folder.get(target).cloned()
        {
            self.direction = if delta < 0 || target < index && absolute.is_some() {
                -1
            } else {
                1
            };
            self.index = Some(target);
            self.show(path);
        }
    }

    fn receive_decoded(&mut self, ctx: &egui::Context) {
        let keep = self.keep_list();
        for (path, kind) in self.loader.take_dropped() {
            if let Some(Entry::Image(shown)) = self.cache.get_mut(&path) {
                match kind {
                    Kind::Frames { .. } => shown.frames_requested = false,
                    _ => shown.full_requested = false,
                }
            }
        }
        for done in self.loader.poll() {
            let loaded = match done {
                Done::Image(loaded) => loaded,
                Done::Animation { path, frames } => {
                    if keep.contains(&path)
                        && let Some(mut entry) = self.cache.remove(&path)
                    {
                        if let Entry::Image(img) = &mut entry {
                            img.set_animation(frames);
                        }
                        self.cache.insert(path, entry, &keep);
                    }
                    continue;
                }
            };
            // A result nobody needs any more (paged far away) is dropped.
            if !keep.contains(&loaded.path) {
                continue;
            }
            if loaded.full && !self.cache.contains(&loaded.path) {
                continue;
            }
            if loaded.full && self.drawn.as_ref() != Some(&loaded.path) {
                if let Some(Entry::Image(shown)) = self.cache.get_mut(&loaded.path) {
                    shown.full_requested = false;
                }
                continue;
            }
            if loaded.full
                && let Err(e) = &loaded.result
            {
                log::warn!("full resolution not loaded: {}", e.code());
                continue;
            }
            self.to_warm.push(loaded.path.clone());
            let entry = match loaded.result {
                Ok(prepared) => {
                    let mut image = ShownImage::upload(ctx, &loaded.path, prepared);
                    if let Some(turn) = self.files.view_turn(&loaded.path) {
                        image.reorient(turn);
                    }
                    Entry::Image(image)
                }
                Err(e) => Entry::Failed(e.code()),
            };
            self.cache.insert(loaded.path, entry, &keep);
        }
    }

    /// Chooses what to draw this frame: the wanted image if ready, else the previous one.
    fn update_drawn(&mut self) {
        let Some(wanted) = self.wanted.clone() else {
            return;
        };
        let ready = self.cache.contains(&wanted) || crate::media::is_playable(&wanted);
        if self.drawn.as_ref() == Some(&wanted) || !ready {
            return;
        }
        self.drawn = Some(wanted);
        self.view.reset();
    }

    fn update_title(&mut self, ctx: &egui::Context) {
        let name = self
            .wanted
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned());
        let name = name.map(|n| {
            if self.edit.dirty() {
                format!("{n} *")
            } else {
                n
            }
        });
        let title = match (name, self.index, &self.folder) {
            (Some(name), Some(i), Some(f)) => format!("{name} ({}/{}) - Rust-View", i + 1, f.len()),
            (Some(name), _, _) => format!("{name} - Rust-View"),
            _ => "Rust-View".to_owned(),
        };
        if title != self.title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title = title;
        }
    }

    fn run(&mut self, action: Action, ctx: &egui::Context) {
        log::debug!("action {action:?} on {:?}", self.wanted);
        if self.slideshow_action(action, ctx) {
            return;
        }
        if self.editing() && self.run_in_editor(action, ctx) {
            return;
        }
        match action {
            Action::OpenFile => self.open_file_dialog(),
            Action::Screenshot => self.screenshot_action(),
            Action::Print => self.print_action(None, ctx),
            Action::ExtractIcons => self.extract_icons_action(ctx),
            Action::Slideshow => self.slideshow_from_viewer(false, ctx),
            Action::SlideshowNow => self.slideshow_from_viewer(true, ctx),
            Action::SlideshowPause => {}
            Action::ToggleEdit => self.enter_editor(),
            Action::ToggleGrid => self.toggle_grid(),
            Action::ToggleInfo => self.toggle_info(),
            Action::ExifDate => self.exif_date_action(),
            Action::Iptc => self.iptc_action(),
            Action::Batch => self.batch_action(),
            Action::Search => self.search_action(),
            Action::AutoRotate => self.auto_rotate_action(),
            Action::Save => self.save(None),
            Action::SaveAs => self.save_as(None),
            Action::Redo
            | Action::Confirm
            | Action::Instant(_)
            | Action::EffectTool(_)
            | Action::ToggleGuideGrid => {}
            Action::Escape => {
                let reported = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
                let fullscreen = reported && !self.fullscreen_left;
                log::info!("Esc: fullscreen reported {reported}, counted {fullscreen}");
                if self.files.close_dialog() || self.edit.dialog_open() {
                    // a dialog was open: only that closes
                } else if self.close_settings_window() {
                    // a settings window was open: only that closes
                } else if self.cancel_grid_op() {
                    // a batch was running: Esc cancels it, the app stays
                } else if fullscreen && self.settings.esc_leaves_fullscreen_first {
                    self.fullscreen_left = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
                } else {
                    log::info!("Esc: closing");
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
            Action::ToggleFullscreen => {
                let reported = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
                let fullscreen = reported && !self.fullscreen_left;
                self.fullscreen_left = fullscreen;
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!fullscreen));
            }
            Action::Next => self.go(1, None),
            Action::Prev => self.go(-1, None),
            Action::First => self.go(0, Some(0)),
            Action::Last => {
                let last = self
                    .folder
                    .as_ref()
                    .map_or(0, |f| f.len().saturating_sub(1));
                self.go(0, Some(last));
            }
            Action::TogglePause
            | Action::StepFrame(_)
            | Action::Seek(_)
            | Action::Volume(_)
            | Action::ToggleMute
                if self.drawn_is_media() =>
            {
                if let Some(player) = self.video.player() {
                    match action {
                        Action::TogglePause => player.toggle_pause(),
                        Action::StepFrame(d) => player.step_frame(d),
                        Action::Seek(s) => player.seek_by(s),
                        Action::Volume(d) => player.set_volume(player.props.volume + d),
                        Action::ToggleMute => player.toggle_mute(),
                        _ => {}
                    }
                }
            }
            Action::Seek(_) | Action::Volume(_) | Action::ToggleMute => {}
            Action::Trash
            | Action::Rename
            | Action::CopyToFolder
            | Action::MoveToFolder
            | Action::Reveal
            | Action::CopyImage
            | Action::CopyPath
            | Action::Undo
            | Action::Turn(_)
            | Action::SortBy(_)
            | Action::ToggleDescending
            | Action::Show(_) => self.run_file_action(action, ctx),
            Action::TogglePause | Action::StepFrame(_) => {
                let now = ctx.input(|i| i.time);
                if let Some(path) = self.drawn.clone()
                    && let Some(Entry::Image(img)) = self.cache.get_mut(&path)
                    && let Some(playback) = img.animation.as_mut()
                {
                    match action {
                        Action::StepFrame(delta) => playback.step(delta),
                        _ => playback.toggle_pause(now),
                    }
                }
            }
        }
    }

    /// Plays the animation of the drawn image (if any) and schedules the next frame.
    fn animate(&mut self, ctx: &egui::Context) {
        let Some(path) = self.drawn.clone() else {
            return;
        };
        let now = ctx.input(|i| i.time);
        if let Some(Entry::Image(img)) = self.cache.get_mut(&path)
            && let Some(wait) = img.animate(now)
        {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(wait));
        }
    }

    /// The shown image may be animated: decode its frames now (not for prefetched images).
    fn request_frames_if_needed(&mut self) {
        let Some(path) = self.drawn.clone() else {
            return;
        };
        let max_bytes = self.settings.cache_mb as usize * MB / 4;
        if let Some(Entry::Image(shown)) = self.cache.get_mut(&path)
            && shown.may_animate
            && !shown.frames_requested
        {
            shown.frames_requested = true;
            self.loader.request_frames(path, max_bytes);
        }
    }

    /// Zoomed in beyond the reduced JPEG: load the full resolution once.
    fn request_full_resolution_if_needed(&mut self, frame: Option<Frame>) {
        let (Some(path), Some(frame)) = (self.drawn.clone(), frame) else {
            return;
        };
        let needed = self.view.scale(&frame) * frame.pixels_per_point;
        if let Some(Entry::Image(shown)) = self.cache.get_mut(&path)
            && !shown.full_requested
            && needed > shown.texture_scale * 1.01
        {
            shown.full_requested = true;
            log::info!(
                "zoomed in to {:.0}%: loading full resolution",
                needed * 100.0
            );
            self.loader.request_full(path);
        }
    }
}

impl RustViewApp {
    /// Follows setting and system dark/light changes.
    fn update_theme(&mut self, ctx: &egui::Context) {
        let system_dark = ctx.system_theme() != Some(egui::Theme::Light);
        let source = (
            self.settings.theme_style.clone(),
            self.settings.theme_mode.clone(),
            system_dark,
        );
        if source != self.theme_source {
            self.theme = crate::theme::theme_for(&source.0, &source.1, system_dark);
            self.theme.apply(ctx);
            self.theme_source = source;
        }
    }

    fn settings_changed(&mut self, ctx: &egui::Context) {
        crate::i18n::set_language(&self.settings.language);
        crate::platform::localize_app_menu(&crate::ui::credit::app_menu_texts());
        if let Some(e) = self.edit.editor.as_mut() {
            e.set_budget(self.settings.edit_memory_mb as usize * MB);
        }
        self.cache.set_budget(self.settings.cache_mb as usize * MB);
        if let Some(pool) = &self.thumbs {
            pool.set_budget_mb(self.settings.thumb_cache_mb);
        }
        self.update_theme(ctx);
        self.settings_dirty = true;
        self.title.clear(); // the title may contain translated text later
    }

    /// Files dropped on the window: the first one is opened.
    fn receive_dropped_files(&mut self, ctx: &egui::Context) {
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .collect()
        });
        if let Some(path) = dropped.into_iter().next() {
            self.open_external(path, ctx);
        }
    }

    fn paint_message(&self, painter: &egui::Painter, area: egui::Rect, lines: &[String]) {
        let color = self.theme.on_viewer(self.settings.background);
        let mut y = area.center().y - (lines.len() as f32 - 1.0) * 14.0;
        for (i, line) in lines.iter().enumerate() {
            let size = if i == 0 { 16.0 } else { 13.0 };
            painter.text(
                egui::pos2(area.center().x, y),
                egui::Align2::CENTER_CENTER,
                line,
                egui::FontId::proportional(size),
                color,
            );
            y += 28.0;
        }
    }

    /// What the info bar shows for the wanted image.
    fn info(&self, zoom: Option<f32>) -> Option<Info> {
        let wanted = self.wanted.as_ref()?;
        let name = wanted.file_name()?.to_string_lossy().into_owned();
        // Size and format only when the drawn image is the wanted one.
        let entry = self
            .drawn
            .as_ref()
            .filter(|d| *d == wanted)
            .and_then(|d| self.cache.peek(d));
        if crate::media::is_playable(wanted) {
            let props = self.video.player().map(|p| &p.props);
            let format = wanted
                .extension()
                .map(|e| e.to_string_lossy().to_uppercase());
            return Some(Info {
                name,
                size: props.and_then(|p| p.size),
                file_size: self.media_file_size,
                format: None,
                format_text: format,
                zoom_percent: None,
                animation: None,
                edit_button: false,
                position: self
                    .index
                    .zip(self.folder.as_ref().map(|f| f.len()))
                    .map(|(i, n)| (i + 1, n)),
            });
        }
        let entry = entry.filter(|_| !self.editing());
        if let Some(e) = self.edit.editor.as_ref().filter(|e| e.ready()) {
            return Some(Info {
                name,
                size: e.size(),
                file_size: None,
                format: Some(e.format),
                format_text: None,
                zoom_percent: zoom,
                animation: None,
                edit_button: false,
                position: self
                    .index
                    .zip(self.folder.as_ref().map(|f| f.len()))
                    .map(|(i, n)| (i + 1, n)),
            });
        }
        let edit_button = self.settings.edit_button
            && matches!(entry, Some(Entry::Image(_)))
            && !crate::decode::exe_icons::is_exe_path(wanted);
        let (size, file_size, format, animation) = match entry {
            Some(Entry::Image(img)) => (
                Some(img.display_size),
                Some(img.file_size),
                Some(img.format),
                img.animation
                    .as_ref()
                    .map(|p| (p.index + 1, p.frames.len(), p.paused)),
            ),
            _ => (None, None, None, None),
        };
        let position = self
            .index
            .zip(self.folder.as_ref().map(|f| f.len()))
            .map(|(i, n)| (i + 1, n));
        Some(Info {
            name,
            size,
            file_size,
            format,
            format_text: None,
            zoom_percent: zoom,
            animation,
            position,
            edit_button,
        })
    }
}

impl RustViewApp {
    /// Draws the video frame (or the audio / loading / missing mpv screen).
    /// Returns true once something final is on screen.
    fn paint_media(
        &mut self,
        ui: &mut egui::Ui,
        painter: &egui::Painter,
        area: egui::Rect,
        frame: Option<Frame>,
    ) -> bool {
        if let Some(reason) = self.video.unavailable() {
            log::debug!("video unavailable: {reason}");
            let lines = [
                t("video.no_mpv"),
                t(crate::platform::mpv_install_hint_key()),
            ];
            self.paint_message(painter, area, &lines);
            let button = egui::Rect::from_center_size(
                area.center() + egui::vec2(0.0, 70.0),
                egui::vec2(260.0, 32.0),
            );
            if ui
                .put(button, egui::Button::new(t("video.open_default")))
                .clicked()
                && let Some(path) = &self.drawn
            {
                crate::platform::open_external(path);
            }
            return true;
        }
        let Some(player) = self.video.player() else {
            self.paint_message(painter, area, &[t("video.loading")]);
            return false;
        };
        if player.props.error.is_some() {
            let lines = [t("video.failed"), t("error.continue_hint")];
            self.paint_message(painter, area, &lines);
            return true;
        }
        let audio =
            self.drawn.as_deref().and_then(crate::media::kind) == Some(crate::media::Kind::Audio);
        match frame {
            Some(frame) => {
                player.paint(painter, self.view.image_rect(&frame));
                player.has_frame()
            }
            None if !audio => {
                // Size not known yet: let mpv set up its renderer.
                player.paint(painter, area);
                false
            }
            None if player.props.loaded => {
                // Audio only: the name in large letters and a note.
                let name = self
                    .drawn
                    .as_ref()
                    .and_then(|p| p.file_name())
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                self.paint_message(painter, area, &[name, t("video.audio")]);
                true
            }
            None => false,
        }
    }

    /// The playback bar of a video; runs what was clicked.
    fn show_video_controls(&mut self, ui: &mut egui::Ui, area: egui::Rect, alpha: f32) {
        let accent = self.theme.palette.accent;
        let Some(player) = self.video.player() else {
            return;
        };
        if player.props.error.is_some() {
            return;
        }
        let commands = controls::show(
            ui,
            area,
            crate::viewer::info_bar::HEIGHT,
            &player.props,
            alpha,
            accent,
        );
        for command in commands {
            match command {
                controls::Command::TogglePause => player.toggle_pause(),
                controls::Command::SeekTo { seconds, exact } => player.seek_to(seconds, exact),
                controls::Command::ToggleMute => player.toggle_mute(),
                controls::Command::SetVolume(v) => player.set_volume(v),
            }
        }
    }
}

impl RustViewApp {
    /// Paints what the viewer area shows: the editor canvas, the video, the image (with its
    /// checkerboard), an error message or the empty start screen, and the drop highlight.
    /// Returns the path that was really painted (None: nothing yet).
    fn paint_viewer(
        &mut self,
        ui: &mut egui::Ui,
        painter: &egui::Painter,
        area: egui::Rect,
        frame: Option<Frame>,
        editing: bool,
        media: bool,
    ) -> Option<PathBuf> {
        let drawn = self.drawn.clone();
        let mut painted = None;
        if editing {
            self.paint_editor(painter, area, frame);
            painted = drawn.clone();
        } else if media {
            if self.paint_media(ui, painter, area, frame) {
                painted = drawn.clone();
            }
        } else {
            match drawn.as_ref().and_then(|p| self.cache.get(p)) {
                Some(Entry::Image(shown)) => {
                    if let Some(frame) = &frame {
                        let rect = self.view.image_rect(frame);
                        if shown.has_alpha {
                            self.checkerboard.paint(painter, rect.intersect(area));
                        }
                        shown.paint(painter, rect);
                        painted = drawn.clone();
                    }
                }
                Some(Entry::Failed(code)) => {
                    let lines = [t(error_key(code)), t("error.continue_hint")];
                    self.paint_message(painter, area, &lines);
                    painted = drawn.clone();
                }
                None => {
                    if self.wanted.is_none() {
                        self.paint_message(painter, area, &[t("viewer.drop_hint")]);
                        // The new version button, if the check found one.
                        let height = crate::ui::credit::block_height();
                        let rect = egui::Rect::from_min_max(
                            egui::pos2(area.center().x - 130.0, area.max.y - 14.0 - height),
                            egui::pos2(area.center().x + 130.0, area.max.y - 14.0),
                        );
                        let mut child = ui.new_child(
                            egui::UiBuilder::new()
                                .max_rect(rect)
                                .layout(egui::Layout::top_down(egui::Align::Center)),
                        );
                        crate::ui::credit::start_screen(&mut child, &self.theme.palette);
                    }
                }
            }
        }
        if ui.ctx().input(|i| !i.raw.hovered_files.is_empty()) {
            painter.rect_filled(area, 0.0, self.theme.palette.accent.gamma_multiply(0.15));
            self.paint_message(painter, area, &[t("viewer.drop_hint")]);
        }
        painted
    }
}

/// Windows narrower than this (points) start with the editor panel collapsed.
const NARROW_WINDOW: f32 = 700.0;

impl eframe::App for RustViewApp {
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        #[cfg(feature = "dev-tools")]
        if let Ok(mut events) = dev::INJECTED.lock() {
            raw_input.events.append(&mut events);
        }
        #[cfg(not(feature = "dev-tools"))]
        let _ = raw_input;
    }

    fn on_exit(&mut self, gl: Option<&eframe::glow::Context>) {
        if self.settings_dirty {
            self.settings.save();
        }
        self.video.shutdown(gl);
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        self.theme.viewer_bg(self.settings.background)
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.frames += 1;

        if self.frames == 1 {
            open_queue::disarm_early();
            crate::platform::localize_app_menu(&crate::ui::credit::app_menu_texts());
        }
        // Files from Finder / a second instance: the last one wins.
        let incoming = open_queue::take_all().pop();
        self.incoming.clone_from(&incoming);
        self.receive_dropped_files(&ctx);
        self.receive_decoded(&ctx);
        self.incoming = None;
        if let Some(path) = incoming {
            self.open_external(path, &ctx);
        }
        self.receive_folder();
        self.video.update();
        self.update_drawn();
        self.update_theme(&ctx);

        self.intercept_close(&ctx);
        if self.close_after_jobs && !self.jobs_running() {
            self.close_after_jobs = false;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if self.fullscreen_left && !ctx.input(|i| i.viewport().fullscreen.unwrap_or(false)) {
            self.fullscreen_left = false;
        }
        if crate::platform::take_settings_request()
            || ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Comma))
        {
            self.settings_open = !self.settings_open;
        }
        if crate::platform::take_help_request()
            || ctx.input_mut(|i| {
                i.consume_key(egui::Modifiers::NONE, egui::Key::F1)
                    || i.consume_key(egui::Modifiers::COMMAND, egui::Key::Questionmark)
            })
        {
            self.help_open = !self.help_open;
        }
        if crate::platform::take_about_request() {
            self.about_open = true;
        }
        if self.grid.is_some() {
            self.grid_frame(ui, &ctx);
            return;
        }
        self.reenter_editor();

        if self.edit.editor.is_some() {
            self.edit_panel_ui(ui, &ctx);
        }
        self.info_panel_ui(ui);
        let editing = self.edit.editor.as_ref().is_some_and(|e| e.ready());
        let area = if self.editing() || self.info_visible() {
            ui.available_rect_before_wrap()
        } else {
            ui.max_rect()
        };
        let response = ui.interact(
            area,
            ui.scope_id().with("viewer"),
            egui::Sense::click_and_drag(),
        );
        let drawn = self.drawn.clone();
        let media = self.drawn_is_media();
        let image_size = if editing {
            self.edit
                .editor
                .as_ref()
                .and_then(|e| e.size())
                .map(|[w, h]| egui::vec2(w as f32, h as f32))
        } else if media {
            self.video
                .player()
                .and_then(|p| p.props.size)
                .map(|[w, h]| egui::vec2(w as f32, h as f32))
        } else {
            drawn.as_ref().and_then(|p| match self.cache.get(p) {
                Some(Entry::Image(s)) => Some(s.display_size_vec()),
                _ => None,
            })
        };
        let frame = image_size.map(|image| Frame {
            area,
            image,
            pixels_per_point: ctx.pixels_per_point(),
            enlarge: media,
        });
        let keyboard = !self.settings_open
            && !self.help_open
            && !self.about_open
            && !self.files.dialog_open()
            && !self.edit.dialog_open()
            && !ctx.egui_wants_keyboard_input()
            && self.bench.is_none();
        let in_editor = self.editing();
        let view = match self.edit.editor.as_mut() {
            Some(e) if editing => &mut e.view,
            _ => &mut self.view,
        };
        let actions = input::handle(
            &ctx,
            &response,
            view,
            frame,
            &mut self.input,
            self.settings.wheel_pages,
            keyboard,
            media,
            in_editor,
        );
        for action in actions {
            self.run(action, &ctx);
        }
        if editing {
            self.editor_input(&ctx, &response, frame, area);
        } else if response.double_clicked() && !media && self.drawn.is_some() {
            self.enter_editor();
        }
        let menu = crate::ui::context_menu::MenuState {
            has_file: self.wanted.is_some(),
            is_media: media,
            is_exe: self
                .wanted
                .as_deref()
                .is_some_and(crate::decode::exe_icons::is_exe_path),
            can_undo: self.files.can_undo(),
            turned: self
                .wanted
                .as_deref()
                .is_some_and(|p| self.files.view_turn(p).is_some()),
            sort_by: self.settings.sort_by,
            descending: self.settings.sort_descending,
            show: self.settings.show,
        };
        if !self.editing()
            && self.slideshow.is_none()
            && let Some(action) = crate::ui::context_menu::show(&response, &menu)
        {
            self.run(action, &ctx);
        }
        #[cfg(feature = "dev-tools")]
        self.dev_pump(&ctx);
        self.request_full_resolution_if_needed(frame);
        self.request_frames_if_needed();
        self.animate(&ctx);

        let painter = ui.painter().with_clip_rect(area);
        let painter = &painter;
        let painted = self.paint_viewer(ui, painter, area, frame, editing, media);

        let zoom = frame.map(|f| self.view.percent(&f));
        let paused = media && self.video.player().is_some_and(|p| p.props.paused);
        let info = self.info(zoom);
        let keep = info.as_ref().is_some_and(|i| i.edit_button);
        let alpha = self
            .info_bar
            .visibility(&ctx, self.dev.screenshot.is_some() || paused || keep);
        if let Some(info) = info
            && self.info_bar.show(
                ui,
                painter,
                area,
                &info,
                alpha,
                self.theme.palette.accent_text,
            )
        {
            self.run(Action::ToggleEdit, &ctx);
        }
        if media {
            self.show_video_controls(ui, area, alpha);
        }

        self.slideshow_overlay(&ctx, painter, area);
        self.settings_ui(&ctx);
        self.files_ui(&ctx);
        self.edit_ui(&ctx);

        for path in std::mem::take(&mut self.to_warm) {
            if let Some(Entry::Image(img)) = self.cache.get_mut(&path) {
                img.warm_up(painter, area);
            }
        }

        self.save_draw_settings(&ctx);
        self.update_title(&ctx);
        self.slideshow_step(&ctx, painted.as_ref());
        self.run_pending_print();
        #[cfg(feature = "dev-tools")]
        self.screenshot_step(&ctx, painted.is_some() || self.wanted.is_none());
        if self.bench.is_some() {
            self.bench_step(&ctx, painted);
        }
    }
}

impl RustViewApp {
    /// Esc: closes the topmost settings window (File types, About, Help, then Settings).
    /// Returns false if none was open.
    pub(super) fn close_settings_window(&mut self) -> bool {
        if self.default_apps.window_open {
            self.default_apps.window_open = false;
        } else if self.about_open {
            self.about_open = false;
        } else if self.help_open {
            self.help_open = false;
        } else if self.settings_open {
            self.settings_open = false;
        } else {
            return false;
        }
        true
    }

    /// The settings window (⌘,).
    fn settings_ui(&mut self, ctx: &egui::Context) {
        if self.settings_open && !self.settings_was_open {
            self.thumb_status.refresh();
            self.default_apps.refresh();
        }
        self.settings_was_open = self.settings_open;
        let mut open = self.settings_open;
        if crate::ui::settings_window::show(
            ctx,
            &mut open,
            &mut self.settings,
            &self.theme.palette,
            &self.thumb_status,
            &mut self.default_apps,
        ) {
            self.settings_changed(ctx);
        }
        self.settings_open = open;
        if open {
            self.default_apps.keep_fresh(ctx);
        } else {
            self.default_apps.window_open = false;
        }
        if crate::ui::file_types_window::show(
            ctx,
            &mut self.default_apps,
            &mut self.settings,
            &self.theme.palette,
        ) {
            self.settings_dirty = true;
        }
        crate::ui::help_window::show(
            ctx,
            &mut self.help_open,
            &mut self.help_search,
            &self.theme.palette,
        );
        crate::ui::about_window::show(ctx, &mut self.about_open, &self.theme.palette);
        if self.settings_dirty && !ctx.input(|i| i.pointer.any_down()) {
            self.settings_dirty = false;
            self.settings.save();
        }
    }

    /// Writes the drawing settings to settings.json when they changed, but not while the
    /// mouse button is down (a slider being dragged would write on every frame).
    fn save_draw_settings(&mut self, ctx: &egui::Context) {
        if (self.settings.draw == self.draw_saved && self.settings.effects == self.effects_saved)
            || ctx.input(|i| i.pointer.any_down())
        {
            return;
        }
        self.draw_saved = self.settings.draw.clone();
        self.effects_saved = self.settings.effects.clone();
        self.settings.save();
    }

    /// The drawn image of the editor and its mapping to the screen.
    fn editor_mapping(&self, frame: Option<Frame>) -> Option<crate::editor::overlay::Mapping> {
        let editor = self.edit.editor.as_ref()?;
        let frame = frame?;
        Some(crate::editor::overlay::Mapping {
            image_rect: editor.view.image_rect(&frame),
            scale: editor.view.scale(&frame),
        })
    }

    /// Left button on the image: the selection (crop, pixelate, blur) or a drawing tool;
    /// also the drawing preview and the text box.
    /// The editor's left panel. Narrow windows start with the collapsed strip.
    fn edit_panel_ui(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        use crate::editor::toolbar::{self, STRIP_WIDTH};
        let narrow = ui.max_rect().width() < NARROW_WINDOW;
        if narrow != self.edit.last_narrow {
            self.edit.last_narrow = narrow;
            self.edit.panel_override = None;
        }
        let was_collapsed = self
            .edit
            .panel_override
            .unwrap_or(self.settings.edit_panel_collapsed || narrow);
        let mut collapsed = was_collapsed;
        let palette = self.theme.palette;
        let Some(editor) = self.edit.editor.as_mut() else {
            return;
        };
        let frame = egui::Frame::new()
            .fill(palette.panel)
            .inner_margin(egui::Margin::same(if was_collapsed { 6 } else { 12 }));
        let lossless = &mut self.settings.lossless_crop;
        let before = *lossless;
        let draw = &mut self.settings.draw;
        let effects = &mut self.settings.effects;
        let panel = if was_collapsed {
            egui::Panel::left("edit_strip")
                .resizable(false)
                .exact_size(STRIP_WIDTH)
        } else {
            egui::Panel::left("edit_panel")
                .resizable(true)
                .default_size(self.settings.edit_panel_width)
                .size_range(200.0..=360.0)
        };
        let out = panel.frame(frame).show(ui, |ui| {
            toolbar::show(
                ui,
                editor,
                lossless,
                draw,
                effects,
                &palette,
                &mut collapsed,
            )
        });
        let commands = out.inner;
        if before != self.settings.lossless_crop {
            self.settings.save();
        }
        if collapsed != was_collapsed {
            self.edit.panel_override = Some(collapsed);
            if !narrow {
                self.settings.edit_panel_collapsed = collapsed;
                self.settings.save();
            }
        } else if !was_collapsed {
            // The width is saved when the border is let go.
            let width = out.response.rect.width();
            if (width - self.settings.edit_panel_width).abs() > 0.5
                && !ui.input(|i| i.pointer.any_down())
            {
                self.settings.edit_panel_width = width.clamp(200.0, 360.0);
                self.settings.save();
            }
        }
        for command in commands {
            self.edit_command(command, ctx);
        }
    }

    fn editor_input(
        &mut self,
        ctx: &egui::Context,
        response: &egui::Response,
        frame: Option<Frame>,
        area: egui::Rect,
    ) {
        use crate::editor::{Tool, draw_tool};
        let Some(map) = self.editor_mapping(frame) else {
            return;
        };
        let pan = self.input.space_held() || self.input.panning;
        let wanted = self.settings.lossless_crop;
        let palette = self.theme.palette;
        let Some(editor) = self.edit.editor.as_mut() else {
            return;
        };
        let Some(size) = editor.size() else { return };
        let popup_open = egui::Popup::is_any_open(ctx);
        let (pressed, down) = ctx.input(|i| (i.pointer.any_pressed(), i.pointer.any_down()));
        if pressed {
            self.edit.click_closes_popup = self.edit.popup_open || popup_open;
        } else if !down {
            self.edit.click_closes_popup = false;
        }
        self.edit.popup_open = popup_open;
        let mut swallow = self.edit.click_closes_popup;
        self.edit.last_map = Some(map);
        let Some(editor) = self.edit.editor.as_mut() else {
            return;
        };
        let alt = ctx.input(|i| i.modifiers.alt);
        let colored = matches!(editor.tool, Tool::Paint(t) if t.has_color());
        let alt_pick = alt && colored;
        if !colored {
            self.settings.draw.picking = false;
        }
        if (self.settings.draw.picking || alt_pick) && response.hovered() && !pan {
            ctx.set_cursor_icon(egui::CursorIcon::Crosshair);
            if pressed && !swallow {
                if let (Some(pos), Some(image)) =
                    (ctx.input(|i| i.pointer.interact_pos()), editor.current())
                    && map.image_rect.contains(pos)
                    && let Some(c) = crate::editor::eyedropper::sample(&image, map, pos)
                {
                    self.settings.draw.color = c;
                    self.settings.draw.remember_color(c);
                }
                self.settings.draw.picking = false;
                self.edit.click_closes_popup = true;
                swallow = true;
            }
        }
        match editor.tool {
            Tool::Crop if !editor.busy() && !swallow => {
                let grid = editor.crop_grid(wanted);
                crate::editor::overlay::crop_input(
                    ctx,
                    response,
                    map,
                    &mut editor.crop,
                    size,
                    grid,
                    pan,
                    false,
                );
            }
            Tool::Paint(tool) if editor.tool.selects() && !swallow => {
                let _ = tool;
                let circle = self.settings.draw.region_shape == RegionShape::Ellipse
                    && ctx.input(|i| i.modifiers.shift);
                crate::editor::overlay::crop_input(
                    ctx,
                    response,
                    map,
                    &mut editor.crop,
                    size,
                    None,
                    pan,
                    circle,
                );
            }
            Tool::Paint(tool) => {
                let events = if swallow {
                    Vec::new()
                } else {
                    draw_tool::input(
                        ctx,
                        response,
                        map,
                        editor,
                        tool,
                        &mut self.settings.draw,
                        pan,
                    )
                };
                let answer =
                    draw_tool::text_ui(ctx, editor, map, area, &self.settings.draw, &palette);
                match answer {
                    draw_tool::TextAnswer::Typing => {}
                    draw_tool::TextAnswer::Cancel => editor.draw.cancel(),
                    draw_tool::TextAnswer::Apply => {
                        if let Some(op) = draw_tool::take_text(editor, &self.settings.draw) {
                            self.apply_paint(op);
                        }
                    }
                }
                for event in events {
                    self.draw_event(event);
                }
                if let Some(editor) = self.edit.editor.as_mut() {
                    draw_tool::update_preview(ctx, editor, map, area, tool, &self.settings.draw);
                }
            }
            Tool::Effect(kind) => {
                crate::editor::effect_tool::update(ctx, editor, area, kind, &self.settings.effects);
                if !swallow {
                    crate::editor::effect_tool::input(
                        ctx,
                        response,
                        map,
                        editor,
                        kind,
                        &mut self.settings.effects,
                        pan,
                    );
                }
            }
            _ => {}
        }
    }

    /// The guide grid over the edited image, when it is on (G).
    fn paint_guide_grid(&self, painter: &egui::Painter, map: crate::editor::overlay::Mapping) {
        let d = &self.settings.draw;
        if d.guide_grid {
            crate::editor::overlay::paint_guide_grid(painter, map.image_rect, d.guide_parts);
        }
    }

    fn paint_editor(&self, painter: &egui::Painter, area: egui::Rect, frame: Option<Frame>) {
        use crate::editor::{Tool, overlay};
        let (Some(editor), Some(map)) = (self.edit.editor.as_ref(), self.editor_mapping(frame))
        else {
            return;
        };
        let Some(shown) = editor.shown() else { return };
        let size = shown.display_size;
        match editor.tool {
            Tool::Straighten { degrees, auto_crop } => {
                let painter = painter.with_clip_rect(area);
                if shown.has_alpha {
                    self.checkerboard
                        .paint(&painter, map.image_rect.intersect(area));
                }
                let rotated =
                    |crop| crate::editor::ops::rotated_size(size[0], size[1], degrees, crop);
                let k = if auto_crop {
                    size[0] as f32 / rotated(true)[0] as f32
                } else {
                    let [bw, bh] = rotated(false);
                    (size[0] as f32 / bw as f32).min(size[1] as f32 / bh as f32)
                };
                let map = overlay::Mapping {
                    image_rect: egui::Rect::from_center_size(
                        map.image_rect.center(),
                        map.image_rect.size() * k,
                    ),
                    scale: map.scale * k,
                };
                shown.paint_rotated(&painter, map.image_rect, degrees);
                overlay::paint_straighten(&painter, area, map, auto_crop.then(|| rotated(true)));
            }
            Tool::Effect(kind) => {
                let painter = painter.with_clip_rect(area);
                if shown.has_alpha {
                    self.checkerboard
                        .paint(&painter, map.image_rect.intersect(area));
                }
                crate::editor::effect_tool::paint(&painter, map, editor, kind, || {
                    shown.paint(&painter, map.image_rect)
                });
                self.paint_guide_grid(&painter, map);
            }
            Tool::Crop | Tool::Paint(_) => {
                if shown.has_alpha {
                    self.checkerboard
                        .paint(painter, map.image_rect.intersect(area));
                }
                shown.paint(painter, map.image_rect);
                self.paint_guide_grid(&painter.with_clip_rect(area), map);
                if editor.tool.selects() {
                    let shape = match editor.tool {
                        Tool::Paint(_) => self.settings.draw.region_shape,
                        _ => RegionShape::Rect,
                    };
                    overlay::paint_crop(painter, area, map, &editor.crop, size, shape);
                }
                if let Tool::Paint(tool) = editor.tool {
                    let painter = painter.with_clip_rect(area);
                    crate::editor::draw_tool::paint(
                        painter.ctx(),
                        &painter,
                        editor,
                        map,
                        tool,
                        &self.settings.draw,
                    );
                }
            }
        }
    }
}
