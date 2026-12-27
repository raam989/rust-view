use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;

fn wait(reach: &mut Reach, paths: &[PathBuf], want: &[State]) {
    let start = Instant::now();
    while reach.states(paths) != want {
        assert!(start.elapsed() < Duration::from_secs(10), "waited in vain");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn there_and_missing() {
    let mut reach = Reach::default();
    let paths = [std::env::temp_dir(), PathBuf::from("/no/such/place")];
    assert_eq!(reach.states(&paths), [State::Unknown, State::Unknown]);
    wait(&mut reach, &paths, &[State::There, State::Missing]);
}

#[test]
fn a_hanging_volume_holds_up_neither_the_caller_nor_the_others() {
    let release = Arc::new(Mutex::new(()));
    let held = release.lock().unwrap();
    let asked = Arc::new(AtomicUsize::new(0));
    let (gate, count) = (Arc::clone(&release), Arc::clone(&asked));
    let mut reach = Reach::with_probe(Arc::new(move |p: &Path| {
        if p.starts_with("/Volumes/dead") {
            count.fetch_add(1, Ordering::SeqCst);
            drop(gate.lock());
        }
        State::There
    }));
    let paths = [
        PathBuf::from("/Volumes").join("dead/a"),
        PathBuf::from("/Volumes").join("dead/b"),
        PathBuf::from("/Volumes").join("live/a"),
        PathBuf::from("/home/a"),
    ];
    let start = Instant::now();
    wait(
        &mut reach,
        &paths,
        &[State::Unknown, State::Unknown, State::There, State::There],
    );
    for _ in 0..50 {
        reach.states(&paths);
    }
    // One thread waits for the dead drive, however often the list is drawn.
    assert_eq!(asked.load(Ordering::SeqCst), 1);
    assert!(start.elapsed() < Duration::from_secs(5));
    drop(held);
    wait(&mut reach, &paths, &[State::There; 4]);
}
