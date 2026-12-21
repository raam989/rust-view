//! Decodes images on a small pool of background threads and hands the results to the UI.
//!
//! Urgent requests (the image the user wants now) go to the front of the queue,
//! prefetch requests to the back. A new prefetch list replaces the old queued one.

use std::collections::{HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex};

use crate::decode::animation::{self, Frame};
use crate::decode::{self, DecodeError, Orientation};
use crate::viewer::tiles::{self, TilePixels};

/// Number of decoding threads.
const WORKERS: usize = 3;

/// A decoded image, already cut into GPU-sized tiles (done here, off the UI thread).
pub struct Prepared {
    pub tiles: Vec<TilePixels>,
    /// Width of the decoded (possibly reduced) image, in pixels.
    pub texture_width: usize,
    pub original_size: [usize; 2],
    pub orientation: Orientation,
    pub format: &'static str,
    pub has_alpha: bool,
    pub file_size: u64,
    /// A sharper decode can be requested for zooming in.
    pub refinable: bool,
    /// The file may have several frames (GIF, APNG, animated WebP): the frames are only
    /// decoded (`Loader::request_frames`) once the image is shown.
    pub may_animate: bool,
}

/// A finished decode.
pub struct Loaded {
    pub path: PathBuf,
    /// True if decoded at full resolution on request (for zooming in).
    pub full: bool,
    pub result: Result<Prepared, DecodeError>,
}

/// A message from the decoding threads.
pub enum Done {
    Image(Loaded),
    /// Every frame of an animated image, sent after its `Image` (the first frame).
    Animation {
        path: PathBuf,
        frames: Vec<Frame>,
    },
}

/// What a job decodes.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Kind {
    /// The image reduced to the screen size where possible.
    Image,
    /// Full resolution, for zooming in.
    Full,
    /// Every frame of an animation, up to `max_bytes` of pixels.
    Frames { max_bytes: usize },
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct Job {
    path: PathBuf,
    kind: Kind,
    prefetch: bool,
}

#[derive(Default)]
struct Queue {
    jobs: VecDeque<Job>,
    /// Jobs being decoded right now.
    running: HashSet<(PathBuf, Kind)>,
    /// Full / frames jobs dropped from the queue before they started (see `take_dropped`).
    dropped: Vec<(PathBuf, Kind)>,
}

pub struct Loader {
    handle: LoaderHandle,
    rx: Receiver<Done>,
}

/// The request side of the loader: cheap to clone, usable from any thread (the macOS open
/// handler starts a decode through it before the window exists).
#[derive(Clone)]
pub struct LoaderHandle {
    shared: Arc<(Mutex<Queue>, Condvar)>,
}

impl std::ops::Deref for Loader {
    type Target = LoaderHandle;
    fn deref(&self) -> &LoaderHandle {
        &self.handle
    }
}

impl Loader {
    /// `target`: screen size in physical pixels, for reduced JPEG decoding.
    pub fn new(target: Option<[usize; 2]>) -> Self {
        let (tx, rx) = channel();
        let shared = Arc::new((Mutex::new(Queue::default()), Condvar::new()));
        for _ in 0..WORKERS {
            let shared = Arc::clone(&shared);
            let tx = tx.clone();
            std::thread::spawn(move || worker(&shared, &tx, target));
        }
        Self {
            handle: LoaderHandle { shared },
            rx,
        }
    }

    /// Finished decodes since the last call.
    pub fn poll(&self) -> Vec<Done> {
        self.rx.try_iter().collect()
    }
}

impl LoaderHandle {
    fn lock(&self) -> std::sync::MutexGuard<'_, Queue> {
        self.shared.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Decodes `path` as soon as possible (reduced to the screen size where possible).
    pub fn request(&self, path: PathBuf) {
        self.urgent(Job {
            path,
            kind: Kind::Image,
            prefetch: false,
        });
    }

    /// Full resolution decode, needed when zooming in beyond the reduced size.
    pub fn request_full(&self, path: PathBuf) {
        self.urgent(Job {
            path,
            kind: Kind::Full,
            prefetch: false,
        });
    }

    /// Decodes the frames of the animated image on screen, after everything urgent.
    pub fn request_frames(&self, path: PathBuf, max_bytes: usize) {
        let mut q = self.lock();
        let kind = Kind::Frames { max_bytes };
        if q.running.contains(&(path.clone(), kind))
            || q.jobs.iter().any(|j| j.path == path && j.kind == kind)
        {
            return;
        }
        q.jobs.push_back(Job {
            path,
            kind,
            prefetch: false,
        });
        self.shared.1.notify_one();
    }

    fn urgent(&self, job: Job) {
        let mut q = self.lock();
        if q.running.contains(&(job.path.clone(), job.kind)) {
            return;
        }
        let mut dropped = Vec::new();
        q.jobs.retain(|j| {
            let keep = match j.kind {
                Kind::Image => j.prefetch || job.kind == Kind::Full,
                Kind::Full | Kind::Frames { .. } => j.path == job.path,
            };
            if !keep && j.kind != Kind::Image {
                dropped.push((j.path.clone(), j.kind));
            }
            keep
        });
        q.dropped.extend(dropped);
        q.jobs
            .retain(|j| !(j.path == job.path && j.kind == job.kind));
        q.jobs.push_front(job);
        self.shared.1.notify_one();
    }

    /// Replaces the queued prefetch jobs with `paths` (in priority order).
    pub fn prefetch(&self, paths: Vec<PathBuf>) {
        let mut q = self.lock();
        q.jobs.retain(|j| !j.prefetch);
        for path in paths {
            let busy = q.running.contains(&(path.clone(), Kind::Image))
                || q.jobs
                    .iter()
                    .any(|j| j.path == path && j.kind == Kind::Image);
            if !busy {
                q.jobs.push_back(Job {
                    path,
                    kind: Kind::Image,
                    prefetch: true,
                });
            }
        }
        self.shared.1.notify_all();
    }

    /// Full / frames jobs dropped before they started: the caller may ask again later.
    pub fn take_dropped(&self) -> Vec<(PathBuf, Kind)> {
        std::mem::take(&mut self.lock().dropped)
    }
}

fn worker(shared: &(Mutex<Queue>, Condvar), tx: &Sender<Done>, target: Option<[usize; 2]>) {
    loop {
        let job = {
            let mut q = shared.0.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if let Some(job) = q.jobs.pop_front() {
                    q.running.insert((job.path.clone(), job.kind));
                    break job;
                }
                q = shared.1.wait(q).unwrap_or_else(|e| e.into_inner());
            }
        };
        let done = match job.kind {
            Kind::Frames { max_bytes } => {
                decode_animation(&job.path, max_bytes).map(|frames| Done::Animation {
                    path: job.path.clone(),
                    frames,
                })
            }
            kind => Some(Done::Image(Loaded {
                path: job.path.clone(),
                full: kind == Kind::Full,
                result: prepare(&job.path, if kind == Kind::Full { None } else { target }),
            })),
        };
        shared
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .running
            .remove(&(job.path, job.kind));
        // The UI is gone (app closing): stop the thread.
        if let Some(done) = done {
            if tx.send(done).is_err() {
                return;
            }
            crate::wake::wake();
        }
    }
}

/// The frames of an animated file, or None if it has only one frame or failed.
fn decode_animation(path: &std::path::Path, max_bytes: usize) -> Option<Vec<Frame>> {
    let start = std::time::Instant::now();
    let bytes = std::fs::read(path).ok()?;
    match animation::decode_frames(&bytes, max_bytes) {
        Ok(frames) if frames.len() > 1 => {
            log::info!(
                "animation {}: {} frames in {:.1} ms",
                path.display(),
                frames.len(),
                start.elapsed().as_secs_f64() * 1000.0
            );
            Some(frames)
        }
        Ok(_) => None,
        Err(e) => {
            log::warn!("animation failed {}: {e:?}", path.display());
            None
        }
    }
}

/// Decodes and tiles `path`.
fn prepare(path: &std::path::Path, target: Option<[usize; 2]>) -> Result<Prepared, DecodeError> {
    let result = decode::decode(path, target).map(|img| {
        log::info!(
            "decoded {} {}x{} (of {}x{}) in {:.1} ms",
            path.display(),
            img.image.width(),
            img.image.height(),
            img.original_size[0],
            img.original_size[1],
            img.decode_ms
        );
        Prepared {
            texture_width: img.image.width(),
            may_animate: img.animation_source.is_some(),
            tiles: tiles::split(img.image, tiles::MAX_TILE_SIDE),
            original_size: img.original_size,
            orientation: img.orientation,
            format: img.format,
            has_alpha: img.has_alpha,
            file_size: img.file_size,
            refinable: img.refinable,
        }
    });
    if let Err(e) = &result {
        log::warn!("decode failed {}: {e:?}", path.display());
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A handle without worker threads: the jobs stay queued and can be inspected.
    fn idle() -> LoaderHandle {
        LoaderHandle {
            shared: Arc::new((Mutex::new(Queue::default()), Condvar::new())),
        }
    }

    fn kinds(h: &LoaderHandle) -> Vec<(String, Kind)> {
        h.lock()
            .jobs
            .iter()
            .map(|j| (j.path.display().to_string(), j.kind))
            .collect()
    }

    #[test]
    fn paging_away_drops_queued_full_and_frames_jobs_of_other_images() {
        let h = idle();
        h.request_full("a".into());
        h.request_frames("a".into(), 1000);
        h.request("b".into());
        assert_eq!(kinds(&h), vec![("b".into(), Kind::Image)]);
        let mut dropped = h.take_dropped();
        dropped.sort_by_key(|(_, k)| matches!(k, Kind::Frames { .. }));
        assert_eq!(
            dropped,
            vec![
                ("a".into(), Kind::Full),
                ("a".into(), Kind::Frames { max_bytes: 1000 })
            ]
        );
        assert!(h.take_dropped().is_empty());
    }

    #[test]
    fn the_shown_images_own_full_and_frames_jobs_stay() {
        let h = idle();
        h.request_frames("a".into(), 1000);
        h.request_full("a".into());
        h.request("a".into());
        assert_eq!(kinds(&h).len(), 3);
        assert!(h.take_dropped().is_empty());
    }
}
