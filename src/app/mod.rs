//! Main application state.

mod batch_dialog;
mod bench;
mod compare;
#[cfg(feature = "dev-tools")]
mod dev;
mod dev_options;
mod edit;
mod exe_icons;
mod exif_date;
mod file_search;
mod files;
mod filter;
mod folder_open;
#[cfg(test)]
mod folder_open_tests;
#[cfg(test)]
mod folder_slide_tests;
mod grid_mode;
mod grid_ops;
mod info_panel;
mod iptc_edit;
mod keep_zoom;
mod marks;
mod pasted;
#[cfg(test)]
mod places_tests;
mod print;
mod purge;
mod recent;
mod screenshot;
mod slideshow;
mod window_fit;
mod window_level;

use bench::BenchRun;
pub use dev_options::DevOptions;

use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;

use eframe::egui;

use crate::bench::Bench;
use crate::cache::{Cache, Entry};
use crate::editor::retouch::RegionShape;
use crate::folder::Folder;
use crate::i18n::t;
use crate::loader::{Done, Kind, Loader};
use crate::open_queue;
use crate::settings::{PanelPosition, Settings};
use crate::theme::Theme;
use crate::video::{Video, controls};
use crate::viewer::animation::{Playback, step_speed};
use crate::viewer::animation_bar;
use crate::viewer::info_bar::{self, FolderPos, Info, InfoBar};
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
    /// Two pictures side by side (D): the state of the other one.
    compare: Option<Box<compare::Compare>>,
    /// The comparison was just left: the single viewer settles the view in its next pass.
    left_compare: bool,
    view: View,
    /// Z: the zoom is kept while paging.
    keep_zoom: keep_zoom::KeepZoom,
    /// The picture the grid was opened on.
    grid_came_from: Option<PathBuf>,
    input: InputState,
    folder: Option<Folder>,
    folder_rx: Option<Receiver<Folder>>,
    /// A path being looked at in the background: a folder being opened.
    opening: Option<folder_open::Opening>,
    recent: crate::recent::Store,
    reach: crate::reach::Reach,
    /// What the Mac File menu was last built from.
    file_menu: Option<(crate::places::Lists, crate::places::Texts)>,
    /// How often a system dialog was asked for (tests must not open one).
    #[cfg(test)]
    dialog_asks: u32,
    /// The folder is a list of search results (`folder` is a virtual folder).
    search: Option<file_search::SearchView>,
    /// Position of `wanted` in `folder`.
    index: Option<usize>,
    /// The filter took the picture off the screen: where to go on from.
    hidden: Option<PathBuf>,
    /// The filter changed in the grid: where the focus goes on from, until that is known.
    grid_seek: Option<PathBuf>,
    settings: Settings,
    /// The drawing settings as last written to settings.json.
    draw_saved: crate::editor::draw_tool::DrawSettings,
    effects_saved: crate::editor::effect_tool::EffectSettings,
    settings_open: bool,
    /// Esc (or Enter / F) asked to leave full screen and the window has not reported being
    /// windowed since. Until then the window counts as windowed: macOS reports the change
    /// only at the end of its animation, and a second Esc meanwhile must close the app.
    fullscreen_left: bool,
    /// The window stays above the others (see `window_level`). Not saved.
    always_on_top: bool,
    /// The window was full screen in the previous frame.
    was_fullscreen: bool,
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
    /// Favourite / rejected marks, and the gate before file operations.
    marks: marks::Marks,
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
        #[cfg(not(test))]
        let settings = Settings::load(bench.is_some() || dev.is_dev_run());
        #[cfg(test)]
        let settings = Settings::for_tests();
        let reopen_editor =
            settings.edit_reopen && settings.edit_open && bench.is_none() && !dev.is_dev_run();
        let order = crate::folder::Order {
            by: settings.sort_by,
            descending: settings.sort_descending,
            show: settings.show,
        };
        // A folder (or a name that does not say) is looked at before anything is shown.
        let mut wanted = wanted;
        let opening = wanted
            .take_if(|w| !crate::media::named_like_a_file(w))
            .map(|w| folder_open::Opening::start(w, order));
        let folder_rx = wanted
            .as_deref()
            .map(|w| Folder::scan_in_background(w, order));
        #[cfg(not(test))]
        let recent_file = crate::platform::config_dir().map(|d| d.join("recent.json"));
        #[cfg(test)]
        let recent_file = None;
        let mut recent =
            crate::recent::Store::new(recent_file, !settings.read_only(), settings.remember_recent);
        if let Some(path) = &wanted {
            recent.opened_file(path);
        }
        let mut files = files::FileState::default();
        if let Some(path) = &wanted {
            // It is not opened with `show`: its state is noted here.
            files.remember(path);
        }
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
        #[cfg(feature = "dev-tools")]
        let dev = {
            let mut dev = dev;
            if dev.is_dev_run() {
                dev.clipboard = Some(crate::platform::ClipboardContent::Nothing);
            }
            dev
        };
        Self {
            loader,
            cache: Cache::new(settings.cache_mb as usize * MB),
            wanted,
            incoming: None,
            drawn: None,
            compare: None,
            left_compare: false,
            view: View::default(),
            keep_zoom: Default::default(),
            grid_came_from: None,
            input: InputState::default(),
            folder: None,
            folder_rx,
            opening,
            recent,
            reach: Default::default(),
            file_menu: None,
            #[cfg(test)]
            dialog_asks: 0,
            search: None,
            index: None,
            hidden: None,
            grid_seek: None,
            draw_saved: settings.draw.clone(),
            effects_saved: settings.effects.clone(),
            settings,
            settings_open: dev.open_settings,
            fullscreen_left: false,
            always_on_top: false,
            was_fullscreen: false,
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
            files,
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
            marks: Default::default(),
            close_after_jobs: false,
            settings_dirty: false,
            print_ready: None,
            slideshow: None,
        }
    }

    /// The drawn file is a video or audio file (and on screen: not behind the editor).
    fn drawn_is_media(&self) -> bool {
        !self.editing() && self.drawn.as_deref().is_some_and(crate::media::is_playable)
    }

    /// Opens a file or a folder from outside (argument, Finder, drop). A name that does
    /// not say which it is gets looked at first, in the background.
    fn open(&mut self, path: PathBuf) {
        log::info!("open: {}", path.display());
        self.opening = None;
        if crate::media::named_like_a_file(&path) {
            self.open_file(path);
        } else {
            self.opening = Some(folder_open::Opening::start(path, self.order()));
        }
    }

    /// Shows a file; its folder is listed again.
    fn open_file(&mut self, path: PathBuf) {
        self.leave_compare();
        self.slideshow_folder_changed();
        self.close_grid(None);
        // Another file of the filtered folder keeps the filter if it matches it.
        let keep = self.search.is_none()
            && self
                .folder
                .as_ref()
                .is_some_and(|f| f.keeps_filter_for(&path));
        self.search = None;
        self.hidden = None;
        if !keep {
            self.folder = None;
        }
        self.index = self.folder.as_ref().and_then(|f| f.index_of(&path));
        self.folder_rx = Some(Folder::scan_in_background(&path, self.order()));
        self.show(path);
    }

    /// ⌘O: asks for a file with the system dialog (blocks until closed, like the folder
    /// pickers) and opens it as if it came from Finder.
    fn open_file_dialog(&mut self) {
        if self.editing() || self.modal_busy() {
            return;
        }
        #[cfg(test)]
        {
            self.dialog_asks += 1;
            return;
        }
        #[cfg_attr(test, allow(unreachable_code))]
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
        let picked = dialog.pick_file();
        // A menu line chosen while the dialog was up (⌘O again) is not acted on.
        crate::platform::take_file_menu_command();
        if let Some(path) = picked {
            self.open_new(path);
        }
    }

    /// Starts showing `path`: from the cache if there, otherwise decoded in the background.
    fn show(&mut self, path: PathBuf) {
        if crate::media::is_playable(&path) {
            self.media_file_size = std::fs::metadata(&path).ok().map(|m| m.len());
            if self.editing_pasted() {
                self.video.stop();
            } else {
                self.video.play(&path);
            }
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
        // While the folder slider is dragged the pictures pass by: only after release.
        if self.info_bar.dragging() {
            return;
        }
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
        keep.extend(self.on_screen());
        keep
    }

    /// The pictures on screen or about to be.
    fn on_screen(&self) -> Vec<PathBuf> {
        [
            self.wanted.as_ref(),
            self.drawn.as_ref(),
            self.incoming.as_ref(),
            self.companion(),
        ]
        .into_iter()
        .flatten()
        .cloned()
        .collect()
    }

    /// `path` is a picture the user sees: full resolution is worth keeping for it.
    fn is_visible(&self, path: &Path) -> bool {
        [self.drawn.as_ref(), self.companion()]
            .into_iter()
            .any(|p| p.is_some_and(|p| p == path))
    }

    /// The texture memory one picture may take: half of the cache for each of two.
    fn side_limit(&self) -> Option<usize> {
        self.compare
            .as_ref()
            .map(|_| self.settings.cache_mb as usize * MB / 2)
    }

    fn receive_folder(&mut self) {
        let Some(mut folder) = self.folder_rx.as_ref().and_then(|rx| rx.try_recv().ok()) else {
            return;
        };
        self.folder_rx = None;
        if let Some(old) = &self.folder {
            // The picture on screen stays, unless the filter is about to leave it.
            let keep = self
                .wanted
                .as_deref()
                .filter(|w| self.grid.is_none() && old.keeps_on_relist(w));
            let marks = &self.marks;
            folder.carry_filter(old, keep, &|p| marks.known(p));
        }
        self.slideshow_folder_rescanned(&folder);
        let old_index = self.index;
        let new_index = self.wanted.as_deref().and_then(|w| folder.index_of(w));
        let len = folder.len();
        self.folder = Some(folder);
        self.index = new_index;
        self.ensure_watch();
        self.compare_folder_changed();
        if new_index.is_none()
            && let Some(gone) = self.wanted.clone().filter(|w| !w.exists())
        {
            self.cache.remove(&gone);
            if self.compare.is_some() {
                self.compare_replace_active(old_index.unwrap_or(0));
            } else if len == 0 {
                self.video.stop();
                self.hidden = self.wanted.take();
                self.drawn = None;
            } else {
                let i = old_index.unwrap_or(0).min(len - 1);
                if let Some(next) = self.folder.as_ref().and_then(|f| f.get(i)).cloned() {
                    self.index = Some(i);
                    self.show(next);
                }
            }
            self.sync_filter();
            return;
        }
        self.sync_filter();
        self.prefetch_neighbours();
    }

    /// Pages by `delta` (or to the first / last image with `absolute`).
    fn go(&mut self, delta: isize, absolute: Option<usize>) {
        if self.compare.is_some() {
            self.compare_go(delta, absolute);
            return;
        }
        // Without a position there is nothing to page from, unless a filter made it so.
        if self.index.is_none() && self.filter() == crate::folder::Filter::All {
            return;
        }
        let Some(folder) = &mut self.folder else {
            return;
        };
        let target = match (self.index, absolute) {
            (_, Some(i)) => (i < folder.len()).then_some(i),
            (Some(index), None) => folder.step(index, delta, self.settings.wrap),
            // The picture on screen is not in the view (a filter still reading marks).
            (None, None) => self
                .wanted
                .as_deref()
                .and_then(|w| folder.next_from(w, delta > 0))
                .and_then(|p| folder.index_of(&p)),
        };
        if let Some(target) = target.filter(|&t| Some(t) != self.index) {
            let back = delta < 0 || absolute.is_some() && self.index.is_some_and(|i| target < i);
            let marks = &self.marks;
            if let Some((index, path)) = folder.page_to(target, &|p| marks.known(p)) {
                self.direction = if back { -1 } else { 1 };
                self.index = Some(index);
                self.hidden = None;
                self.show(path);
            }
        }
    }

    /// The folder slider's list, if there is something to slide over.
    fn folder_pos(&self) -> Option<FolderPos> {
        let len = self.folder.as_ref()?.len();
        (len >= 2 && self.slideshow.is_none()).then_some(FolderPos {
            index: self.index,
            len,
        })
    }

    /// The slider is held over position `target`, or was let go there. A drag shows one
    /// picture after the other, as fast as they decode.
    fn slide_to(&mut self, target: usize, released: bool, ctx: &egui::Context) {
        // A video would start to play (and sound) for a moment: it waits for the release.
        let playable = self
            .folder
            .as_ref()
            .and_then(|f| f.get(target))
            .is_some_and(|p| crate::media::is_playable(p));
        if playable && !released {
            return;
        }
        if released || self.drawn == self.wanted {
            let before = self.index;
            self.go(0, Some(target));
            if self.index != before {
                ctx.request_repaint();
            }
        }
        if released {
            self.prefetch_neighbours();
        }
    }

    /// The bar went away under a drag of the slider.
    fn end_folder_drag(&mut self) {
        if self.info_bar.cancel_drag() {
            self.prefetch_neighbours();
        }
    }

    fn receive_decoded(&mut self, ctx: &egui::Context) {
        let keep = self.keep_list();
        let on_screen = self.on_screen();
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
                Done::Stale { path, kind } => {
                    log::info!("read before a rename, again: {}", path.display());
                    match (self.cache.get_mut(&path), kind) {
                        (Some(Entry::Image(shown)), Kind::Full) => shown.full_requested = false,
                        (Some(Entry::Image(shown)), Kind::Frames { .. }) => {
                            shown.frames_requested = false;
                        }
                        (None, Kind::Image) if on_screen.contains(&path) => {
                            self.loader.request(path);
                        }
                        _ => {}
                    }
                    continue;
                }
                Done::Animation { path, frames, cut } => {
                    if !keep.contains(&path) {
                        // Paged far away meanwhile: asked for again when it is back.
                        if let Some(Entry::Image(img)) = self.cache.get_mut(&path) {
                            img.frames_requested = false;
                        }
                    } else if let Some(mut entry) = self.cache.remove(&path) {
                        if let Entry::Image(img) = &mut entry {
                            img.set_animation(frames, cut);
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
            if loaded.full && !self.is_visible(&loaded.path) {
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
                    if let Some(limit) = loaded.held_at {
                        image.hold_at(limit);
                    }
                    Entry::Image(image)
                }
                Err(e) => Entry::Failed(e.code()),
            };
            // Two compared pictures each take up to half: nothing else is protected then.
            let pair = self.compare.is_some();
            let protected = if pair || loaded.full && self.keep_zoom.is_on() {
                &on_screen
            } else {
                &keep
            };
            self.cache.insert(loaded.path, entry, protected);
            if pair {
                log::info!(
                    "compare: cache holds {} MB of {} MB",
                    self.cache.used_bytes() / MB,
                    self.settings.cache_mb
                );
            }
        }
    }

    /// Chooses what to draw this frame: the wanted image if ready, else the previous one.
    fn update_drawn(&mut self, ctx: &egui::Context) {
        let Some(wanted) = self.wanted.clone() else {
            return;
        };
        let ready = self.cache.contains(&wanted) || crate::media::is_playable(&wanted);
        if self.drawn.as_ref() == Some(&wanted) || !ready {
            return;
        }
        self.drawn = Some(wanted);
        self.view.reset();
        let now = ctx.input(|i| i.time);
        let hold = self.slideshow.is_some() || self.compare.is_some();
        self.keep_zoom.picture_drawn(now, hold);
        self.reset_playback(now);
        // An open speed list belonged to the file before.
        egui::Popup::close_id(ctx, crate::viewer::playback_bar::speed_popup_id());
    }

    /// The drawn animation plays at normal speed, looping, whenever it comes (back) on screen.
    fn reset_playback(&mut self, now: f64) {
        if let Some(path) = &self.drawn
            && let Some(Entry::Image(img)) = self.cache.get_mut(path)
            && let Some(playback) = img.animation.as_mut()
        {
            playback.reset_for_show(now);
        }
    }

    fn update_title(&mut self, ctx: &egui::Context) {
        // A pasted picture: its own name, no position in the folder.
        let pasted = self
            .edit
            .editor
            .as_ref()
            .filter(|e| e.is_unsaved_new())
            .map(crate::editor::Editor::display_name);
        let index = self.index.filter(|_| pasted.is_none());
        let name = pasted.or_else(|| {
            self.wanted
                .as_ref()
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().into_owned())
        });
        let name = name.map(|n| {
            if self.edit.dirty() {
                format!("{n} *")
            } else {
                n
            }
        });
        let title = match (name, index, &self.folder) {
            (Some(name), Some(i), Some(f)) => {
                let filter = self
                    .filter_label()
                    .map(|label| format!(", {label}"))
                    .unwrap_or_default();
                format!("{name} ({}/{}{filter}) - Rust-View", i + 1, f.len())
            }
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
        if self.compare.is_some() {
            match compare::in_compare(action) {
                compare::InCompare::Stay => {
                    let on_a_file = matches!(
                        action,
                        Action::Trash
                            | Action::Rename
                            | Action::CopyToFolder
                            | Action::MoveToFolder
                            | Action::Mark(_)
                            | Action::Turn(_)
                    );
                    if on_a_file && self.switch_waits() {
                        return;
                    }
                }
                compare::InCompare::Leave => {
                    // T from a comparison of two tiles: back to them.
                    if action == Action::ToggleGrid && self.compare_from_grid() {
                        self.compare_back();
                        return;
                    }
                    self.leave_compare();
                }
                compare::InCompare::Ignore => return,
            }
        }
        match action {
            Action::OpenFile => self.open_file_dialog(),
            Action::OpenFolder => self.open_folder_dialog(),
            Action::PasteClipboard => self.paste_clipboard(ctx),
            Action::Screenshot => self.screenshot_action(),
            Action::Print => self.print_action(None, ctx),
            Action::ExtractIcons => self.extract_icons_action(ctx),
            Action::Slideshow => self.slideshow_from_viewer(false, ctx),
            Action::SlideshowNow => self.slideshow_from_viewer(true, ctx),
            Action::SlideshowPause => {}
            Action::ToggleEdit => self.enter_editor(),
            Action::ToggleGrid => self.toggle_grid(),
            Action::ToggleInfo => self.toggle_info(),
            Action::ToggleCompare => {
                if self.compare.is_some() {
                    self.compare_back();
                } else if !self.editing() {
                    self.enter_compare();
                }
            }
            Action::CompareSwitch => self.switch_side(),
            Action::CompareLink => self.toggle_link(),
            Action::ToggleKeepZoom => self.toggle_keep_zoom(ctx.input(|i| i.time)),
            Action::ToggleAlwaysOnTop => self.toggle_always_on_top(ctx),
            Action::ExifDate => self.exif_date_action(),
            Action::Iptc => self.iptc_action(),
            Action::Batch => self.batch_action(),
            Action::Search => self.search_action(),
            Action::AutoRotate => self.auto_rotate_action(),
            Action::Mark(mark) => self.mark_action(mark, ctx),
            Action::Filter(filter) => self.set_filter(filter),
            Action::TrashRejected => self.trash_rejected_action(crate::files::purge::Bin::System),
            Action::Save => self.save(None),
            Action::SaveAs => self.save_as(None),
            Action::SaveFrame => self.save_frame_action(),
            Action::Redo
            | Action::Confirm
            | Action::Instant(_)
            | Action::EffectTool(_)
            | Action::ToggleGuideGrid => {}
            Action::Escape => {
                let reported = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
                let fullscreen = reported && !self.fullscreen_left;
                log::info!("Esc: fullscreen reported {reported}, counted {fullscreen}");
                let speed_list = crate::viewer::playback_bar::speed_popup_id();
                if egui::Popup::is_id_open(ctx, speed_list) {
                    // the list of speeds was open: only that closes
                    egui::Popup::close_id(ctx, speed_list);
                } else if self.files.close_dialog() || self.edit.dialog_open() {
                    // a dialog was open: only that closes
                } else if self.close_settings_window() {
                    // a settings window was open: only that closes
                } else if self.cancel_opening() {
                    // a folder was being listed: only that is given up
                } else if self.cancel_grid_op() {
                    // a batch was running: Esc cancels it, the app stays
                } else if self.compare.is_some() {
                    self.compare_back();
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
            Action::TogglePause | Action::StepFrame(_) | Action::Speed(_) => {
                let now = ctx.input(|i| i.time);
                if let Some(playback) = self.playback() {
                    match action {
                        Action::StepFrame(delta) => playback.step(delta),
                        Action::Speed(delta) => {
                            playback.set_speed(step_speed(playback.speed(), delta), now);
                        }
                        _ => playback.toggle_pause(now),
                    }
                    // The bar comes back to show what the key did.
                    self.info_bar.mark_activity(now);
                }
            }
        }
    }

    /// The player of the drawn image, if it is an animation.
    fn playback(&mut self) -> Option<&mut Playback> {
        match self.cache.get_mut(self.drawn.as_ref()?)? {
            Entry::Image(img) => img.animation.as_mut(),
            Entry::Failed(_) => None,
        }
    }

    /// What the animation's bar shows; None when there is no bar (a still image, the
    /// editor, a slideshow).
    fn animation_bar(&mut self) -> Option<animation_bar::Props> {
        if self.editing() || self.slideshow.is_some() || self.drawn_is_media() {
            return None;
        }
        let playback = self.playback()?;
        Some(animation_bar::Props {
            index: playback.index,
            count: playback.frames.len(),
            paused: playback.paused,
            looping: playback.looping,
            speed: playback.speed(),
            scrubbing: playback.scrubbing(),
        })
    }

    /// Draws the animation's bar and runs what was clicked.
    fn show_animation_controls(
        &mut self,
        ui: &mut egui::Ui,
        area: egui::Rect,
        props: &animation_bar::Props,
        alpha: f32,
    ) {
        let accent = self.theme.palette.accent;
        let commands = animation_bar::show(
            ui,
            area,
            crate::viewer::info_bar::HEIGHT,
            props,
            alpha,
            accent,
        );
        if commands.is_empty() {
            return;
        }
        let now = ui.input(|i| i.time);
        let Some(playback) = self.playback() else {
            return;
        };
        for command in commands {
            match command {
                animation_bar::Command::TogglePause => playback.toggle_pause(now),
                animation_bar::Command::Step(delta) => playback.step(delta),
                animation_bar::Command::Seek(index) => {
                    playback.set_scrubbing(true, now);
                    playback.seek(index);
                }
                animation_bar::Command::Release => playback.set_scrubbing(false, now),
                animation_bar::Command::SetSpeed(speed) => playback.set_speed(speed, now),
                animation_bar::Command::ToggleLoop => playback.looping = !playback.looping,
            }
        }
        ui.ctx().request_repaint();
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
        // Compared animations show a still frame.
        if self.compare.is_some() {
            return;
        }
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
    fn request_full_resolution_if_needed(&mut self, ctx: &egui::Context, frame: Option<Frame>) {
        if self.editing_pasted() {
            return; // the frame is the pasted picture's, not that of the drawn file
        }
        if self.compare.is_some() {
            return; // just entered: the frame is still that of the single picture
        }
        let (Some(path), Some(frame)) = (self.drawn.clone(), frame) else {
            return;
        };
        let due = self.full_resolution_due(ctx);
        self.request_full_for(path, self.view, frame, due);
    }

    /// Requests the full resolution of `path` if `view` of it needs more than is loaded.
    fn request_full_for(&mut self, path: PathBuf, view: View, frame: Frame, due: bool) {
        let needed = view.scale(&frame) * frame.pixels_per_point;
        let limit = self.side_limit();
        if let Some(Entry::Image(shown)) = self.cache.get_mut(&path)
            && shown.wants_full(limit)
            && needed > shown.texture_scale * 1.01
            && due
        {
            shown.full_requested = true;
            shown.held_at = None;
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
        self.compare_budget_changed();
        if let Some(pool) = &self.thumbs {
            pool.set_budget_mb(self.settings.thumb_cache_mb);
        }
        self.update_theme(ctx);
        self.settings_dirty = true;
        self.recent.set_enabled(self.settings.remember_recent);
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

    /// The viewer with a filter that leaves nothing: says so, with the way out.
    fn filtered_message(&mut self, ui: &mut egui::Ui, painter: &egui::Painter, area: egui::Rect) {
        if self.reading_marks() {
            self.paint_message(painter, area, &[t("filter.reading")]);
            return;
        }
        self.paint_message(painter, area, &[t("filter.none")]);
        let button = egui::Rect::from_center_size(
            area.center() + egui::vec2(0.0, 40.0),
            egui::vec2(260.0, 32.0),
        );
        if ui.put(button, egui::Button::new(t("filter.off"))).clicked() {
            self.set_filter(crate::folder::Filter::All);
            ui.ctx().request_repaint();
        }
    }

    /// What the info bar shows for the wanted image.
    fn info(&self, zoom: Option<f32>) -> Option<Info> {
        // A pasted picture: nothing about the file behind, and no position.
        if let Some(e) = self.edit.editor.as_ref().filter(|e| e.is_unsaved_new()) {
            return e.ready().then(|| Info {
                size: e.size(),
                file_size: None,
                format: Some(e.format),
                format_text: None,
                notice: None,
                zoom_percent: zoom,
                mark: None,
                keep_zoom: false,
                edit_button: false,
                position: None,
                filter: None,
                slider: None,
            });
        }
        let wanted = self.wanted.as_ref()?;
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
                size: props.and_then(|p| p.size),
                file_size: self.media_file_size,
                format: None,
                format_text: format,
                notice: None,
                zoom_percent: None,
                mark: self.marks.mark_of(wanted),
                keep_zoom: self.keep_zoom.is_on() && self.slideshow.is_none(),
                edit_button: false,
                position: self
                    .index
                    .zip(self.folder.as_ref().map(|f| f.len()))
                    .map(|(i, n)| (i + 1, n)),
                filter: self.filter_label(),
                slider: self.folder_pos(),
            });
        }
        let entry = entry.filter(|_| !self.editing());
        if let Some(e) = self.edit.editor.as_ref().filter(|e| e.ready()) {
            return Some(Info {
                size: e.size(),
                file_size: None,
                format: Some(e.format),
                format_text: None,
                notice: None,
                zoom_percent: zoom,
                mark: None,
                keep_zoom: false,
                edit_button: false,
                position: self
                    .index
                    .zip(self.folder.as_ref().map(|f| f.len()))
                    .map(|(i, n)| (i + 1, n)),
                filter: None,
                slider: None,
            });
        }
        let edit_button = self.settings.edit_button
            && matches!(entry, Some(Entry::Image(_)))
            && !crate::decode::exe_icons::is_exe_path(wanted);
        let (size, file_size, format) = match entry {
            Some(Entry::Image(img)) => (
                Some(img.display_size),
                Some(img.file_size),
                Some(img.format),
            ),
            _ => (None, None, None),
        };
        let position = self
            .index
            .zip(self.folder.as_ref().map(|f| f.len()))
            .map(|(i, n)| (i + 1, n));
        let notice = match entry {
            Some(Entry::Image(img)) => img.animation_limit.map(info_bar::limit_text),
            _ => None,
        };
        Some(Info {
            notice,
            size,
            file_size,
            format,
            format_text: None,
            zoom_percent: zoom,
            mark: self.marks.mark_of(wanted),
            position,
            edit_button,
            filter: self.filter_label(),
            keep_zoom: self.keep_zoom.is_on() && self.slideshow.is_none(),
            slider: self.folder_pos(),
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
        let offer_speed = self.slideshow.is_none();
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
            offer_speed,
        );
        for command in commands {
            match command {
                controls::Command::TogglePause => player.toggle_pause(),
                controls::Command::SeekTo { seconds, exact } => player.seek_to(seconds, exact),
                controls::Command::ToggleMute => player.toggle_mute(),
                controls::Command::SetVolume(v) => player.set_volume(v),
                controls::Command::SetSpeed(s) => player.set_speed(s),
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
                    if self.filtered_away() {
                        self.filtered_message(ui, painter, area);
                    } else if self.wanted.is_none() {
                        // Under a dragged file only the drop hint shows.
                        if ui.ctx().input(|i| i.raw.hovered_files.is_empty()) {
                            self.start_screen(ui, area);
                        }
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
        self.marks.finish();
        self.recent.finish(std::time::Duration::from_secs(2));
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
        self.poll_opening();
        self.reach.receive();
        self.video.update();
        let comparing = self.compare.is_some();
        self.check_compare(&ctx);
        self.update_drawn(&ctx);
        self.update_theme(&ctx);

        self.intercept_close(&ctx);
        if self.close_after_jobs && !self.jobs_running() && !self.marks.busy() {
            self.close_after_jobs = false;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        let fullscreen = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
        if !fullscreen {
            self.fullscreen_left = false;
        }
        let in_transition = crate::platform::sync_menu_bar(fullscreen);
        if in_transition && ctx.input(|i| i.focused) {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        self.keep_window_level(&ctx, fullscreen || in_transition);
        if crate::platform::take_always_on_top_request() {
            self.toggle_always_on_top(&ctx);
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
        if crate::platform::take_file_menu_opened() {
            self.ask_places(&ctx);
        }
        if let Some(command) = crate::platform::take_file_menu_command() {
            self.run_menu_command(command, &ctx);
        }
        if self.grid.is_some()
            || self.compare.is_some()
            || self.editing()
            || self.slideshow.is_some()
        {
            self.end_folder_drag();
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
        if self.compare.is_some() {
            let painted = self.compare_frame(ui, &ctx, area);
            let painter = ui.painter().with_clip_rect(area);
            if fullscreen && self.filter() != crate::folder::Filter::All {
                info_bar::paint_filter_sign(&painter, area);
            }
            self.finish_frame(&ctx, &painter, area, painted);
            self.settle_compare_change(&ctx, comparing);
            return;
        }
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
            fit_limit: 1.0,
        });
        self.keep_image_in_view(frame);
        if self.left_compare
            && !self.editing()
            && let Some(frame) = frame
        {
            // The side was half as wide: a zoomed view is pulled inside the whole area.
            self.left_compare = false;
            self.view.keep_inside(&frame);
            self.reset_playback(ctx.input(|i| i.time));
        }
        let picture = frame.filter(|_| !self.editing() && !media && self.slideshow.is_none());
        self.keep_zoom.place(picture, &mut self.view);
        let keyboard = self.keyboard_free(&ctx);
        let in_editor = self.editing();
        let view = match self.edit.editor.as_mut() {
            Some(e) if editing => &mut e.view,
            _ => &mut self.view,
        };
        let before = *view;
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
        if *view != before
            && let Some(picture) = picture
        {
            self.keep_zoom.user_changed(&self.view, picture);
        }
        for action in actions {
            self.run(action, &ctx);
        }
        if editing {
            self.editor_input(&ctx, &response, frame, area);
        } else if response.double_clicked() && !media && self.drawn.is_some() {
            self.enter_editor();
        }
        let menu = self.menu_state(media, self.visible_frame().is_some());
        #[cfg(feature = "dev-tools")]
        {
            if self.dev.menu_demo {
                self.demo_context_menu(&ctx, &menu);
            }
            self.demo_places_menu(&ctx);
        }
        if !self.editing() && self.slideshow.is_none() {
            self.context_menu(&ctx, &response, &menu);
        }
        #[cfg(feature = "dev-tools")]
        self.dev_pump(&ctx);
        self.request_full_resolution_if_needed(&ctx, frame);
        self.request_frames_if_needed();
        self.animate(&ctx);

        let painter = ui.painter().with_clip_rect(area);
        let painter = &painter;
        let painted = self.paint_viewer(ui, painter, area, frame, editing, media);

        let zoom = frame.map(|f| self.view.percent(&f));
        let paused = media && self.video.player().is_some_and(|p| p.props.paused);
        let info = self.info(zoom);
        let animation_bar = self.animation_bar();
        let held = animation_bar.is_some_and(|b| b.scrubbing)
            || self.info_bar.dragging()
            || egui::Popup::is_id_open(&ctx, crate::viewer::playback_bar::speed_popup_id());
        let alpha = self
            .info_bar
            .visibility(&ctx, self.dev.screenshot.is_some() || paused || held);
        if info.is_none() {
            self.end_folder_drag();
        }
        let folder = self.folder.as_ref();
        let name_of = |i: usize| {
            folder
                .and_then(|f| f.get(i))
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default()
        };
        let clicked = info.and_then(|info| {
            self.info_bar.show(
                ui,
                painter,
                area,
                &info,
                alpha,
                self.theme.palette.accent_text,
                &name_of,
            )
        });
        // The slider was taken away mid-drag (too few pictures, no room).
        if self.info_bar.slider_rect().is_none() {
            self.end_folder_drag();
        }
        match clicked {
            Some(info_bar::Clicked::Edit) => self.run(Action::ToggleEdit, &ctx),
            Some(info_bar::Clicked::KeepZoomOff) => self.run(Action::ToggleKeepZoom, &ctx),
            Some(info_bar::Clicked::FilterOff) => {
                self.run(Action::Filter(crate::folder::Filter::All), &ctx)
            }
            Some(info_bar::Clicked::Jump(target)) => self.slide_to(target, false, &ctx),
            Some(info_bar::Clicked::Release(target)) => self.slide_to(target, true, &ctx),
            None => {}
        }
        // In full screen there is no title to name the filter: a small sign stays.
        if fullscreen
            && self.filter() != crate::folder::Filter::All
            && self.wanted.is_some()
            && self.slideshow.is_none()
        {
            info_bar::paint_filter_sign(painter, area);
        }
        if media {
            self.show_video_controls(ui, area, alpha);
        } else if let Some(props) = animation_bar {
            self.show_animation_controls(ui, area, &props, alpha);
        }

        self.slideshow_overlay(&ctx, painter, area);
        self.finish_frame(&ctx, painter, area, painted);
        self.settle_compare_change(&ctx, comparing);
    }
}

impl RustViewApp {
    /// False while a window or a text field has the keyboard.
    fn keyboard_free(&self, ctx: &egui::Context) -> bool {
        !self.settings_open
            && !self.help_open
            && !self.about_open
            && !self.files.dialog_open()
            && !self.edit.dialog_open()
            && !ctx.egui_wants_keyboard_input()
            && self.bench.is_none()
    }

    /// What the context menu needs to know.
    fn menu_state(&self, is_media: bool, is_animation: bool) -> crate::ui::context_menu::MenuState {
        crate::ui::context_menu::MenuState {
            is_animation,
            has_file: self.wanted.is_some(),
            is_media,
            keep_zoom: self.keep_zoom.is_on(),
            comparing: self.compare.is_some(),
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
            filter: self.filter(),
            can_trash_rejected: self.can_trash_rejected(),
            always_on_top: self.always_on_top,
            markable: self.wanted.as_deref().is_some_and(crate::marks::markable),
            mark: self.wanted.as_deref().and_then(|p| self.marks.mark_of(p)),
        }
    }

    /// Entering or leaving the comparison happens in the middle of a pass: run it again,
    /// so that no half-switched picture is shown.
    fn settle_compare_change(&self, ctx: &egui::Context, comparing: bool) {
        if comparing != self.compare.is_some() {
            ctx.request_discard("comparison entered or left");
            ctx.request_repaint();
        }
    }

    /// What every pass of the viewer ends with: the windows, the title, the developer runs.
    fn finish_frame(
        &mut self,
        ctx: &egui::Context,
        painter: &egui::Painter,
        area: egui::Rect,
        painted: Option<PathBuf>,
    ) {
        self.settings_ui(ctx);
        self.files_ui(ctx);
        self.edit_ui(ctx);

        for path in std::mem::take(&mut self.to_warm) {
            if let Some(Entry::Image(img)) = self.cache.get_mut(&path) {
                img.warm_up(painter, area);
            }
        }

        self.save_draw_settings(ctx);
        self.update_title(ctx);
        self.slideshow_step(ctx, painted.as_ref());
        self.run_pending_print();
        self.opening_message(ctx);
        self.sync_file_menu();
        // The recent list waits for the first picture: nothing of it is on the way there.
        if painted.is_some() || self.wanted.is_none() {
            self.recent.start();
        }
        #[cfg(feature = "dev-tools")]
        self.screenshot_step(
            ctx,
            painted.is_some() || (self.wanted.is_none() && self.opening.is_none()),
        );
        if self.bench.is_some() {
            self.bench_step(ctx, painted);
        }
    }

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

    /// After the tool panel moved, the area of the image is another: a zoomed image is
    /// pulled back so that its edges do not stay inside the new area.
    fn keep_image_in_view(&mut self, frame: Option<Frame>) {
        if !self.edit.panel_moved {
            return;
        }
        if let (Some(frame), Some(editor)) = (frame, self.edit.editor.as_mut())
            && editor.ready()
        {
            editor.view.keep_inside(&frame);
            self.edit.panel_moved = false;
        }
    }

    /// The editor's tool panel, on the left or across the top (the setting).
    fn edit_panel_ui(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        // Before the panel is drawn: its popups close themselves on Esc while they show.
        self.edit.popup_at_frame_start = egui::Popup::is_any_open(ctx);
        let position = self.settings.edit_panel_position;
        if self.edit.drawn_position.replace(position) != Some(position) {
            self.edit.panel_moved = true;
        }
        let lossless = self.settings.lossless_crop;
        match position {
            PanelPosition::Left => self.left_panel_ui(ui, ctx),
            PanelPosition::Top => self.top_panel_ui(ui, ctx),
        }
        // Either layout has the "lossless crop" switch.
        if lossless != self.settings.lossless_crop {
            self.settings.save();
        }
    }

    /// The panel across the top. The left panel's width and collapsed state stay as they are.
    fn top_panel_ui(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        use crate::editor::toolbar::{self, TOP_HEIGHT, TOP_MARGIN};
        let palette = self.theme.palette;
        let Some(editor) = self.edit.editor.as_mut() else {
            return;
        };
        let frame = egui::Frame::new()
            .fill(palette.panel)
            .inner_margin(TOP_MARGIN);
        let lossless = &mut self.settings.lossless_crop;
        let draw = &mut self.settings.draw;
        let effects = &mut self.settings.effects;
        let commands = egui::Panel::top("edit_top")
            .resizable(false)
            .exact_size(TOP_HEIGHT)
            .frame(frame)
            .show(ui, |ui| {
                toolbar::show_top(ui, editor, lossless, draw, effects, &palette)
            })
            .inner;
        for command in commands {
            self.edit_command(command, ctx);
        }
    }

    /// The panel on the left. Narrow windows start with the collapsed strip.
    fn left_panel_ui(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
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

    /// Left button on the image: the selection (crop, pixelate, blur) or a drawing tool;
    /// also the drawing preview and the text box.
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
                    None,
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
                    Some(area),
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
                        Tool::Paint(_) => Some(self.settings.draw.region_shape),
                        _ => None,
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
