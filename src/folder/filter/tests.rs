//! The rules of what the viewer and the grid show under a filter.

use std::collections::HashMap;

use super::*;

/// The marks as far as they are read: a name not in the map is not read yet.
#[derive(Default)]
struct Marks(HashMap<PathBuf, Option<Mark>>);

const FAV: Option<Mark> = Some(Mark::Favourite);
const BIN: Option<Mark> = Some(Mark::Rejected);

fn path(name: &str) -> PathBuf {
    PathBuf::from(format!("/x/{name}"))
}

impl Marks {
    /// "a:f b:x c:-": favourite, rejected, unmarked.
    fn of(spec: &str) -> Self {
        let mut marks = Self::default();
        for one in spec.split_whitespace() {
            let (name, mark) = one.split_once(':').unwrap();
            let mark = match mark {
                "f" => FAV,
                "x" => BIN,
                _ => None,
            };
            marks.set(name, mark);
        }
        marks
    }

    fn set(&mut self, name: &str, mark: Option<Mark>) {
        self.0.insert(path(name), mark);
    }

    fn status(&self) -> impl Fn(&Path) -> Option<Option<Mark>> + '_ {
        |p| self.0.get(p).copied()
    }
}

fn folder(names: &str) -> Folder {
    Folder {
        entries: names.split_whitespace().map(path).collect(),
        view: None,
        view_revision: 0,
        mixed: false,
        revision: 0,
        sidecars: None,
    }
}

fn names(list: &[PathBuf]) -> String {
    let names: Vec<_> = list
        .iter()
        .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    names.join(" ")
}

fn filtered(all: &str, filter: Filter, marks: &Marks) -> Folder {
    let mut f = folder(all);
    f.set_filter(filter, &marks.status());
    f
}

/// Pages one step from `shown`; returns the picture shown afterwards.
fn page(f: &mut Folder, shown: &str, delta: isize, wrap: bool, marks: &Marks) -> String {
    let at = f.index_of(&path(shown)).unwrap();
    let Some(target) = f.step(at, delta, wrap).filter(|&t| t != at) else {
        return shown.to_owned();
    };
    let (_, p) = f.page_to(target, &marks.status()).unwrap();
    names(&[p])
}

/// The user marks `name`, which stays in the view.
fn remark(f: &mut Folder, marks: &mut Marks, name: &str, mark: Option<Mark>) {
    marks.set(name, mark);
    f.pin(&[path(name)]);
    f.refilter(&marks.status());
}

#[test]
fn each_filter_shows_its_own_and_all_is_the_full_list() {
    let marks = Marks::of("a:f b:x c:- d:f");
    let mut f = filtered("a b c d", Filter::Favourites, &marks);
    assert_eq!(names(f.paths()), "a d");
    assert_eq!((f.len(), f.index_of(&path("d"))), (2, Some(1)));
    assert_eq!(names(f.all()), "a b c d");
    f.set_filter(Filter::Rejected, &marks.status());
    assert_eq!(names(f.paths()), "b");
    f.set_filter(Filter::Unmarked, &marks.status());
    assert_eq!(names(f.paths()), "c");
    f.set_filter(Filter::All, &marks.status());
    assert_eq!(names(f.paths()), "a b c d");
}

#[test]
fn turning_a_filter_on_keeps_the_picture_or_goes_to_the_nearest() {
    let marks = Marks::of("a:f b:- c:f d:- e:-");
    let f = filtered("a b c d e", Filter::Favourites, &marks);
    let go = |from: &str| f.follow(Some(&path(from)), None, &marks.status());
    assert_eq!(go("c"), Follow::At(Some(1)));
    assert_eq!(go("b"), Follow::Show(path("c")));
    assert_eq!(go("e"), Follow::Show(path("c")));
    // Nothing on screen and no filter: nothing to do.
    let all = folder("a");
    assert_eq!(all.follow(None, None, &marks.status()), Follow::At(None));
}

#[test]
fn a_remarked_picture_stays_until_paged_away_and_none_is_skipped() {
    let mut marks = Marks::of("a:f b:f c:f");
    let mut f = filtered("a b c", Filter::Favourites, &marks);
    remark(&mut f, &mut marks, "b", None);
    assert_eq!(names(f.paths()), "a b c");
    assert_eq!(page(&mut f, "b", 1, true, &marks), "c");
    assert_eq!(names(f.paths()), "a c");
    assert_eq!(page(&mut f, "c", -1, true, &marks), "a");

    remark(&mut f, &mut marks, "c", BIN);
    remark(&mut f, &mut marks, "a", None);
    assert_eq!(names(f.paths()), "a c");
    // Backwards from a re-marked one works the same.
    assert_eq!(page(&mut f, "a", -1, true, &marks), "c");
}

#[test]
fn undoing_the_mark_is_consistent() {
    let mut marks = Marks::of("a:f b:f c:f");
    let mut f = filtered("a b c", Filter::Favourites, &marks);
    remark(&mut f, &mut marks, "b", None);
    remark(&mut f, &mut marks, "b", FAV);
    assert_eq!(page(&mut f, "b", 1, true, &marks), "c");
    assert_eq!(names(f.paths()), "a b c");
    // Undone after it has left the view: it comes back.
    remark(&mut f, &mut marks, "c", None);
    assert_eq!(page(&mut f, "c", -1, true, &marks), "b");
    assert_eq!(names(f.paths()), "a b");
    remark(&mut f, &mut marks, "c", FAV);
    assert_eq!(names(f.paths()), "a b c");
}

#[test]
fn the_last_picture_of_the_view_remarked() {
    let mut marks = Marks::of("a:f b:- c:f");
    let mut f = filtered("a b c", Filter::Favourites, &marks);
    remark(&mut f, &mut marks, "c", None);
    // Stop at the end: forward does nothing and the picture stays.
    assert_eq!(page(&mut f, "c", 1, false, &marks), "c");
    assert_eq!(names(f.paths()), "a c");
    // Wrap around: on to the first, and the picture is gone.
    assert_eq!(page(&mut f, "c", 1, true, &marks), "a");
    assert_eq!(names(f.paths()), "a");
    // The only one left, re-marked: it stays whatever is pressed.
    remark(&mut f, &mut marks, "a", BIN);
    assert_eq!(page(&mut f, "a", 1, true, &marks), "a");
    assert_eq!(page(&mut f, "a", -1, true, &marks), "a");
    assert_eq!(names(f.paths()), "a");
}

#[test]
fn releasing_keeps_only_the_shown_picture() {
    let mut marks = Marks::of("a:f b:f c:f");
    let mut f = filtered("a b c", Filter::Favourites, &marks);
    for name in ["a", "b", "c"] {
        remark(&mut f, &mut marks, name, None);
    }
    f.release(Some(&path("b")), &marks.status());
    assert_eq!(names(f.paths()), "b");
    f.release(None, &marks.status());
    assert!(f.paths().is_empty());
    assert_eq!(
        f.follow(None, Some(&path("b")), &marks.status()),
        Follow::Hide
    );
}

#[test]
fn late_marks_appear_in_order_and_unread_files_are_not_unmarked() {
    let mut marks = Marks::default();
    let mut f = filtered("a b c d", Filter::Unmarked, &marks);
    assert!(f.paths().is_empty());
    // Nothing read: the picture is taken off, the screen says the marks are being read.
    assert_eq!(
        f.follow(Some(&path("a")), None, &marks.status()),
        Follow::Hide
    );
    marks.set("d", None);
    assert!(f.refilter(&marks.status()));
    assert_eq!(names(f.paths()), "d");
    // A nearer one may still come: wait.
    assert_eq!(
        f.follow(None, Some(&path("b")), &marks.status()),
        Follow::Hide
    );
    assert_eq!(
        f.follow(Some(&path("b")), None, &marks.status()),
        Follow::At(None)
    );
    assert_eq!(f.next_from(&path("b"), true), Some(path("d")));
    assert_eq!(f.next_from(&path("b"), false), None);
    marks.set("b", FAV);
    marks.set("c", None);
    f.refilter(&marks.status());
    assert_eq!(names(f.paths()), "c d");
    assert_eq!(
        f.follow(Some(&path("b")), None, &marks.status()),
        Follow::Show(path("c"))
    );
    marks.set("a", None);
    f.refilter(&marks.status());
    assert_eq!(names(f.paths()), "a c d");
    // The shown picture keeps its place in the list.
    assert_eq!(
        f.follow(Some(&path("c")), None, &marks.status()),
        Follow::At(Some(1))
    );
}

#[test]
fn an_empty_result() {
    let marks = Marks::of("a:- b:-");
    let f = filtered("a b", Filter::Rejected, &marks);
    assert_eq!(f.len(), 0);
    assert_eq!(f.choose(Some(&path("a")), &marks.status()), Choice::Empty);
    assert_eq!(
        f.follow(Some(&path("a")), None, &marks.status()),
        Follow::Hide
    );
    assert_eq!(
        f.follow(None, Some(&path("a")), &marks.status()),
        Follow::Hide
    );
    assert_eq!(f.step(0, 1, true), None);
}

#[test]
fn a_mark_being_read_again_stays_where_it_was() {
    let mut marks = Marks::of("a:f b:f");
    let mut f = filtered("a b", Filter::Favourites, &marks);
    marks.0.remove(&path("a"));
    f.refilter(&marks.status());
    assert_eq!(names(f.paths()), "a b");
    marks.set("a", BIN);
    f.refilter(&marks.status());
    assert_eq!(names(f.paths()), "b");
}

#[test]
fn removal_and_rename_under_a_filter() {
    let marks = Marks::of("a:f b:- c:f d:f");
    let mut f = filtered("a b c d", Filter::Favourites, &marks);
    // A file of the view: its position there; one outside: gone from the full list only.
    assert_eq!(f.remove(&path("c")), Some(1));
    assert_eq!(f.remove(&path("b")), None);
    assert_eq!(
        (names(f.paths()), names(f.all())),
        ("a d".into(), "a d".into())
    );
    let seen = f.view_revision();
    f.rename_entry(&path("a"), path("z"));
    assert_eq!(
        (names(f.paths()), names(f.all())),
        ("z d".into(), "z d".into())
    );
    assert_ne!(f.view_revision(), seen);
    f.remove_many(&HashSet::from([path("d")]));
    assert_eq!(names(f.paths()), "z");
}

#[test]
fn a_new_listing_and_another_order_keep_the_filter() {
    let mut marks = Marks::of("a:f b:f c:f");
    let mut old = filtered("a b c", Filter::Favourites, &marks);
    remark(&mut old, &mut marks, "a", None);
    remark(&mut old, &mut marks, "b", None);
    // Listed again, in the other order, with a new file that is not read yet: only the
    // picture on screen stays kept.
    let mut new = folder("d c b a");
    new.carry_filter(&old, Some(&path("b")), &marks.status());
    assert_eq!(new.filter(), Filter::Favourites);
    assert_eq!(names(new.paths()), "c b");
    marks.set("d", FAV);
    new.refilter(&marks.status());
    assert_eq!(names(new.paths()), "d c b");
    // Without a filter there is nothing to carry.
    let mut plain = folder("a");
    plain.carry_filter(&folder("a"), None, &marks.status());
    assert_eq!(plain.filter(), Filter::All);
}

#[test]
fn a_file_opened_from_outside_keeps_the_filter_only_if_it_matches() {
    let marks = Marks::of("a:f b:-");
    let f = filtered("a b", Filter::Favourites, &marks);
    assert!(f.keeps_filter_for(&path("a")));
    assert!(!f.keeps_filter_for(&path("b")));
    assert!(!f.keeps_filter_for(&path("new")));
    assert!(!f.keeps_filter_for(Path::new("/other/a")));
    assert!(!folder("a").keeps_filter_for(&path("a")));
}

#[test]
fn a_new_listing_keeps_the_shown_picture_but_not_one_being_left() {
    let marks = Marks::of("a:f b:-");
    let f = filtered("a b", Filter::Favourites, &marks);
    assert!(f.keeps_on_relist(&path("a")));
    assert!(!f.keeps_on_relist(&path("b")));
    assert!(f.keeps_on_relist(&path("restored")));
}
