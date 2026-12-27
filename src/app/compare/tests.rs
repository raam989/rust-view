use std::time::{Duration, Instant};

use eframe::egui::{Event, Key, Modifiers, PointerButton, pos2, vec2};

use super::*;
use crate::app::dev_options::DevOptions;
use crate::files::purge::Bin;
use crate::loader::Loader;
use crate::video::Video;

#[test]
fn stepping_skips_what_is_not_usable() {
    let usable = |i: usize| i != 1 && i != 2;
    assert_eq!(step_to(5, 0, 1, false, usable), Some(3));
    assert_eq!(step_to(5, 3, -1, false, usable), Some(0));
    assert_eq!(step_to(5, 4, 1, false, usable), None);
    assert_eq!(step_to(5, 4, 1, true, usable), Some(0));
    assert_eq!(step_to(5, 0, -1, true, usable), Some(4));
    // Two files, one of them on the other side: nowhere to go.
    assert_eq!(step_to(2, 0, 1, true, |i| i != 1), None);
    assert_eq!(step_to(0, 0, 1, true, |_| true), None);
    assert_eq!(first_from_end(5, true, |i| i != 0), Some(1));
    assert_eq!(first_from_end(5, false, |i| i != 4), Some(3));
    assert_eq!(first_from_end(2, true, |_| false), None);
}

#[test]
fn videos_and_programs_are_not_compared() {
    for name in ["a.mp4", "a.mp3", "a.exe", "a.dll"] {
        assert!(!comparable(Path::new(name)), "{name}");
    }
    assert!(comparable(Path::new("a.png")));
}

#[test]
fn the_sides_fill_the_area_with_a_gap() {
    let area = Rect::from_min_size(pos2(10.0, 0.0), vec2(804.0, 600.0));
    let [left, right] = split(area);
    assert_eq!((left.width(), right.width()), (400.0, 400.0));
    assert_eq!((left.left(), right.right()), (10.0, 814.0));
    assert_eq!(side_at(area, pos2(400.0, 10.0)), Side::Left);
    assert_eq!(side_at(area, pos2(420.0, 10.0)), Side::Right);
}

#[test]
fn a_long_name_is_cut_in_the_middle() {
    let width = |s: &str| s.chars().count() as f32;
    assert_eq!(elide_middle("short.jpg", 20.0, width), "short.jpg");
    assert_eq!(
        elide_middle("a_very_long_name.jpg", 9.0, width),
        "a_ve….jpg"
    );
    assert_eq!(elide_middle("abc", 0.0, width), "…");
}

#[test]
fn the_leader_swaps_the_link_only_when_it_changes() {
    let link = Link::capture(
        &View::default(),
        &test_frame(),
        &View::at(vec2(0.7, 0.5), 2.0, &test_frame()),
        &test_frame(),
    );
    assert_ne!(link, Link::default());
    let mut lead = Lead {
        side: Side::Left,
        link: Some(link),
    };
    lead.hand_to(Side::Left);
    assert_eq!(lead.link, Some(link));
    lead.hand_to(Side::Right);
    assert_eq!((lead.side, lead.link), (Side::Right, Some(link.swapped())));
    let mut apart = Lead {
        side: Side::Left,
        link: None,
    };
    apart.hand_to(Side::Right);
    assert_eq!((apart.side, apart.link), (Side::Right, None));
}

fn test_frame() -> Frame {
    Frame {
        area: Rect::from_min_size(Pos2::ZERO, vec2(400.0, 600.0)),
        image: vec2(1200.0, 900.0),
        pixels_per_point: 2.0,
        enlarge: false,
        fit_limit: 1.0,
    }
}

#[test]
fn actions_are_decided_for_the_comparison() {
    use InCompare::{Ignore, Leave, Stay};
    for (action, expected) in [
        (Action::Next, Stay),
        (Action::Escape, Stay),
        (Action::Mark(Mark::Favourite), Stay),
        (Action::Turn(crate::decode::Orientation::Rotate90), Stay),
        (Action::CopyPath, Stay),
        (Action::ToggleInfo, Stay),
        (Action::ToggleEdit, Leave),
        (Action::ToggleGrid, Leave),
        (Action::Slideshow, Leave),
        (Action::Batch, Leave),
        (Action::OpenFile, Leave),
        (Action::OpenFolder, Leave),
        (Action::Print, Leave),
        (Action::Trash, Stay),
        (Action::Rename, Stay),
        (Action::CopyToFolder, Stay),
        (Action::MoveToFolder, Stay),
        (Action::Undo, Stay),
        (Action::Filter(crate::folder::Filter::All), Stay),
        (Action::ExifDate, Leave),
        (Action::Iptc, Leave),
        (Action::AutoRotate, Leave),
        (Action::TrashRejected, Leave),
        (Action::Save, Leave),
        (Action::ToggleKeepZoom, Ignore),
        (Action::TogglePause, Ignore),
    ] {
        assert_eq!(in_compare(action), expected, "{action:?}");
    }
}

/// An app without a window over PNG files of different sizes, the first one shown.
struct Harness {
    app: RustViewApp,
    ctx: egui::Context,
    dir: PathBuf,
    time: f64,
}

const AREA: Vec2 = Vec2::new(804.0, 600.0);

impl Harness {
    fn new(test: &str, files: &[(&str, u32, u32)]) -> Self {
        let dir = std::env::temp_dir().join(format!("rv-compare-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for &(name, w, h) in files {
            if w == 0 {
                std::fs::write(dir.join(name), b"\x89PNG\r\n\x1a\nbroken").unwrap();
            } else {
                image::RgbaImage::new(w, h).save(dir.join(name)).unwrap();
            }
        }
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
            Some(dir.join(files[0].0)),
            None,
            dev,
        );
        app.dev.actions.clear();
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        app.files.bin = Bin::Folder(dir.join("bin"));
        app.thumbs = crate::grid::Pool::in_dir(dir.join(".thumbs"), 50);
        app.settings.wrap = false;
        app.settings.cache_mb = 512;
        app.settings.info_panel = false;
        app.settings.wheel_pages = false;
        app.settings.mark_advance = false;
        let mut harness = Self {
            app,
            ctx,
            dir,
            time: 100.0,
        };
        // As `main` does for the file it was started with.
        harness.app.loader.request(harness.path(files[0].0));
        harness.settle();
        harness
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    /// One pass as the app runs it, with `events`.
    fn pass(&mut self, events: Vec<Event>) {
        self.time += 0.05;
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, AREA)),
            time: Some(self.time),
            events,
            ..Default::default()
        };
        let app = &mut self.app;
        let mut output = self.ctx.run_ui(input, |ui| {
            let ctx = ui.ctx().clone();
            app.receive_folder();
            app.receive_decoded(&ctx);
            app.check_compare(&ctx);
            app.update_drawn(&ctx);
            if app.compare.is_some() {
                app.compare_frame(ui, &ctx, ui.max_rect());
            }
            app.files_ui(&ctx);
        });
        output.textures_delta.clear();
    }

    /// Passes until the wanted picture (and the other one) is on screen.
    fn settle(&mut self) {
        let start = Instant::now();
        loop {
            self.pass(Vec::new());
            let app = &self.app;
            let other_ready = app.companion().is_none_or(|p| app.cache.contains(p));
            if app.folder.is_some() && app.index.is_some() && app.drawn == app.wanted && other_ready
            {
                break;
            }
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "not settled: folder {} index {:?} wanted {:?} drawn {:?}",
                app.folder.is_some(),
                app.index,
                app.wanted,
                app.drawn
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        self.pass(Vec::new());
    }

    /// Passes until `done`, at most ten seconds.
    fn wait(&mut self, done: impl Fn(&RustViewApp) -> bool) {
        let start = Instant::now();
        while !done(&self.app) {
            assert!(start.elapsed() < Duration::from_secs(10), "waited in vain");
            std::thread::sleep(Duration::from_millis(5));
            self.pass(Vec::new());
        }
    }

    /// Lists the folder again, as after an outside change.
    fn rescan(&mut self) {
        self.app.rescan();
        self.wait(|app| app.folder_rx.is_none());
        self.pass(Vec::new());
    }

    fn run(&mut self, action: Action) {
        let ctx = self.ctx.clone();
        self.app.run(action, &ctx);
    }

    /// The pictures on the left and right, and their rectangles.
    fn shown(&self) -> ([PathBuf; 2], [Rect; 2]) {
        let compare = self.app.compare.as_ref().expect("comparing");
        let wanted = self.app.wanted.clone().unwrap();
        let mut paths = [compare.other.clone(), wanted];
        let mut views = [compare.other_view, self.app.view];
        if compare.active == Side::Left {
            paths.reverse();
            views.reverse();
        }
        let rects = [0, 1].map(|i| views[i].image_rect(&compare.frames[i].unwrap()));
        (paths, rects)
    }

    fn key(&mut self, key: Key) {
        let event = |pressed| Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        self.pass(vec![event(true), event(false)]);
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn near(a: [Rect; 2], b: [Rect; 2]) {
    for (a, b) in a.iter().zip(b) {
        assert!(
            (a.min - b.min).length() < 0.05 && (a.max - b.max).length() < 0.05,
            "{a:?} != {b:?}"
        );
    }
}

const FILES: [(&str, u32, u32); 4] = [
    ("a.png", 1600, 1200),
    ("b.png", 800, 600),
    ("c.png", 1200, 1600),
    ("d.png", 1600, 1200),
];

#[test]
fn entering_puts_the_shown_picture_left_and_the_next_one_right() {
    let mut h = Harness::new("enter", &FILES);
    let [a, b] = [h.path("a.png"), h.path("b.png")];
    h.run(Action::ToggleCompare);
    h.settle();
    let (paths, rects) = h.shown();
    assert_eq!(paths, [a.clone(), b.clone()]);
    assert_eq!(h.app.index, Some(1));
    assert_eq!(h.app.loader.pair_paths(), Some([a.clone(), b.clone()]));
    // The half size version is drawn as large as the large one.
    assert!((rects[0].width() - rects[1].width()).abs() < 0.05);
    // Leaving: the active picture alone, the pair gone.
    h.run(Action::ToggleCompare);
    assert!(h.app.compare.is_none());
    assert_eq!(h.app.loader.pair_paths(), None);
    assert_eq!(h.app.wanted, Some(b));
    assert_eq!(h.app.companion(), None);
    assert_eq!(h.app.side_limit(), None);
}

#[test]
fn at_the_last_picture_the_previous_one_is_taken() {
    let mut h = Harness::new("last", &FILES);
    h.run(Action::Last);
    h.settle();
    h.run(Action::ToggleCompare);
    h.settle();
    assert_eq!(h.shown().0, [h.path("d.png"), h.path("c.png")]);
}

#[test]
fn switching_sides_moves_nothing_and_marks_follow() {
    let mut h = Harness::new("switch", &FILES);
    h.run(Action::ToggleCompare);
    h.settle();
    // Zoom at a point of the right (active) side.
    let at = pos2(600.0, 200.0);
    h.pass(vec![Event::PointerMoved(at)]);
    h.pass(vec![Event::Zoom(4.0)]);
    h.settle();
    let before = h.shown();
    assert!(before.1[0].width() > 400.0 && before.1[1].width() > 400.0);
    h.key(Key::Tab);
    h.settle();
    let after = h.shown();
    assert_eq!(after.0, before.0);
    near(after.1, before.1);
    assert_eq!(h.app.wanted, Some(h.path("a.png")));
    assert_eq!(h.app.index, Some(0));
    assert_eq!(h.ctx.memory(|m| m.focused()), None);
    h.run(Action::Mark(Mark::Favourite));
    assert_eq!(h.app.marks.mark_of(&h.path("a.png")), Some(Mark::Favourite));
    assert_eq!(h.app.marks.mark_of(&h.path("b.png")), None);
}

#[test]
fn a_click_on_the_other_side_switches_and_wheel_zoom_takes_the_lead() {
    let mut h = Harness::new("click", &FILES);
    h.run(Action::ToggleCompare);
    h.settle();
    let at = pos2(150.0, 250.0);
    let button = |pressed| Event::PointerButton {
        pos: at,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    // Zoom over the standing side: it leads, the active one follows.
    h.pass(vec![Event::PointerMoved(at)]);
    h.pass(vec![Event::Zoom(3.0)]);
    let lead = h.app.compare.as_ref().unwrap().lead;
    assert_eq!(lead.side, Side::Left);
    assert!(!h.app.view.fit);
    let before = h.shown();
    h.pass(vec![button(true)]);
    h.pass(vec![button(false)]);
    h.settle();
    assert_eq!(h.app.wanted, Some(h.path("a.png")));
    near(h.shown().1, before.1);
}

#[test]
fn paging_keeps_the_standing_side_and_skips_its_picture() {
    let mut h = Harness::new("page", &FILES);
    h.run(Action::ToggleCompare);
    h.settle();
    h.pass(vec![Event::PointerMoved(pos2(600.0, 200.0))]);
    h.pass(vec![Event::Zoom(4.0)]);
    let before = h.shown();
    h.run(Action::Next);
    h.settle();
    let after = h.shown();
    assert_eq!(after.0, [h.path("a.png"), h.path("c.png")]);
    near([after.1[0], after.1[0]], [before.1[0], before.1[0]]);
    assert!(!h.app.view.fit);
    assert_eq!(
        h.app.loader.pair_paths(),
        Some([h.path("a.png"), h.path("c.png")])
    );
    // Back over the standing picture's place: it is stepped over.
    h.run(Action::Prev);
    h.settle();
    assert_eq!(h.shown().0[1], h.path("b.png"));
    h.run(Action::Prev);
    h.settle();
    assert_eq!(h.shown().0[1], h.path("b.png"));
    h.run(Action::First);
    h.settle();
    assert_eq!(h.shown().0[1], h.path("b.png"));
    h.run(Action::Last);
    h.settle();
    assert_eq!(h.shown().0[1], h.path("d.png"));
}

#[test]
fn unlinked_paging_carries_the_view_and_relinking_keeps_the_offset() {
    let mut h = Harness::new("unlinked", &FILES);
    h.run(Action::ToggleCompare);
    h.settle();
    h.run(Action::CompareLink);
    h.pass(vec![Event::PointerMoved(pos2(600.0, 200.0))]);
    h.pass(vec![Event::Zoom(5.0)]);
    let before = h.shown();
    assert!(before.1[0].width() < 401.0, "the other side stayed fitted");
    h.run(Action::Next);
    h.settle();
    let after = h.shown();
    near([after.1[0], after.1[0]], [before.1[0], before.1[0]]);
    assert!(!h.app.view.fit);
    let kept = h.app.view;
    h.run(Action::CompareLink);
    h.pass(Vec::new());
    assert!(h.app.compare.as_ref().unwrap().lead.link.is_some());
    // The side that leads is the standing one (fitted since paging): relinking fits both.
    assert!(h.app.view.fit, "{kept:?}");
}

#[test]
fn a_broken_file_is_stepped_over() {
    let files = [
        ("a.png", 800, 600),
        ("b.png", 800, 600),
        ("c.png", 0, 0),
        ("d.png", 800, 600),
    ];
    let mut h = Harness::new("broken", &files);
    h.run(Action::ToggleCompare);
    h.settle();
    h.run(Action::Next);
    let start = Instant::now();
    while h.app.wanted != Some(h.path("d.png")) || h.app.drawn != h.app.wanted {
        h.pass(Vec::new());
        assert!(start.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(h.app.compare.is_some());
}

#[test]
fn nothing_to_compare_with_and_a_vanished_picture_end_it() {
    let mut h = Harness::new("alone", &[("a.png", 80, 60)]);
    h.run(Action::ToggleCompare);
    assert!(h.app.compare.is_none());
    let mut h = Harness::new("gone", &FILES);
    h.run(Action::ToggleCompare);
    h.settle();
    std::fs::remove_file(h.path("a.png")).unwrap();
    h.rescan();
    assert!(h.app.compare.is_none());
    assert_eq!(h.app.loader.pair_paths(), None);
}

#[test]
fn esc_closes_windows_first_then_the_comparison() {
    let mut h = Harness::new("esc", &FILES);
    h.run(Action::ToggleCompare);
    h.settle();
    h.app.settings_open = true;
    h.run(Action::Escape);
    assert!(!h.app.settings_open);
    assert!(h.app.compare.is_some());
    h.run(Action::Escape);
    assert!(h.app.compare.is_none());
}

#[test]
fn keep_zoom_and_other_views_are_handled() {
    let mut h = Harness::new("leave", &FILES);
    h.run(Action::ToggleCompare);
    h.settle();
    h.run(Action::ToggleKeepZoom);
    assert!(!h.app.keep_zoom.is_on());
    h.run(Action::ToggleInfo);
    assert!(h.app.compare.is_some());
    h.app.settings.info_panel = false;
    h.run(Action::ToggleGrid);
    assert!(h.app.compare.is_none());
}

#[test]
fn a_picture_over_the_side_limit_is_decoded_again_within_it() {
    let files = [("a.png", 1600, 1200), ("b.png", 1600, 1200)];
    let mut h = Harness::new("limit", &files);
    // Half of 16 MB holds 1.5 MP: the 1.9 MP pictures do not fit.
    h.app.settings.cache_mb = 16;
    h.run(Action::ToggleCompare);
    let max = h.app.side_limit().unwrap();
    let start = Instant::now();
    let fits = |h: &Harness, name: &str| {
        matches!(h.app.cache.peek(&h.path(name)),
            Some(Entry::Image(i)) if i.memory_bytes() <= max)
    };
    while !(fits(&h, "a.png") && fits(&h, "b.png")) {
        h.pass(Vec::new());
        assert!(start.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(5));
    }
    h.settle();
    let compare = h.app.compare.as_ref().unwrap();
    assert!(compare.asked.len() <= 2);
}

#[test]
fn a_broken_neighbour_at_entry_ends_it() {
    let mut h = Harness::new("broken-only", &[("a.png", 80, 60), ("b.png", 0, 0)]);
    h.run(Action::ToggleCompare);
    let start = Instant::now();
    while h.app.compare.is_some() {
        h.pass(Vec::new());
        assert!(start.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(h.app.loader.pair_paths(), None);
}

#[test]
fn a_switch_asked_for_while_loading_waits() {
    let mut h = Harness::new("pending", &FILES);
    h.run(Action::ToggleCompare);
    h.settle();
    h.run(Action::Next);
    h.app.drawn = None;
    h.app.cache.remove(&h.path("c.png"));
    h.run(Action::CompareSwitch);
    assert_eq!(h.app.wanted, Some(h.path("c.png")), "not yet");
    h.app.loader.request(h.path("c.png"));
    let start = Instant::now();
    while h.app.wanted != Some(h.path("a.png")) {
        h.pass(Vec::new());
        assert!(start.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(h.shown().0, [h.path("a.png"), h.path("c.png")]);
}

mod ops;
