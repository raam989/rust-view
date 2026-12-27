use super::*;

fn paths(list: &[&str]) -> Vec<PathBuf> {
    list.iter().map(PathBuf::from).collect()
}

fn sample(recent_on: bool) -> Lists {
    let mut recent = Recent::default();
    recent.folders = paths(&["/a/one", "/a/two"]);
    recent.files = paths(&["/a/one/x.jpg", "/a/two/gone.jpg"]);
    lists(
        &recent,
        recent_on,
        &paths(&["/f/later", "/f/earlier"]),
        Some(Path::new("/f/later")),
        &|p| p.ends_with("gone.jpg"),
    )
}

fn texts() -> Texts {
    Texts {
        open: "Open".into(),
        open_folder: "Folder".into(),
        recent: "Recent".into(),
        favourites: "Favourites".into(),
        favourite_here: "Here".into(),
        clear: "Clear".into(),
        unavailable: "gone".into(),
    }
}

/// One text per line: submenus indented, `-` for a separator, `(off)` for disabled.
fn outline(items: &[MenuItem], depth: usize, out: &mut Vec<String>) {
    let pad = "  ".repeat(depth);
    for item in items {
        match item {
            MenuItem::Separator => out.push(format!("{pad}-")),
            MenuItem::Submenu { title, items } => {
                out.push(format!("{pad}{title} >"));
                outline(items, depth + 1, out);
            }
            MenuItem::Item(l) => {
                let check = match l.checked {
                    Some(true) => "[x] ",
                    Some(false) => "[ ] ",
                    None => "",
                };
                let off = if l.enabled { "" } else { " (off)" };
                let detail = if l.detail.is_empty() {
                    String::new()
                } else {
                    format!(" | {}", l.detail)
                };
                out.push(format!("{pad}{check}{}{detail}{off}", l.title));
            }
        }
    }
}

fn text_of(items: &[MenuItem]) -> Vec<String> {
    let mut out = Vec::new();
    outline(items, 0, &mut out);
    out
}

#[test]
fn the_file_menu_lists_everything_in_order() {
    let menu = file_menu(&sample(true), &texts());
    assert_eq!(
        text_of(&menu),
        [
            "Open",
            "Folder",
            "Recent >",
            "  one | /a",
            "  two | /a",
            "  -",
            "  x.jpg | /a/one",
            "  gone.jpg | /a/two · gone (off)",
            "  -",
            "  Clear",
            "Favourites >",
            "  [x] Here",
            "  -",
            "  later | /f",
            "  earlier | /f",
        ]
    );
}

#[test]
fn with_the_setting_off_there_is_no_recent_menu() {
    let l = sample(false);
    assert!(l.folders.is_empty() && l.files.is_empty());
    let menu = text_of(&file_menu(&l, &texts()));
    assert_eq!(menu[2], "Favourites >");
}

#[test]
fn empty_lists_leave_a_disabled_clear_and_no_folder_no_check() {
    let l = lists(&Recent::default(), true, &[], None, &|_| false);
    assert_eq!(text_of(&recent_items(&l, &texts())), ["Clear (off)"]);
    assert_eq!(text_of(&favourite_items(&l, &texts())), ["[ ] Here (off)"]);
}

#[test]
fn entries_with_the_same_name_are_told_apart_when_shortening_hides_it() {
    let make = |p: &str| entry(Path::new(p), &|_| false);
    let twins = [
        make("/home/someone/Pictures/2023/holidays/camera/raw"),
        make("/home/someone/Pictures/2024/holidays/camera/raw"),
        make("/elsewhere/raw"),
    ];
    let shown = parents(&twins, &|p| elide_chars(p, 20));
    assert_ne!(shown[0], shown[1]);
    assert!(shown[0].starts_with("…/2023"), "{shown:?}");
    assert!(shown[1].starts_with("…/2024"), "{shown:?}");
    assert_eq!(shown[2], "/elsewhere");
}
