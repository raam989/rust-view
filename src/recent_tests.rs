use super::*;

fn temp(test: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("rv-recent-{test}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn file(dir: &Path, name: &str) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, b"x").unwrap();
    path
}

fn store(dir: &Path) -> Store {
    Store::new(Some(dir.join("recent.json")), true, true)
}

fn on_disk(dir: &Path) -> Recent {
    load(&dir.join("recent.json")).0
}

#[test]
fn newest_first_without_repeats_and_no_longer_than_the_limit() {
    let mut r = Recent::default();
    for i in 0..LIMIT + 3 {
        r.apply(&Change::File(PathBuf::from(format!("/d{i}/a.jpg"))));
    }
    assert_eq!((r.files.len(), r.folders.len()), (LIMIT, LIMIT));
    assert_eq!(r.files[0], PathBuf::from("/d12/a.jpg"));
    assert_eq!(r.folders[0], PathBuf::from("/d12"));
    r.apply(&Change::File("/d5/a.jpg".into()));
    assert_eq!(r.files[0], PathBuf::from("/d5/a.jpg"));
    assert_eq!(r.files.len(), LIMIT);
    let copies = r.files.iter().filter(|p| p.starts_with("/d5")).count();
    assert_eq!(copies, 1);
}

#[test]
fn renamed_entries_follow_also_swapped_names_and_removed_ones_leave() {
    let mut r = Recent::default();
    for name in ["/d/c", "/d/b", "/d/a"] {
        r.apply(&Change::File(name.into()));
    }
    r.apply(&Change::Renamed(vec![
        ("/d/a".into(), "/d/b".into()),
        ("/d/b".into(), "/d/a".into()),
    ]));
    let names: Vec<_> = r.files.iter().map(|p| p.to_str().unwrap()).collect();
    assert_eq!(names, ["/d/b", "/d/a", "/d/c"]);
    // Renamed onto a name already listed: once.
    r.apply(&Change::Renamed(vec![("/d/c".into(), "/d/b".into())]));
    assert_eq!(r.files.len(), 2);
    r.apply(&Change::Removed(vec!["/d/b".into()]));
    assert_eq!(r.files, [PathBuf::from("/d/a")]);
}

#[test]
fn nothing_is_read_or_written_before_the_start() {
    let dir = temp("queued");
    let mut s = store(&dir);
    s.opened_file(&file(&dir, "a.jpg"));
    std::thread::sleep(Duration::from_millis(30));
    assert!(!dir.join("recent.json").exists());
    s.wait_idle();
    assert_eq!(on_disk(&dir).files, [dir.join("a.jpg")]);
    assert_eq!(on_disk(&dir).folders, std::slice::from_ref(&dir));
}

#[test]
fn a_file_that_does_not_exist_is_not_recorded() {
    let dir = temp("ghost");
    let mut s = store(&dir);
    s.opened_file(&dir.join("nothing.jpg"));
    s.wait_idle();
    assert_eq!(s.list(), Recent::default());
    assert!(!dir.join("recent.json").exists());
}

#[test]
fn a_second_instance_loses_nothing_and_clear_wins() {
    let dir = temp("merge");
    let (mut one, mut two) = (store(&dir), store(&dir));
    one.opened_file(&file(&dir, "a.jpg"));
    one.wait_idle();
    two.opened_file(&file(&dir, "b.jpg"));
    two.wait_idle();
    one.opened_file(&file(&dir, "c.jpg"));
    one.wait_idle();
    let names = [dir.join("c.jpg"), dir.join("b.jpg"), dir.join("a.jpg")];
    assert_eq!(on_disk(&dir).files, names);
    // `two` still remembers a and b; after the clear they must not come back.
    one.clear();
    one.wait_idle();
    two.opened_file(&file(&dir, "d.jpg"));
    two.wait_idle();
    assert_eq!(on_disk(&dir).files, [dir.join("d.jpg")]);
    assert_eq!(two.list().files, [dir.join("d.jpg")]);
}

#[test]
fn a_broken_file_starts_empty_and_is_written_again() {
    let dir = temp("broken");
    std::fs::write(dir.join("recent.json"), b"{ not json").unwrap();
    let mut s = store(&dir);
    s.opened_file(&file(&dir, "a.jpg"));
    s.wait_idle();
    assert_eq!(on_disk(&dir).files, [dir.join("a.jpg")]);
}

#[test]
fn a_file_of_a_newer_version_is_left_alone() {
    let dir = temp("newer");
    let text = br#"{"version": 9, "files": ["/x"], "extra": 1}"#;
    std::fs::write(dir.join("recent.json"), text).unwrap();
    let mut s = store(&dir);
    s.opened_file(&file(&dir, "a.jpg"));
    s.wait_idle();
    s.clear();
    s.wait_idle();
    assert_eq!(std::fs::read(dir.join("recent.json")).unwrap(), text);
}

#[test]
fn switched_off_it_deletes_the_file_and_writes_nothing() {
    let dir = temp("off");
    let mut s = store(&dir);
    s.opened_file(&file(&dir, "a.jpg"));
    s.wait_idle();
    s.set_enabled(false);
    s.opened_file(&file(&dir, "b.jpg"));
    s.opened_folder(&dir);
    s.wait_idle();
    assert_eq!(s.list(), Recent::default());
    assert!(!dir.join("recent.json").exists());
    s.set_enabled(true);
    s.opened_file(&dir.join("b.jpg"));
    s.wait_idle();
    assert_eq!(on_disk(&dir).files, [dir.join("b.jpg")]);

    // Off from the start: neither read nor written.
    let mut s = Store::new(Some(dir.join("recent.json")), true, false);
    s.opened_file(&dir.join("a.jpg"));
    s.start();
    s.finish(Duration::from_secs(5));
    assert_eq!(on_disk(&dir).files, [dir.join("b.jpg")]);
}

#[test]
fn a_read_only_run_reads_but_never_writes() {
    let dir = temp("readonly");
    let mut writer = store(&dir);
    writer.opened_file(&file(&dir, "a.jpg"));
    writer.wait_idle();
    let before = std::fs::read(dir.join("recent.json")).unwrap();
    let mut s = Store::new(Some(dir.join("recent.json")), false, true);
    s.opened_file(&file(&dir, "b.jpg"));
    s.wait_idle();
    assert_eq!(s.list().files, [dir.join("b.jpg"), dir.join("a.jpg")]);
    s.clear();
    s.set_enabled(false);
    s.wait_idle();
    assert_eq!(std::fs::read(dir.join("recent.json")).unwrap(), before);
}

#[test]
fn what_waits_at_quit_is_written() {
    let dir = temp("quit");
    let mut s = store(&dir);
    s.opened_file(&file(&dir, "a.jpg"));
    s.finish(Duration::from_secs(5));
    assert_eq!(on_disk(&dir).files, [dir.join("a.jpg")]);
}

#[test]
fn the_list_is_read_even_if_nothing_is_ever_opened() {
    let dir = temp("idle");
    let mut first = store(&dir);
    first.opened_file(&file(&dir, "a.jpg"));
    first.finish(Duration::from_secs(10));
    let mut next = store(&dir);
    next.start();
    let since = std::time::Instant::now();
    while next.list().files.is_empty() {
        assert!(since.elapsed() < Duration::from_secs(10), "never read");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(next.list().files, [dir.join("a.jpg")]);
    let _ = std::fs::remove_dir_all(&dir);
}
