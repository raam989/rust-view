//! Whether remembered places are still there. Asked only for a list on screen, on a
//! background thread per volume: a drive that hangs holds up neither the window nor the
//! other drives, and never has more than one thread waiting for it.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

/// An answer is believed this long, then the place is asked again.
pub const FRESH: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// Not answered yet.
    Unknown,
    There,
    Missing,
}

type Probe = Arc<dyn Fn(&Path) -> State + Send + Sync>;

enum Msg {
    Answer(PathBuf, State),
    VolumeDone(PathBuf),
}

pub struct Reach {
    probe: Probe,
    known: HashMap<PathBuf, (State, Instant)>,
    /// Volumes with a thread still asking.
    busy: HashSet<PathBuf>,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
}

fn exists(path: &Path) -> State {
    match std::fs::metadata(path) {
        Ok(_) => State::There,
        // Something is there, we are only not told about it.
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => State::There,
        Err(_) => State::Missing,
    }
}

impl Default for Reach {
    fn default() -> Self {
        Self::with_probe(Arc::new(exists))
    }
}

impl Reach {
    pub fn with_probe(probe: Probe) -> Self {
        let (tx, rx) = channel();
        Self {
            probe,
            known: HashMap::new(),
            busy: HashSet::new(),
            tx,
            rx,
        }
    }

    /// What is known about `paths` right now, in the same order; what is old or was never
    /// asked is asked in the background (the window is woken when answers arrive).
    pub fn states(&mut self, paths: &[PathBuf]) -> Vec<State> {
        self.receive();
        let mut ask: HashMap<PathBuf, Vec<PathBuf>> = HashMap::new();
        for path in paths {
            let fresh = self
                .known
                .get(path)
                .is_some_and(|(_, at)| at.elapsed() < FRESH);
            let volume = crate::platform::volume_of(path);
            if !fresh && !self.busy.contains(&volume) {
                ask.entry(volume).or_default().push(path.clone());
            }
        }
        for (volume, paths) in ask {
            self.busy.insert(volume.clone());
            let (probe, tx) = (Arc::clone(&self.probe), self.tx.clone());
            std::thread::spawn(move || {
                for path in paths {
                    let state = probe(&path);
                    let _ = tx.send(Msg::Answer(path, state));
                    crate::wake::wake();
                }
                let _ = tx.send(Msg::VolumeDone(volume));
                crate::wake::wake();
            });
        }
        // An old answer stays on show while it is asked again.
        paths
            .iter()
            .map(|p| self.known.get(p).map_or(State::Unknown, |k| k.0))
            .collect()
    }

    /// The last answer about `path`; asks nothing.
    pub fn known(&self, path: &Path) -> State {
        self.known.get(path).map_or(State::Unknown, |k| k.0)
    }

    /// Takes the answers that have arrived.
    pub fn receive(&mut self) {
        for msg in self.rx.try_iter() {
            match msg {
                Msg::Answer(path, state) => {
                    self.known.insert(path, (state, Instant::now()));
                }
                Msg::VolumeDone(volume) => {
                    self.busy.remove(&volume);
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "reach_tests.rs"]
mod tests;
