use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicU64;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::reader::Reader;
use super::writer::{Disk, RealDisk, Report, Summary, Writer};
use super::*;
use crate::files::marks::{MarkChange, MarkRestore, read_mark, sidecar_path};
use crate::files::tests::test_dir;

const FAV: Option<Mark> = Some(Mark::Favourite);
const REJ: Option<Mark> = Some(Mark::Rejected);

fn p(name: &str) -> PathBuf {
    Path::new("/x").join(name)
}

/// Reads as the reader would, started now.
fn answer(store: &mut Store, path: &Path, mark: Option<Mark>) {
    let started = store.clock().load(SeqCst);
    store.read(path, mark, started);
}

#[test]
fn a_wanted_mark_shows_until_it_is_written() {
    let mut s = Store::default();
    let a = p("a.jpg");
    assert_eq!(s.want_read(&a), Some(false));
    assert!(!s.all_read());
    answer(&mut s, &a, REJ);
    assert!(s.all_read());
    let first = s.request(&a, FAV);
    assert_eq!(s.mark(&a), FAV);
    let second = s.request(&a, None);
    // The first write ends: the second request is still the one shown.
    s.written(&a, first, FAV);
    assert_eq!(s.mark(&a), None);
    s.written(&a, second, None);
    assert_eq!(s.mark(&a), None);
}

#[test]
fn a_failed_write_goes_back_to_the_disk() {
    let mut s = Store::default();
    let a = p("a.jpg");
    s.want_read(&a);
    answer(&mut s, &a, FAV);
    let request = s.request(&a, REJ);
    assert_eq!(s.mark(&a), REJ);
    s.written(&a, request, FAV);
    assert_eq!(s.mark(&a), FAV);
}

#[test]
fn a_late_read_overwrites_nothing() {
    let mut s = Store::default();
    let a = p("a.jpg");
    s.want_read(&a);
    let started = s.clock().load(SeqCst);
    // While pending, and after the write: the older read is dropped.
    let request = s.request(&a, FAV);
    s.read(&a, None, started);
    assert_eq!(s.mark(&a), FAV);
    s.written(&a, request, FAV);
    s.read(&a, REJ, started);
    assert_eq!(s.mark(&a), FAV);
    assert!(s.all_read());
}

#[test]
fn an_outside_change_is_read_again_from_disk() {
    let mut s = Store::default();
    let a = p("a.jpg");
    s.want_read(&a);
    answer(&mut s, &a, FAV);
    assert_eq!(s.want_read(&a), None);
    let started = s.clock().load(SeqCst);
    s.changed(&a);
    assert!(s.is_dirty());
    // Still shown, and the sidecar must be looked for: the listing is older.
    assert_eq!(s.mark(&a), FAV);
    assert_eq!(s.want_read(&a), Some(true));
    s.read(&a, None, started);
    assert_eq!(s.mark(&a), FAV);
    answer(&mut s, &a, REJ);
    assert_eq!(s.mark(&a), REJ);
}

#[test]
fn marks_follow_renamed_files_and_leave_forgotten_ones() {
    let mut s = Store::default();
    let (a, b, c) = (p("a.jpg"), p("b.jpg"), p("c.jpg"));
    for (path, mark) in [(&a, FAV), (&b, REJ), (&c, FAV)] {
        s.want_read(path);
        answer(&mut s, path, mark);
    }
    s.renamed(&[(a.clone(), b.clone()), (b.clone(), a.clone())]);
    assert_eq!((s.mark(&a), s.mark(&b)), (REJ, FAV));
    s.renamed(&[(c.clone(), p("d.jpg"))]);
    assert_eq!((s.mark(&c), s.mark(&p("d.jpg"))), (None, FAV));
    s.forget(&a);
    assert_eq!(s.mark(&a), None);
    assert_eq!(s.want_read(&a), Some(true));
}

#[test]
fn another_folder_keeps_only_what_is_being_written() {
    let mut s = Store::default();
    let (a, b) = (p("a.jpg"), p("b.jpg"));
    s.want_read(&a);
    s.request(&b, FAV);
    s.clear();
    assert!(s.all_read());
    assert_eq!(s.mark(&b), FAV);
}

#[test]
fn the_gate_holds_one_operation_with_its_paths() {
    let mut gate: Gate<PathBuf> = Gate::default();
    // Nothing is being written: runs at once.
    assert_eq!(gate.submit(true, false, p("a")), Some(p("a")));
    assert_eq!(gate.submit(false, false, p("a")), None);
    assert!(gate.holding());
    // A second one is refused, even when idle.
    assert_eq!(gate.submit(true, false, p("b")), None);
    assert_eq!(gate.release(false), None);
    assert_eq!(gate.release(true), Some(p("a")));
    assert!(!gate.holding());
}

#[test]
fn quitting_drops_only_what_may_be_dropped() {
    let mut gate: Gate<u8> = Gate::default();
    gate.submit(false, false, 1);
    gate.drop_droppable();
    assert_eq!(gate.release(true), Some(1));
    gate.submit(false, true, 2);
    gate.drop_droppable();
    assert!(!gate.holding());
}

#[test]
fn a_long_wait_is_told_once() {
    let mut gate: Gate<u8> = Gate::default();
    let now = Instant::now();
    assert!(!gate.long_wait(now + WAIT_MESSAGE_AFTER * 2));
    gate.submit(false, false, 1);
    assert!(!gate.long_wait(now));
    let late = Instant::now() + WAIT_MESSAGE_AFTER;
    assert!(gate.long_wait(late));
    assert!(!gate.long_wait(late));
}

/// Every write waits for a go-ahead; the marks live in a list.
type Log = Arc<Mutex<Vec<(PathBuf, Option<Mark>)>>>;

struct Fake {
    go: Mutex<Receiver<()>>,
    log: Log,
    fails: PathBuf,
}

impl Disk for Fake {
    fn set(&self, path: &Path, mark: Option<Mark>, _: bool) -> Result<MarkChange, String> {
        let _ = self.go.lock().unwrap().recv();
        if path == p("panic") {
            panic!("boom");
        }
        if path == self.fails {
            return Err("disk full".into());
        }
        self.log.lock().unwrap().push((path.to_path_buf(), mark));
        Ok(MarkChange::Unchanged)
    }

    fn read(&self, _: &Path) -> Option<Mark> {
        REJ
    }

    fn undo(&self, _: &MarkRestore) -> Result<(), String> {
        Ok(())
    }
}

fn fake() -> (Writer, Sender<()>, Log) {
    let (go, rx) = channel();
    let log = Log::default();
    let writer = Writer::new(Box::new(Fake {
        go: Mutex::new(rx),
        log: Arc::clone(&log),
        fails: p("bad"),
    }));
    (writer, go, log)
}

/// A file report: path, request, mark on disk.
type FileReport = (PathBuf, u64, Option<Mark>);

/// The reports up to the end of `units` requests.
fn wait(writer: &mut Writer, units: usize) -> (Vec<FileReport>, Vec<Summary>) {
    let (mut files, mut done) = (Vec::new(), Vec::new());
    let start = Instant::now();
    while done.len() < units {
        assert!(start.elapsed() < Duration::from_secs(10), "writer stuck");
        for report in writer.poll() {
            match report {
                Report::File {
                    path,
                    request,
                    disk,
                } => files.push((path, request, disk)),
                Report::Unit(sum) => done.push(sum),
            }
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    (files, done)
}

#[test]
fn marking_again_before_the_write_starts_writes_only_the_last_state() {
    let (mut writer, go, log) = fake();
    writer.set(vec![(p("busy"), 1)], FAV, true);
    // Give the thread time to take "busy" in hand.
    std::thread::sleep(Duration::from_millis(30));
    writer.set(vec![(p("a"), 2), (p("b"), 3)], FAV, true);
    writer.set(vec![(p("a"), 4)], REJ, true);
    writer.set(vec![(p("busy"), 5)], None, true);
    for _ in 0..9 {
        go.send(()).unwrap();
    }
    let (_, done) = wait(&mut writer, 4);
    assert_eq!(done.len(), 4);
    assert_eq!(
        *log.lock().unwrap(),
        [
            (p("busy"), FAV),
            (p("b"), FAV),
            (p("a"), REJ),
            (p("busy"), None)
        ]
    );
}

#[test]
fn a_failure_reports_what_is_on_disk_and_the_first_reason() {
    let (mut writer, go, _) = fake();
    writer.set(
        vec![(p("bad"), 1), (p("panic"), 2), (p("good"), 3)],
        FAV,
        true,
    );
    for _ in 0..3 {
        go.send(()).unwrap();
    }
    let (files, done) = wait(&mut writer, 1);
    assert_eq!(
        files,
        [
            (p("bad"), 1, REJ),
            (p("panic"), 2, REJ),
            (p("good"), 3, FAV)
        ]
    );
    assert_eq!(done[0].failed, 2);
    assert_eq!(done[0].first_error.as_deref(), Some("disk full"));
    assert!(done[0].restores.is_empty());
}

#[test]
fn quitting_right_after_marking_writes_everything() {
    let (mut writer, go, log) = fake();
    writer.set((0..50).map(|i| (p(&i.to_string()), i)).collect(), FAV, true);
    for _ in 0..50 {
        go.send(()).unwrap();
    }
    writer.finish();
    assert_eq!(log.lock().unwrap().len(), 50);
}

fn jpeg(dir: &Path, name: &str) -> PathBuf {
    let path = dir.join(name);
    fs::write(
        &path,
        crate::files::lossless::tests::quadrants(16, 16, None),
    )
    .unwrap();
    path
}

#[test]
fn a_group_is_one_undo_and_our_stamps_are_followed() {
    let dir = test_dir("marks-writer");
    let a = jpeg(&dir, "a.jpg");
    let b = dir.join("b.png");
    fs::write(&b, b"png").unwrap();
    let original = fs::read(&a).unwrap();
    let before = stamp(&a).unwrap();
    let mut writer = Writer::new(Box::new(RealDisk { thumbs: None }));
    writer.set(vec![(a.clone(), 1), (b.clone(), 2)], FAV, true);
    let (_, mut done) = wait(&mut writer, 1);
    assert_eq!((done[0].changed, done[0].failed), (2, 0));
    assert_eq!(read_mark(&a), FAV);
    assert_eq!(read_mark(&b), FAV);
    // The new stamp is ours, and the old one leads to it.
    let after = stamp(&a).unwrap();
    assert!(writer.is_own(&a, Some(after)));
    assert_eq!(writer.carried(&a, before), Some(after));
    assert!(!writer.is_own(&b.with_extension("gif"), stamp(&b)));

    writer.undo(std::mem::take(&mut done[0].restores));
    let (files, done) = wait(&mut writer, 1);
    assert_eq!(files.len(), 2);
    assert!(done[0].undo);
    assert_eq!((done[0].changed, done[0].failed), (2, 0));
    assert_eq!(fs::read(&a).unwrap(), original);
    assert!(!sidecar_path(&b).exists());
    assert_eq!(writer.carried(&a, before), stamp(&a));
}

#[test]
fn an_outside_change_before_our_write_is_not_taken_for_ours() {
    let dir = test_dir("marks-outside");
    let a = jpeg(&dir, "a.jpg");
    let mut writer = Writer::new(Box::new(RealDisk { thumbs: None }));
    writer.set(vec![(a.clone(), 1)], FAV, true);
    wait(&mut writer, 1);
    let shown = stamp(&a).unwrap();
    // Another program appends to the file, then the user marks it again.
    let mut bytes = fs::read(&a).unwrap();
    bytes.extend_from_slice(b"more");
    fs::write(&a, bytes).unwrap();
    writer.set(vec![(a.clone(), 2)], REJ, true);
    wait(&mut writer, 1);
    assert_eq!(writer.carried(&a, shown), None);
    // A change after our write is not ours either.
    fs::write(&a, b"other").unwrap();
    assert!(!writer.is_own(&a, stamp(&a)));
    writer.forget(&a);
    assert_eq!(writer.carried(&a, shown), None);
}

#[test]
fn the_reader_answers_front_files_first_and_drops_an_old_folder() {
    let order = Arc::new(Mutex::new(Vec::new()));
    let (go, rx) = channel::<()>();
    let rx = Mutex::new(rx);
    let seen = Arc::clone(&order);
    let mut reader = Reader::new(
        Box::new(move |path, _| {
            let _ = rx.lock().unwrap().recv();
            seen.lock().unwrap().push(path.to_path_buf());
            FAV
        }),
        Arc::new(AtomicU64::new(7)),
    );
    reader.set_queue(vec![(p("old1"), None), (p("old2"), None)]);
    std::thread::sleep(Duration::from_millis(30));
    reader.new_folder();
    reader.set_queue(["a", "b", "c"].map(|n| (p(n), None)).to_vec());
    reader.first(&[p("c"), p("unknown")]);
    for _ in 0..4 {
        go.send(()).unwrap();
    }
    let mut answers = Vec::new();
    let start = Instant::now();
    while answers.len() < 3 {
        assert!(start.elapsed() < Duration::from_secs(10), "reader stuck");
        answers.extend(reader.poll());
        std::thread::sleep(Duration::from_millis(1));
    }
    // "old1" was in hand: read, but its answer belongs to the old folder.
    assert_eq!(*order.lock().unwrap(), ["old1", "c", "a", "b"].map(p));
    let paths: Vec<_> = answers.iter().map(|a| a.path.clone()).collect();
    assert_eq!(paths, ["c", "a", "b"].map(p));
    assert!(answers.iter().all(|a| a.started == 7 && a.mark == FAV));
}

#[test]
fn a_mark_key_takes_the_mark_off_only_if_all_have_it() {
    // One file: the same key removes, the other one switches.
    assert_eq!(toggled(Mark::Favourite, [None]), FAV);
    assert_eq!(toggled(Mark::Favourite, [FAV]), None);
    assert_eq!(toggled(Mark::Rejected, [FAV]), REJ);
    // A selection: all of them must have it. A file not read yet counts as unmarked.
    assert_eq!(toggled(Mark::Rejected, [REJ, REJ]), None);
    assert_eq!(toggled(Mark::Rejected, [REJ, None]), REJ);
    assert_eq!(toggled(Mark::Rejected, [REJ, FAV]), REJ);
    let store = Store::default();
    assert_eq!(toggled(Mark::Favourite, [store.mark(&p("unread"))]), FAV);
    // Program files take no mark.
    assert!(!markable(&p("a.exe")) && !markable(&p("notes.txt")));
    assert!(markable(&p("a.jpg")) && markable(&p("a.mp4")) && markable(&p("a.mp3")));
}

#[test]
fn only_a_new_mark_in_the_viewer_steps_on() {
    assert!(advances(true, false, FAV));
    assert!(advances(true, false, REJ));
    assert!(!advances(true, false, None));
    assert!(!advances(true, true, FAV));
    assert!(!advances(false, false, FAV));
}
