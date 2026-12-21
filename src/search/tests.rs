use super::*;
use crate::files::tests::test_dir;
use std::time::{Duration, SystemTime};

fn touch(path: &Path, size: usize) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, vec![b'x'; size]).unwrap();
}

fn names(q: &Query) -> (Vec<String>, Finished) {
    let cancel = AtomicBool::new(false);
    let mut found = Vec::new();
    let mut done = Finished::default();
    run(q, &cancel, |m| match m {
        Msg::Found(v) => found.extend(v),
        Msg::Done(f) => done = f,
    });
    let root = q.root.clone();
    let mut v: Vec<String> = found
        .iter()
        .map(|p| {
            p.strip_prefix(&root)
                .unwrap()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    v.sort();
    (v, done)
}

fn tree(name: &str) -> PathBuf {
    let d = test_dir(name);
    touch(&d.join("a.jpg"), 10);
    touch(&d.join("Beach_1.JPG"), 2000);
    touch(&d.join("notes.txt"), 5);
    touch(&d.join("clip.mp4"), 5);
    touch(&d.join("sub/b.png"), 3000);
    touch(&d.join("sub/deep/c.jpg"), 10);
    touch(&d.join(".hidden/h.jpg"), 10);
    touch(&d.join(".dot.jpg"), 10);
    touch(&d.join("Photos.photoslibrary/inside.jpg"), 10);
    touch(&d.join("My.app/Contents/x.jpg"), 10);
    d
}

#[test]
fn glob_rules() {
    let m = |p: &str, n: &str| NameMatcher::new(p).is_match(n);
    // No wildcard: substring, any case.
    assert!(m("beach", "my_Beach_1.jpg"));
    assert!(!m("sea", "my_Beach_1.jpg"));
    assert!(m("", "anything"));
    // Wildcards: the whole name must match.
    assert!(m("*.jpg", "A.JPG"));
    assert!(!m("*.jpg", "a.jpg.bak"));
    assert!(m("img_????.jpg", "IMG_0001.jpg"));
    assert!(!m("img_???.jpg", "IMG_0001.jpg"));
    assert!(m("b*ch*", "beach.png"));
    assert!(m("*a*b*", "xaxxbx"));
    assert!(!m("*a*b*", "xbxxax"));
    assert!(m("*", ""));
    // NFC / NFD: the same name.
    assert!(m("\u{151}*", "o\u{30b}z.jpg"));
    assert!(m("\u{c9}", "\u{e9}t.jpg"));
}

#[test]
fn walks_skipping_hidden_packages_and_non_images() {
    let d = tree("search-walk");
    let (found, done) = names(&Query::new(d.clone()));
    assert_eq!(
        found,
        vec!["Beach_1.JPG", "a.jpg", "sub/b.png", "sub/deep/c.jpg"]
    );
    assert_eq!(
        (done.found, done.limit_reached, done.cancelled),
        (4, false, false)
    );
    // No subfolders.
    let mut q = Query::new(d.clone());
    q.subfolders = false;
    assert_eq!(names(&q).0, vec!["Beach_1.JPG", "a.jpg"]);
}

#[test]
fn kinds() {
    let d = tree("search-kinds");
    let mut q = Query::new(d.clone());
    q.kinds = Kinds::ImagesVideos;
    assert!(names(&q).0.contains(&"clip.mp4".to_owned()));
    assert!(!names(&q).0.contains(&"notes.txt".to_owned()));
    q.kinds = Kinds::All;
    assert!(names(&q).0.contains(&"notes.txt".to_owned()));
    q.kinds = Kinds::Custom(vec!["png".into(), "txt".into()]);
    assert_eq!(names(&q).0, vec!["notes.txt", "sub/b.png"]);
}

#[test]
fn name_size_and_date_filters() {
    let d = tree("search-filters");
    let mut q = Query::new(d.clone());
    q.name_pattern = "beach".into();
    assert_eq!(names(&q).0, vec!["Beach_1.JPG"]);
    q.name_pattern = "*.png".into();
    assert_eq!(names(&q).0, vec!["sub/b.png"]);
    // Size: inclusive limits.
    let mut q = Query::new(d.clone());
    q.size_min = Some(2000);
    q.size_max = Some(2500);
    assert_eq!(names(&q).0, vec!["Beach_1.JPG"]);
    q.size_min = Some(2001);
    assert!(names(&q).0.is_empty());
    // Date: make b.png old, others now.
    let old = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
    std::fs::File::options()
        .write(true)
        .open(d.join("sub/b.png"))
        .unwrap()
        .set_modified(old)
        .unwrap();
    let day = local_day(old).unwrap();
    let mut q = Query::new(d.clone());
    q.modified_to = Some(day);
    assert_eq!(names(&q).0, vec!["sub/b.png"]);
    q.modified_from = Some(day);
    assert_eq!(names(&q).0, vec!["sub/b.png"]); // inclusive on both ends
    let mut q = Query::new(d.clone());
    q.modified_from = Some((day.0, day.1, day.2 + 1));
    assert!(!names(&q).0.contains(&"sub/b.png".to_owned()));
    assert_eq!(names(&q).0.len(), 3);
}

#[test]
fn limit_cancel_and_batches() {
    let d = test_dir("search-limit");
    for i in 0..30 {
        touch(&d.join(format!("f{i}.jpg")), 1);
    }
    let mut q = Query::new(d.clone());
    q.limit = 10;
    let (found, done) = names(&q);
    assert_eq!(found.len(), 10);
    assert!(done.limit_reached);
    // Cancelled before it starts: nothing, and it says so.
    let cancel = AtomicBool::new(true);
    let mut done = None;
    run(&Query::new(d.clone()), &cancel, |m| {
        if let Msg::Done(f) = m {
            done = Some(f);
        }
    });
    let done = done.unwrap();
    assert!(done.cancelled && done.found == 0);
    // Many results come in several batches.
    let big = test_dir("search-batches");
    for i in 0..450 {
        touch(&big.join(format!("f{i}.jpg")), 1);
    }
    let cancel = AtomicBool::new(false);
    let mut sizes = Vec::new();
    run(&Query::new(big), &cancel, |m| {
        if let Msg::Found(v) = m {
            sizes.push(v.len());
        }
    });
    assert_eq!(sizes, vec![200, 200, 50]);
}

#[cfg(unix)]
#[test]
fn symlinks_are_not_followed_and_unreadable_folders_are_counted() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let d = test_dir("search-links");
    touch(&d.join("real/a.jpg"), 1);
    symlink(d.join("real"), d.join("link")).unwrap();
    symlink(d.join("real/a.jpg"), d.join("filelink.jpg")).unwrap();
    touch(&d.join("locked/b.jpg"), 1);
    std::fs::set_permissions(d.join("locked"), std::fs::Permissions::from_mode(0o000)).unwrap();
    let (found, done) = names(&Query::new(d.clone()));
    std::fs::set_permissions(d.join("locked"), std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(found, vec!["real/a.jpg"]);
    assert_eq!(done.unreadable, 1);
}

#[test]
fn settings_become_queries() {
    use options::*;
    let mut s = SearchSettings {
        date_from: "2024-05-01".into(),
        size_min: "1.5".into(),
        size_unit: SizeUnit::Mb,
        ..Default::default()
    };
    let q = s.query(PathBuf::from("/r")).unwrap();
    assert_eq!(q.modified_from, Some((2024, 5, 1)));
    assert_eq!(q.size_min, Some(1_572_864));
    s.date_to = "2024-04-01".into(); // before "from"
    assert!(s.query(PathBuf::from("/r")).is_none());
    s.date_to = "nonsense".into();
    assert!(s.query(PathBuf::from("/r")).is_none());
    s.date_to.clear();
    s.kind = KindChoice::Custom;
    assert!(s.query(PathBuf::from("/r")).is_none()); // no extensions
    s.extensions = ".JPG, *.png heic".into();
    assert_eq!(
        s.query(PathBuf::from("/r")).unwrap().kinds,
        Kinds::Custom(vec!["jpg".into(), "png".into(), "heic".into()])
    );
    let old: SearchSettings = serde_json::from_str(r#"{"name":"x"}"#).unwrap();
    assert!(old.subfolders);
}

/// Timing, not a check: `RV_BENCH_DIR=<tree> cargo test --release bench_search_tree --
/// --ignored --nocapture`. Searches the whole tree: all files, then images by name.
#[test]
#[ignore]
fn bench_search_tree() {
    let root = PathBuf::from(std::env::var("RV_BENCH_DIR").expect("set RV_BENCH_DIR"));
    for (label, pattern, kinds) in [
        ("all files, any name", "*", Kinds::All),
        ("images, any name", "", Kinds::Images),
        ("images, name contains img", "img", Kinds::Images),
    ] {
        for round in ["first", "second"] {
            let mut query = Query::new(root.clone());
            query.subfolders = true;
            query.name_pattern = pattern.to_owned();
            query.kinds = kinds.clone();
            let t = std::time::Instant::now();
            let mut found = 0;
            run(&query, &AtomicBool::new(false), |m| {
                if let Msg::Found(v) = m {
                    found += v.len();
                }
            });
            println!(
                "BENCH search ({label}, {round}): {found} found in {:.0} ms",
                t.elapsed().as_secs_f64() * 1000.0
            );
        }
    }
}
