//! Files that change under a comparison, and the comparison entered from the grid. The
//! Trash is a folder next to the pictures.

use super::*;
use crate::folder::Filter;
use crate::grid::GridAction;

const FOUR: [(&str, u32, u32); 4] = [
    ("a.png", 800, 600),
    ("b.png", 400, 300),
    ("c.png", 800, 600),
    ("d.png", 600, 800),
];

impl Harness {
    fn bytes(&self, name: &str) -> Vec<u8> {
        std::fs::read(self.path(name)).unwrap()
    }

    /// The name of the left and of the right picture.
    fn names(&self) -> [String; 2] {
        self.shown().0.map(|p| name(&p))
    }

    fn comparing(&mut self) {
        self.run(Action::ToggleCompare);
        self.settle();
    }

    /// Waits for the mark writer and whatever waited for it.
    fn written(&mut self) {
        self.wait(|app| !app.marks.busy());
    }

    fn rename_active(&mut self, to: &str) {
        self.run(Action::Rename);
        self.app.finish_rename(to.to_owned());
        self.written();
        self.settle();
    }

    fn mark(&mut self, names: &[&str], mark: Mark) {
        let paths = names.iter().map(|n| self.path(n)).collect();
        assert!(self.app.set_marks(paths, Some(mark)));
        self.written();
    }

    /// Opens the grid with the focus on `focus` and `selected` selected.
    fn grid(&mut self, focus: &str, selected: &[&str]) {
        self.run(Action::ToggleGrid);
        let focus = self
            .app
            .folder
            .as_ref()
            .unwrap()
            .index_of(&self.path(focus));
        let selected = selected.iter().map(|n| self.path(n)).collect();
        let grid = self.app.grid.as_mut().unwrap();
        grid.focus = focus.unwrap();
        grid.sel.items = selected;
    }

    fn grid_compare(&mut self) {
        let ctx = self.ctx.clone();
        self.app.grid_act(GridAction::Compare, None, &ctx);
    }

    /// The focused file and the selection of the grid, by name.
    fn grid_state(&self) -> (String, Vec<String>) {
        let grid = self.app.grid.as_ref().expect("in the grid");
        let mut selected: Vec<_> = grid.sel.items.iter().map(|p| name(p)).collect();
        selected.sort();
        (name(grid.focus_path.as_deref().unwrap()), selected)
    }
}

fn name(path: &Path) -> String {
    path.file_name().unwrap().to_string_lossy().into_owned()
}

fn cached_size(app: &RustViewApp, path: &Path) -> Option<[usize; 2]> {
    match app.cache.peek(path)? {
        Entry::Image(image) => Some(image.display_size),
        Entry::Failed(_) => None,
    }
}

#[test]
fn trash_takes_the_active_right_picture_and_undo_brings_it_back() {
    let mut h = Harness::new("trash-right", &FOUR);
    h.comparing();
    let (a, b) = (h.bytes("a.png"), h.bytes("b.png"));
    let standing = h.shown().1[0];
    h.run(Action::Trash);
    h.settle();
    assert_eq!(h.names(), ["a.png", "c.png"]);
    assert!(!h.path("b.png").exists());
    assert_eq!(h.bytes("bin/b.png"), b);
    assert_eq!(h.bytes("a.png"), a);
    near([h.shown().1[0]; 2], [standing; 2]);
    assert_eq!(
        h.app.loader.pair_paths(),
        Some([h.path("a.png"), h.path("c.png")])
    );
    h.run(Action::Undo);
    h.settle();
    h.rescan();
    h.settle();
    assert_eq!(h.names(), ["a.png", "b.png"]);
    assert_eq!(h.bytes("b.png"), b);
    assert_eq!(h.bytes("a.png"), a);
    assert_eq!(h.app.index, Some(1));
}

#[test]
fn trash_takes_the_active_left_picture_after_a_switch() {
    let mut h = Harness::new("trash-left", &FOUR);
    h.comparing();
    h.run(Action::CompareSwitch);
    h.settle();
    let (a, b) = (h.bytes("a.png"), h.bytes("b.png"));
    h.run(Action::Trash);
    h.settle();
    // The next one is the standing picture: it is skipped.
    assert_eq!(h.names(), ["c.png", "b.png"]);
    assert_eq!(h.bytes("bin/a.png"), a);
    assert_eq!(h.bytes("b.png"), b);
}

#[test]
fn trash_at_the_end_takes_the_previous_one_and_the_last_pair_ends_it() {
    let files = [("c.png", 80, 60), ("a.png", 80, 60), ("b.png", 80, 60)];
    let mut h = Harness::new("trash-end", &files);
    h.comparing();
    assert_eq!(h.names(), ["c.png", "b.png"]);
    h.run(Action::Trash);
    h.settle();
    assert_eq!(h.names(), ["c.png", "a.png"]);
    let c = h.bytes("c.png");
    h.run(Action::Trash);
    h.settle();
    assert!(h.app.compare.is_none());
    assert_eq!(h.app.wanted, Some(h.path("c.png")));
    assert_eq!(h.app.index, Some(0));
    assert_eq!(h.app.loader.pair_paths(), None);
    assert_eq!(h.bytes("c.png"), c);
}

#[test]
fn a_trash_waiting_for_a_mark_keeps_its_file_over_a_switch() {
    let mut h = Harness::new("trash-wait", &FOUR);
    h.comparing();
    let a = h.bytes("a.png");
    h.run(Action::Mark(Mark::Rejected));
    h.run(Action::Trash);
    assert!(h.app.marks.holding(), "the trash waits for the mark");
    h.run(Action::CompareSwitch);
    assert_eq!(h.app.wanted, Some(h.path("a.png")));
    h.written();
    h.settle();
    // What was asked for (b) went, not what became active; it was the standing one by
    // then, so the comparison closed on a.
    assert!(!h.path("b.png").exists());
    assert!(h.path("bin/b.png").exists());
    assert_eq!(h.bytes("a.png"), a);
    assert!(h.app.compare.is_none());
    assert_eq!(h.app.wanted, Some(h.path("a.png")));
}

#[test]
fn file_operations_wait_for_a_pending_switch_and_a_dialog_forbids_switching() {
    let mut h = Harness::new("pending-trash", &FOUR);
    h.comparing();
    h.app.drawn = None;
    h.app.cache.remove(&h.path("b.png"));
    h.run(Action::CompareSwitch);
    assert!(h.app.switch_waits());
    h.run(Action::Trash);
    assert!(h.path("a.png").exists() && h.path("b.png").exists());
    h.app.loader.request(h.path("b.png"));
    h.wait(|app| app.wanted.as_deref().is_some_and(|w| w.ends_with("a.png")));
    h.settle();
    h.run(Action::Rename);
    h.run(Action::CompareSwitch);
    assert_eq!(h.app.wanted, Some(h.path("a.png")));
}

#[test]
fn copy_and_move_act_on_the_active_side() {
    let mut h = Harness::new("move", &FOUR);
    h.comparing();
    let (a, b) = (h.bytes("a.png"), h.bytes("b.png"));
    let target = h.dir.join("elsewhere");
    std::fs::create_dir_all(&target).unwrap();
    h.app
        .copy_or_move_now(h.path("b.png"), target.clone(), false);
    assert_eq!(h.names(), ["a.png", "b.png"]);
    std::fs::remove_file(target.join("b.png")).unwrap();
    h.app
        .copy_or_move_now(h.path("b.png"), target.clone(), true);
    h.settle();
    assert_eq!(h.names(), ["a.png", "c.png"]);
    assert_eq!(std::fs::read(target.join("b.png")).unwrap(), b);
    assert_eq!(h.bytes("a.png"), a);
    h.run(Action::Undo);
    h.settle();
    h.rescan();
    h.settle();
    assert_eq!(h.names(), ["a.png", "b.png"]);
    assert_eq!(h.bytes("b.png"), b);
}

#[test]
fn renaming_either_side_is_followed_and_undone() {
    let mut h = Harness::new("rename", &FOUR);
    h.comparing();
    let (a, b) = (h.bytes("a.png"), h.bytes("b.png"));
    h.rename_active("z.png");
    assert_eq!(h.names(), ["a.png", "z.png"]);
    assert_eq!(h.bytes("z.png"), b);
    h.run(Action::Undo);
    h.settle();
    assert_eq!(h.names(), ["a.png", "b.png"]);
    assert_eq!(h.bytes("b.png"), b);
    h.run(Action::CompareSwitch);
    h.settle();
    h.rename_active("y.png");
    assert_eq!(h.names(), ["y.png", "b.png"]);
    assert_eq!(h.bytes("y.png"), a);
    assert_eq!(h.bytes("b.png"), b);
    assert_eq!(
        h.app.loader.pair_paths(),
        Some([h.path("b.png"), h.path("y.png")])
    );
}

#[test]
fn swapped_names_follow_on_both_sides() {
    let mut h = Harness::new("swap", &FOUR);
    h.comparing();
    let (a, b) = (h.path("a.png"), h.path("b.png"));
    std::fs::rename(&a, h.path("tmp")).unwrap();
    std::fs::rename(&b, &a).unwrap();
    std::fs::rename(h.path("tmp"), &b).unwrap();
    h.app
        .renamed_many(&[(a.clone(), b.clone()), (b.clone(), a.clone())]);
    h.settle();
    // The same pictures stay where they were, under each other's name.
    assert_eq!(h.names(), ["b.png", "a.png"]);
    assert_eq!(cached_size(&h.app, &b), Some([800, 600]));
    assert_eq!(cached_size(&h.app, &a), Some([400, 300]));
    assert_eq!(h.app.loader.pair_paths(), Some([b, a]));
}

#[test]
fn an_outside_deletion_of_either_side_is_handled() {
    let mut h = Harness::new("gone-other", &FOUR);
    h.comparing();
    let b = h.bytes("b.png");
    std::fs::remove_file(h.path("a.png")).unwrap();
    h.rescan();
    h.settle();
    assert!(h.app.compare.is_none());
    assert_eq!(h.app.wanted, Some(h.path("b.png")));
    assert_eq!(h.bytes("b.png"), b);

    let mut h = Harness::new("gone-active", &FOUR);
    h.comparing();
    let a = h.bytes("a.png");
    std::fs::remove_file(h.path("b.png")).unwrap();
    h.rescan();
    h.settle();
    assert_eq!(h.names(), ["a.png", "c.png"]);
    std::fs::remove_file(h.path("c.png")).unwrap();
    std::fs::remove_file(h.path("d.png")).unwrap();
    h.rescan();
    h.settle();
    assert!(h.app.compare.is_none());
    assert_eq!(h.app.wanted, Some(h.path("a.png")));
    assert_eq!(h.bytes("a.png"), a);
}

#[test]
fn a_standing_picture_changed_outside_is_decoded_again_also_after_a_switch() {
    let mut h = Harness::new("changed", &FOUR);
    h.comparing();
    let a = h.path("a.png");
    image::RgbaImage::new(500, 500).save(&a).unwrap();
    // As the folder watch would ask for it.
    h.app.files.rescan_at = Some(Instant::now());
    h.wait(|app| cached_size(app, &a) == Some([500, 500]));
    // Changed, then switched to before the folder was looked at.
    let b = h.path("b.png");
    h.settle();
    h.run(Action::CompareSwitch);
    h.settle();
    image::RgbaImage::new(300, 200).save(&b).unwrap();
    h.run(Action::CompareSwitch);
    h.app.files.rescan_at = Some(Instant::now());
    h.wait(|app| cached_size(app, &b) == Some([300, 200]));
}

#[test]
fn a_picture_changed_just_before_the_comparison_is_decoded_again() {
    let mut h = Harness::new("changed-before", &FOUR);
    let a = h.path("a.png");
    assert_eq!(cached_size(&h.app, &a), Some([800, 600]));
    image::RgbaImage::new(500, 500).save(&a).unwrap();
    h.comparing();
    h.app.files.rescan_at = Some(Instant::now());
    h.wait(|app| cached_size(app, &a) == Some([500, 500]));
}

#[test]
fn our_own_mark_on_the_standing_side_is_not_an_outside_change() {
    let mut h = Harness::new("own-mark", &FOUR);
    h.comparing();
    h.run(Action::Mark(Mark::Favourite));
    h.run(Action::CompareSwitch);
    h.written();
    h.pass(Vec::new());
    let compare = h.app.compare.as_ref().unwrap();
    assert_eq!(compare.other, h.path("b.png"));
    assert_eq!(compare.other_stamp, stamp(&h.path("b.png")));
    assert_eq!(cached_size(&h.app, &h.path("b.png")), Some([400, 300]));
}

#[test]
fn a_rescan_keeps_both_sides() {
    let mut h = Harness::new("rescan", &FOUR);
    h.comparing();
    image::RgbaImage::new(10, 10).save(h.path("0.png")).unwrap();
    h.rescan();
    h.settle();
    assert_eq!(h.names(), ["a.png", "b.png"]);
    assert_eq!(h.app.index, Some(2));
}

#[test]
fn a_filter_keeps_the_standing_picture_and_moves_the_active_one() {
    let mut h = Harness::new("filter", &FOUR);
    h.wait(|app| app.marks.all_known(app.folder.as_ref().unwrap()));
    h.mark(&["b.png", "d.png"], Mark::Favourite);
    h.comparing();
    h.run(Action::Filter(Filter::Favourites));
    h.settle();
    assert_eq!(h.names(), ["a.png", "b.png"]);
    // To the standing one, which the filter does not show: it stays, also over a rescan.
    h.run(Action::CompareSwitch);
    h.rescan();
    h.wait(|app| app.drawn == app.wanted);
    assert_eq!(h.app.wanted, Some(h.path("a.png")));
    assert_eq!(h.app.index, None);
    // Paging goes on from its place, past the other side.
    h.run(Action::Next);
    h.settle();
    assert_eq!(h.names(), ["d.png", "b.png"]);
    // Both sides stay pinned while marks change.
    h.run(Action::Mark(Mark::Favourite));
    h.written();
    h.settle();
    assert_eq!(h.names(), ["d.png", "b.png"]);
    assert!(h.app.index.is_some());
}

#[test]
fn a_filter_steps_on_or_ends_the_comparison() {
    let mut h = Harness::new("filter-step", &FOUR);
    h.wait(|app| app.marks.all_known(app.folder.as_ref().unwrap()));
    h.mark(&["a.png", "d.png"], Mark::Favourite);
    h.mark(&["b.png"], Mark::Rejected);
    h.comparing();
    // b is not a favourite; the first of the view is the standing a: on to d.
    h.run(Action::Filter(Filter::Favourites));
    h.settle();
    assert_eq!(h.names(), ["a.png", "d.png"]);
    // Only b is rejected: the active side takes it.
    h.run(Action::Filter(Filter::Rejected));
    h.settle();
    assert_eq!(h.names(), ["a.png", "b.png"]);
    // Only the standing picture is left in the view: the comparison ends there.
    h.run(Action::Filter(Filter::All));
    h.run(Action::CompareSwitch);
    h.settle();
    h.run(Action::Filter(Filter::Rejected));
    h.settle();
    assert!(h.app.compare.is_none());
    assert_eq!(h.app.wanted, Some(h.path("b.png")));
    let mut h = Harness::new("filter-empty", &FOUR);
    h.wait(|app| app.marks.all_known(app.folder.as_ref().unwrap()));
    h.comparing();
    h.run(Action::Filter(Filter::Favourites));
    assert!(h.app.compare.is_none());
    assert_eq!(h.app.wanted, None);
    assert_eq!(h.app.loader.pair_paths(), None);
}

#[test]
fn the_grid_compares_two_selected_or_the_focused_one_and_its_neighbour() {
    let mut h = Harness::new("grid-entry", &FOUR);
    for (focus, selected, expected) in [
        ("b.png", &[][..], ["b.png", "c.png"]),
        ("d.png", &[][..], ["d.png", "c.png"]),
        ("c.png", &["c.png"][..], ["c.png", "d.png"]),
        ("a.png", &["d.png", "b.png"][..], ["b.png", "d.png"]),
    ] {
        h.grid(focus, selected);
        h.grid_compare();
        h.settle();
        assert_eq!(h.names(), expected);
        assert!(h.app.grid.is_none());
        h.run(Action::Escape);
        let mut kept: Vec<_> = selected.iter().map(|s| s.to_string()).collect();
        kept.sort();
        // The focus is on the active picture, the selection is as it was.
        assert_eq!(h.grid_state(), (expected[1].to_owned(), kept));
        h.run(Action::ToggleGrid);
        h.settle();
    }
    h.grid("a.png", &["a.png", "b.png", "c.png"]);
    h.grid_compare();
    assert!(h.app.compare.is_none());
    assert_eq!(h.grid_state().1.len(), 3);
}

#[test]
fn a_video_in_the_selection_is_not_compared() {
    let mut h = Harness::new("grid-video", &FOUR);
    std::fs::write(h.path("e.mp4"), b"not really").unwrap();
    h.rescan();
    for selected in [&["e.mp4"][..], &["a.png", "e.mp4"][..]] {
        h.grid("a.png", selected);
        h.grid_compare();
        assert!(h.app.compare.is_none());
        h.run(Action::ToggleGrid);
    }
}

#[test]
fn leaving_a_comparison_born_in_the_grid() {
    let mut h = Harness::new("grid-leave", &FOUR);
    let start = |h: &mut Harness| {
        h.grid("a.png", &["a.png", "c.png"]);
        h.grid_compare();
        h.settle();
    };
    let both = vec!["a.png".to_owned(), "c.png".to_owned()];
    for back in [Action::ToggleCompare, Action::ToggleGrid] {
        start(&mut h);
        h.run(back);
        assert_eq!(h.grid_state(), ("c.png".to_owned(), both.clone()));
        h.run(Action::ToggleGrid);
        h.settle();
    }
    // The editor opens on the active picture, without the grid in between.
    start(&mut h);
    h.run(Action::ToggleEdit);
    assert!(h.app.compare.is_none() && h.app.grid.is_none());
    assert_eq!(h.app.wanted, Some(h.path("c.png")));
    assert!(h.app.editing());
    let mut h = Harness::new("grid-open", &FOUR);
    start(&mut h);
    let d = h.path("d.png");
    h.app.open(d.clone());
    assert!(h.app.compare.is_none() && h.app.grid.is_none());
    assert_eq!(h.app.wanted, Some(d));
    assert_eq!(h.app.loader.pair_paths(), None);
}

#[test]
fn the_grid_selection_follows_the_files_of_a_comparison() {
    let mut h = Harness::new("grid-follow", &FOUR);
    h.grid("a.png", &["a.png", "c.png"]);
    h.grid_compare();
    h.settle();
    h.rename_active("z.png");
    h.run(Action::Escape);
    assert_eq!(
        h.grid_state(),
        ("z.png".to_owned(), vec!["a.png".into(), "z.png".into()])
    );
    h.run(Action::ToggleGrid);
    h.settle();
    h.grid("a.png", &["a.png", "d.png"]);
    h.grid_compare();
    h.settle();
    h.run(Action::Trash);
    h.settle();
    h.run(Action::Escape);
    let (focus, selected) = h.grid_state();
    assert_eq!(selected, ["a.png"]);
    assert_ne!(focus, "d.png");
}
