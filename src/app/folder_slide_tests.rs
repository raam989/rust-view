//! The folder slider in the running app: whole frames of the viewer, with mouse events.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use eframe::App as _;
use eframe::egui::{self, Event, Key, Modifiers, PointerButton, Pos2, Rect, Vec2, pos2};

use super::{DevOptions, RustViewApp};
use crate::files::purge::Bin;
use crate::folder::Filter;
use crate::loader::Loader;
use crate::marks::Mark;
use crate::video::Video;
use crate::viewer::input::Action;

const SCREEN: Vec2 = Vec2::new(900.0, 600.0);

pub(super) struct Harness {
    pub app: RustViewApp,
    pub ctx: egui::Context,
    frame: eframe::Frame,
    pub dir: PathBuf,
    time: f64,
}

pub(super) fn name(i: usize) -> String {
    format!("img{i:02}.png")
}

impl Harness {
    pub fn new(test: &str, count: usize) -> Self {
        Self::with(test, count, |_| {})
    }

    /// `count` small pictures, the first one shown; `more` adds files before the start.
    pub fn with(test: &str, count: usize, more: impl FnOnce(&std::path::Path)) -> Self {
        let dir = std::env::temp_dir().join(format!("rv-slider-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        for i in 0..count {
            image::RgbaImage::new(64, 48)
                .save(dir.join(name(i)))
                .unwrap();
        }
        more(&dir);
        let mut harness = Self::app_in(dir.clone(), dir.join(name(0)));
        harness.app.loader.request(dir.join(name(0)));
        harness.wait(|app| app.folder.is_some() && app.drawn.is_some());
        harness.wake_bar();
        harness
    }

    /// The app started on `wanted`, its own files in a folder of `test`.
    pub fn starting_with(test: &str, wanted: PathBuf) -> Self {
        let dir = std::env::temp_dir().join(format!("rv-{test}-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        Self::app_in(dir, wanted)
    }

    fn app_in(dir: PathBuf, wanted: PathBuf) -> Self {
        let ctx = egui::Context::default();
        // A developer run: the settings file is only read, never written.
        let dev = DevOptions {
            actions: vec!["test".into()],
            ..Default::default()
        };
        let mut app = RustViewApp::new(
            &eframe::CreationContext::_new_kittest(ctx.clone()),
            Loader::new(None),
            Video::default(),
            Some(wanted),
            None,
            dev,
        );
        app.dev.actions.clear();
        app.files.bin = Bin::Folder(dir.join("bin"));
        app.thumbs = crate::grid::Pool::in_dir(dir.join(".thumbs"), 50);
        app.frames = 1;
        Self {
            app,
            ctx,
            frame: eframe::Frame::_new_kittest(),
            dir,
            time: 100.0,
        }
    }

    pub fn path(&self, i: usize) -> PathBuf {
        self.dir.join(name(i))
    }

    pub fn pass(&mut self, events: Vec<Event>) {
        self.pass_with(events, |_, _| {});
    }

    /// A frame with `first` run before the app draws.
    pub fn pass_with(
        &mut self,
        events: Vec<Event>,
        first: impl Fn(&mut RustViewApp, &egui::Context),
    ) {
        self.time += 0.05;
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, SCREEN)),
            time: Some(self.time),
            events,
            ..Default::default()
        };
        let (app, frame) = (&mut self.app, &mut self.frame);
        let mut output = self.ctx.run_ui(input, |ui| {
            first(app, ui.ctx());
            app.ui(ui, frame);
        });
        output.textures_delta.clear();
    }

    pub fn wait(&mut self, done: impl Fn(&RustViewApp) -> bool) {
        let start = Instant::now();
        while !done(&self.app) {
            assert!(start.elapsed() < Duration::from_secs(10), "waited in vain");
            std::thread::sleep(Duration::from_millis(5));
            self.pass(Vec::new());
        }
    }

    /// Passes for a while, so that whatever was asked for arrives.
    pub fn idle(&mut self) {
        for _ in 0..30 {
            std::thread::sleep(Duration::from_millis(5));
            self.pass(Vec::new());
        }
    }

    /// Moves the mouse over the picture: the bar comes up.
    pub fn wake_bar(&mut self) {
        self.pass(vec![Event::PointerMoved(pos2(440.0, 200.0))]);
        self.pass(vec![Event::PointerMoved(pos2(450.0, 200.0))]);
    }

    fn slider(&self) -> Rect {
        self.app.info_bar.slider_rect().expect("a slider")
    }

    /// The point of the slider at `fraction` of its length.
    fn on_slider(&self, fraction: f32) -> Pos2 {
        let rect = self.slider();
        pos2(rect.left() + rect.width() * fraction, rect.center().y)
    }

    fn press(&mut self, at: Pos2) {
        // Seen there first, as a real mouse is.
        self.pass(vec![Event::PointerMoved(at)]);
        self.pass(vec![button(at, true)]);
    }

    fn move_to(&mut self, at: Pos2) {
        self.pass(vec![Event::PointerMoved(at)]);
    }

    fn release(&mut self, at: Pos2) {
        self.pass(vec![button(at, false)]);
        self.pass(Vec::new());
    }

    fn click_slider(&mut self, fraction: f32) {
        let at = self.on_slider(fraction);
        self.press(at);
        self.release(at);
        self.wait(|app| app.drawn == app.wanted);
    }

    pub fn run(&mut self, action: Action) {
        let ctx = self.ctx.clone();
        self.app.run(action, &ctx);
    }

    pub fn shown(&self) -> Option<PathBuf> {
        self.app.wanted.clone()
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn button(pos: Pos2, pressed: bool) -> Event {
    Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    }
}

#[test]
fn a_click_jumps_and_the_keyboard_stays_with_the_viewer() {
    let mut h = Harness::new("click", 20);
    h.click_slider(1.0);
    assert_eq!(h.shown(), Some(h.path(19)));
    assert_eq!((h.app.index, h.app.direction), (Some(19), 1));
    h.click_slider(0.0);
    assert_eq!(h.shown(), Some(h.path(0)));
    assert_eq!(h.app.direction, -1);
    assert!(!h.app.info_bar.dragging());
    assert!(!h.app.editing());
    assert_eq!(h.ctx.memory(|m| m.focused()), None);
    let key = |pressed| Event::Key {
        key: Key::ArrowRight,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers: Modifiers::NONE,
    };
    h.pass(vec![key(true), key(false)]);
    assert_eq!(h.shown(), Some(h.path(1)));
}

#[test]
fn neighbours_are_prefetched_only_after_release() {
    let mut h = Harness::new("drag", 30);
    let start = h.on_slider(0.0);
    let middle = h.on_slider(0.5);
    h.press(start);
    assert!(h.app.info_bar.dragging());
    h.move_to(middle);
    h.wait(|app| app.drawn == app.wanted && app.index.is_some_and(|i| i > 5));
    let at = h.app.index.unwrap();
    h.idle();
    for i in [at + 1, at + 2, at - 1] {
        assert!(!h.app.cache.contains(&h.path(i)), "{i} of {at}");
    }
    h.release(middle);
    assert!(!h.app.info_bar.dragging());
    let next = h.path(at + 1);
    h.wait(|app| app.cache.contains(&next));
}

#[test]
fn a_drag_over_the_slider_leaves_the_picture_alone_and_the_other_way_round() {
    let mut h = Harness::new("pan", 3);
    h.pass(vec![Event::PointerMoved(pos2(450.0, 200.0))]);
    h.pass(vec![Event::Zoom(40.0)]);
    assert!(!h.app.view.fit);
    h.wake_bar();
    let view = h.app.view;
    // Within the first picture's part of the slider: no jump, so no reset either.
    let (from, to) = (h.on_slider(0.0), h.on_slider(0.1));
    h.press(from);
    h.move_to(to);
    h.release(to);
    assert_eq!((h.app.view, h.shown()), (view, Some(h.path(0))));
    // From the picture across the slider: the slider does not take it.
    let over = h.on_slider(1.0);
    h.press(pos2(450.0, 200.0));
    h.move_to(over);
    assert!(!h.app.info_bar.dragging());
    h.release(over);
    assert_eq!(h.shown(), Some(h.path(0)));
}

#[test]
fn a_faded_bar_takes_no_click() {
    let mut h = Harness::new("faded", 5);
    let end = h.on_slider(1.0);
    h.time += 10.0;
    h.pass(Vec::new());
    h.time += 1.0;
    h.pass(Vec::new());
    assert!(h.app.info_bar.slider_rect().is_none());
    // Press and release in one go, before the bar is back.
    h.pass(vec![button(end, true), button(end, false)]);
    h.idle();
    assert_eq!(h.shown(), Some(h.path(0)));
}

#[test]
fn a_jump_under_a_filter_pages_like_the_keys() {
    let mut h = Harness::new("filter", 8);
    h.wait(|app| app.marks.all_known(app.folder.as_ref().unwrap()));
    let favourites = vec![h.path(0), h.path(3), h.path(6)];
    assert!(h.app.set_marks(favourites, Some(Mark::Favourite)));
    h.wait(|app| !app.marks.busy());
    h.run(Action::Filter(Filter::Favourites));
    // The shown one loses its mark: it stays until paged away from.
    h.run(Action::Mark(Mark::Favourite));
    h.wait(|app| !app.marks.busy());
    assert_eq!(h.app.folder.as_ref().unwrap().len(), 3);
    h.wake_bar();
    h.click_slider(1.0);
    assert_eq!(h.shown(), Some(h.path(6)));
    assert_eq!(h.app.folder.as_ref().unwrap().len(), 2);
    assert_eq!(h.app.index, Some(1));
    h.click_slider(0.0);
    assert_eq!(h.shown(), Some(h.path(3)));
}

#[test]
fn a_folder_that_shrinks_under_the_drag() {
    let mut h = Harness::new("shrink", 20);
    let end = h.on_slider(1.0);
    h.press(end);
    h.wait(|app| app.drawn == app.wanted && app.index == Some(19));
    for i in 5..20 {
        std::fs::remove_file(h.path(i)).unwrap();
    }
    h.app.rescan();
    h.wait(|app| app.folder.as_ref().is_some_and(|f| f.len() == 5) && app.drawn == app.wanted);
    assert!(h.app.info_bar.dragging());
    h.move_to(h.on_slider(0.999));
    h.wait(|app| app.drawn == app.wanted && app.index == Some(4));
    // Down to one picture: the slider goes, and the drag with it.
    for i in 1..5 {
        std::fs::remove_file(h.path(i)).unwrap();
    }
    h.app.rescan();
    h.wait(|app| app.folder.as_ref().is_some_and(|f| f.len() == 1));
    h.pass(Vec::new());
    assert!(!h.app.info_bar.dragging());
    assert!(h.app.info_bar.slider_rect().is_none());
}

#[test]
fn the_slider_works_under_an_animation_bar() {
    let mut h = Harness::with("anim", 3, |dir| {
        let file = std::fs::File::create(dir.join("z.gif")).unwrap();
        let mut gif = image::codecs::gif::GifEncoder::new(file);
        for shade in [0, 128] {
            let pixels = image::RgbaImage::from_pixel(64, 48, image::Rgba([shade, 0, 0, 255]));
            gif.encode_frame(image::Frame::new(pixels)).unwrap();
        }
    });
    h.click_slider(1.0);
    assert_eq!(h.app.index, Some(3));
    h.wait(|app| app.info_bar.slider_rect().is_some());
    let gif = h.shown();
    h.wait(|app| {
        matches!(app.cache.peek(app.wanted.as_ref().unwrap()),
            Some(crate::cache::Entry::Image(i)) if i.animation.is_some())
    });
    h.wake_bar();
    // The play button of the animation's bar, just above the slider's bar.
    let play = pos2(26.0, SCREEN.y - crate::viewer::info_bar::HEIGHT - 20.0);
    h.press(play);
    h.release(play);
    assert_eq!(h.shown(), gif);
    h.wake_bar();
    h.click_slider(0.0);
    assert_eq!(h.shown(), Some(h.path(0)));
}

#[test]
fn there_is_no_slider_for_one_picture_or_while_comparing() {
    let h = Harness::new("one", 1);
    assert!(h.app.info_bar.slider_rect().is_none());
    let mut h = Harness::new("compare", 4);
    assert!(h.app.info_bar.slider_rect().is_some());
    let start = h.on_slider(0.0);
    h.press(start);
    h.run(Action::ToggleCompare);
    h.pass(Vec::new());
    assert!(!h.app.info_bar.dragging());
    assert!(h.app.info_bar.slider_rect().is_none());
}

#[test]
fn a_video_waits_for_the_release() {
    let mut h = Harness::with("video", 3, |dir| {
        std::fs::write(dir.join("zz.mp4"), b"no video").unwrap();
    });
    h.press(h.on_slider(0.0));
    h.pass(vec![Event::PointerMoved(h.on_slider(1.0))]);
    h.idle();
    assert_eq!(h.app.wanted, Some(h.path(0)));
    h.pass(vec![Event::PointerMoved(h.on_slider(0.66))]);
    h.idle();
    assert_eq!(h.app.wanted, Some(h.path(2)));
}

#[test]
fn the_slider_stays_where_it_is_from_picture_to_picture() {
    let mut h = Harness::with("still", 12, |_| {});
    h.app.run(Action::Last, &h.ctx.clone());
    h.idle();
    h.wake_bar();
    let rect = h.slider();
    h.app.run(Action::First, &h.ctx.clone());
    h.idle();
    h.wake_bar();
    assert_eq!(h.slider(), rect);
}

#[test]
fn only_the_left_button_moves_the_slider() {
    let mut h = Harness::new("right", 5);
    let at = h.on_slider(1.0);
    h.pass(vec![Event::PointerMoved(at)]);
    for pressed in [true, false] {
        h.pass(vec![Event::PointerButton {
            pos: at,
            button: PointerButton::Secondary,
            pressed,
            modifiers: Modifiers::NONE,
        }]);
    }
    h.idle();
    assert_eq!(h.shown(), Some(h.path(0)));
    assert!(!h.app.info_bar.dragging());
}

#[test]
fn an_animation_left_while_its_frames_decode_plays_when_it_is_shown_again() {
    let mut h = Harness::with("gif-left", 8, |dir| {
        let file = std::fs::File::create(dir.join("z.gif")).unwrap();
        let mut gif = image::codecs::gif::GifEncoder::new(file);
        for shade in [0, 120, 240] {
            let pixel = image::Rgba([shade, 0, 0, 255]);
            let frame = image::Frame::new(image::RgbaImage::from_pixel(32, 32, pixel));
            gif.encode_frame(frame).unwrap();
        }
    });
    let gif = h.dir.join("z.gif");
    let image = |app: &RustViewApp, path: &std::path::Path| match app.cache.peek(path) {
        Some(crate::cache::Entry::Image(i)) => Some((i.frames_requested, i.animation.is_some())),
        _ => None,
    };
    h.run(Action::Last);
    h.wait(|app| image(app, &gif).is_some_and(|(_, plays)| plays));
    h.run(Action::First);
    for _ in 0..3 {
        h.run(Action::Next);
    }
    h.wait(|app| app.drawn == app.wanted);
    // As if the frames were still being decoded: they arrive while it is far away.
    let Some(crate::cache::Entry::Image(shown)) = h.app.cache.get_mut(&gif) else {
        panic!("not in the cache");
    };
    shown.animation = None;
    h.app.loader.request_frames(gif.clone(), 1 << 20);
    h.idle();
    h.run(Action::Last);
    h.wait(|app| image(app, &gif).is_some_and(|(_, plays)| plays));
}

#[test]
fn the_picture_the_app_started_with_is_decoded_again_when_it_changes() {
    let mut h = Harness::new("start-changed", 2);
    let first = h.path(0);
    image::RgbaImage::new(100, 80).save(&first).unwrap();
    // As the folder watch would ask for it.
    h.app.files.rescan_at = Some(Instant::now());
    h.wait(|app| match app.cache.peek(&first) {
        Some(crate::cache::Entry::Image(i)) => i.display_size == [100, 80],
        _ => false,
    });
}
