//! Decodes images on a small pool of background threads and hands the results to the UI.
//!
//! Urgent requests (the image the user wants now) go to the front of the queue,
//! prefetch requests to the back. A new prefetch list replaces the old queued one.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex};

use crate::decode::animation::{self, Frame};
use crate::decode::{self, DecodeError, Orientation};
use crate::viewer::texture_pixels;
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
    /// The byte limit of the pair, if it made the result smaller.
    pub held_at: Option<usize>,
    pub result: Result<Prepared, DecodeError>,
}

/// A message from the decoding threads.
pub enum Done {
    Image(Loaded),
    /// Every frame of an animated image, sent after its `Image` (the first frame).
    Animation {
        path: PathBuf,
        frames: Vec<Frame>,
        /// There are more frames than these: the memory limit cut the animation.
        cut: bool,
    },
    /// The file got another name while it was being read: the result may belong to either
    /// file and was thrown away. The caller may ask again.
    Stale {
        path: PathBuf,
        kind: Kind,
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

/// Two pictures shown side by side.
#[derive(Clone)]
struct Pair {
    paths: [PathBuf; 2],
    /// Largest texture size of each, in bytes (see `ShownImage::memory_bytes`).
    max_bytes: usize,
}

#[derive(Default)]
struct Queue {
    jobs: VecDeque<Job>,
    /// Jobs being decoded right now.
    running: HashSet<(PathBuf, Kind)>,
    /// Full / frames jobs dropped from the queue before they started (see `take_dropped`).
    dropped: Vec<(PathBuf, Kind)>,
    /// Set while two pictures are compared.
    pair: Option<Pair>,
    /// Counts the renames; a job remembers the count it was started at.
    renames: u64,
    /// Names that changed hands, with the count then: what started earlier is stale.
    renamed: HashMap<PathBuf, u64>,
}

impl Queue {
    /// Both paths are pictures on screen.
    fn companions(&self, a: &Path, b: &Path) -> bool {
        self.pair
            .as_ref()
            .is_some_and(|p| p.paths.iter().any(|x| x == a) && p.paths.iter().any(|x| x == b))
    }

    /// The first job that may start now, marked as running, with its byte limit. With a
    /// pair only one full decode runs at a time, so that the peak memory does not double.
    fn take(&mut self) -> Option<(Job, Option<usize>, u64)> {
        let full_running =
            self.pair.is_some() && self.running.iter().any(|(_, k)| *k == Kind::Full);
        let next = self
            .jobs
            .iter()
            .position(|j| !(full_running && j.kind == Kind::Full))?;
        let job = self.jobs.remove(next)?;
        self.running.insert((job.path.clone(), job.kind));
        let limit = self
            .pair
            .as_ref()
            .filter(|p| p.paths.contains(&job.path))
            .map(|p| p.max_bytes);
        Some((job, limit, self.renames))
    }

    /// `job` is over. True if a job that had to wait for it may start now.
    fn finish(&mut self, path: PathBuf, kind: Kind) -> bool {
        self.running.remove(&(path, kind));
        kind == Kind::Full && self.jobs.iter().any(|j| j.kind == Kind::Full)
    }
}

pub struct Loader {
    handle: LoaderHandle,
    /// What was done, of which job, started at which count of renames.
    rx: Receiver<(Done, PathBuf, Kind, u64)>,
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
        let q = self.handle.lock();
        self.rx
            .try_iter()
            .map(|(done, path, kind, started)| {
                if q.renamed.get(&path).is_some_and(|&at| started < at) {
                    Done::Stale { path, kind }
                } else {
                    done
                }
            })
            .collect()
    }
}

impl LoaderHandle {
    fn lock(&self) -> std::sync::MutexGuard<'_, Queue> {
        self.shared.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The two pictures shown side by side, each held to `max_bytes` of texture; None for
    /// one picture. Set it before requesting them: requests of either then no longer drop
    /// those of the other.
    pub fn set_pair(&self, pair: Option<([PathBuf; 2], usize)>) {
        self.lock().pair = pair.map(|(paths, max_bytes)| Pair { paths, max_bytes });
        // A full decode may have been waiting for its turn.
        self.shared.1.notify_all();
    }

    /// Files got new names (call it after the renaming, with the old and the new ones):
    /// decodes of these names that already run may have read the other file.
    pub fn names_changed<'a>(&self, paths: impl IntoIterator<Item = &'a PathBuf>) {
        let mut q = self.lock();
        q.renames += 1;
        let now = q.renames;
        q.renamed
            .extend(paths.into_iter().map(|p| (p.clone(), now)));
    }

    /// The paths of the pair, for tests.
    #[cfg(test)]
    pub fn pair_paths(&self) -> Option<[PathBuf; 2]> {
        self.lock().pair.as_ref().map(|p| p.paths.clone())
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
        let mut jobs = std::mem::take(&mut q.jobs);
        jobs.retain(|j| {
            let keep = q.companions(&j.path, &job.path)
                || match j.kind {
                    Kind::Image => j.prefetch || job.kind == Kind::Full,
                    Kind::Full | Kind::Frames { .. } => j.path == job.path,
                };
            if !keep && j.kind != Kind::Image {
                dropped.push((j.path.clone(), j.kind));
            }
            keep
        });
        q.jobs = jobs;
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

fn worker(
    shared: &(Mutex<Queue>, Condvar),
    tx: &Sender<(Done, PathBuf, Kind, u64)>,
    target: Option<[usize; 2]>,
) {
    loop {
        let (job, max_bytes, started) = {
            let mut q = shared.0.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if let Some(taken) = q.take() {
                    break taken;
                }
                q = shared.1.wait(q).unwrap_or_else(|e| e.into_inner());
            }
        };
        let done = match job.kind {
            Kind::Frames { max_bytes } => {
                decode_animation(&job.path, max_bytes).map(|a| Done::Animation {
                    path: job.path.clone(),
                    frames: a.frames,
                    cut: a.cut,
                })
            }
            kind => {
                let target = if kind == Kind::Full { None } else { target };
                let (result, held) = match prepare(&job.path, target, max_bytes) {
                    Ok((prepared, held)) => (Ok(prepared), held),
                    Err(e) => (Err(e), false),
                };
                Some(Done::Image(Loaded {
                    path: job.path.clone(),
                    full: kind == Kind::Full,
                    held_at: max_bytes.filter(|_| held),
                    result,
                }))
            }
        };
        let wakes_another = shared
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .finish(job.path.clone(), job.kind);
        if wakes_another {
            shared.1.notify_all();
        }
        // The UI is gone (app closing): stop the thread.
        if let Some(done) = done {
            if tx.send((done, job.path, job.kind, started)).is_err() {
                return;
            }
            crate::wake::wake();
        }
    }
}

/// The frames of an animated file, or None if it has only one frame or failed.
fn decode_animation(path: &Path, max_bytes: usize) -> Option<animation::Animation> {
    let start = std::time::Instant::now();
    let bytes = std::fs::read(path).ok()?;
    match animation::decode_frames(&bytes, max_bytes) {
        Ok(a) if a.frames.len() > 1 || a.cut => {
            log::info!(
                "animation {}: {} frames in {:.1} ms",
                path.display(),
                a.frames.len(),
                start.elapsed().as_secs_f64() * 1000.0
            );
            Some(a)
        }
        Ok(_) => None,
        Err(e) => {
            log::warn!("animation failed {}: {e:?}", path.display());
            None
        }
    }
}

/// Decodes and tiles `path`, held to `max_bytes` of texture if given. The flag says that
/// the limit made it smaller.
fn prepare(
    path: &Path,
    target: Option<[usize; 2]>,
    max_bytes: Option<usize>,
) -> Result<(Prepared, bool), DecodeError> {
    let max_pixels = max_bytes.map(texture_pixels);
    let result = decode::decode_within(path, target, max_pixels).map(|(img, held)| {
        log::info!(
            "decoded {} {}x{} (of {}x{}) in {:.1} ms",
            path.display(),
            img.image.width(),
            img.image.height(),
            img.original_size[0],
            img.original_size[1],
            img.decode_ms
        );
        let prepared = Prepared {
            texture_width: img.image.width(),
            may_animate: img.animation_source.is_some(),
            tiles: tiles::split(img.image, tiles::MAX_TILE_SIDE),
            original_size: img.original_size,
            orientation: img.orientation,
            format: img.format,
            has_alpha: img.has_alpha,
            file_size: img.file_size,
            refinable: img.refinable,
        };
        (prepared, held)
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

    fn paired(a: &str, b: &str) -> LoaderHandle {
        let h = idle();
        h.set_pair(Some(([a.into(), b.into()], 1000)));
        h
    }

    fn take(h: &LoaderHandle) -> Option<(String, Kind)> {
        let (job, ..) = h.lock().take()?;
        Some((job.path.display().to_string(), job.kind))
    }

    #[test]
    fn neither_of_a_pair_drops_the_requests_of_the_other() {
        let h = paired("a", "b");
        h.request_full("a".into());
        h.request_full("b".into());
        h.request("a".into());
        h.request("b".into());
        assert_eq!(kinds(&h).len(), 4);
        assert!(h.take_dropped().is_empty());
        // Paging one side: the pair is set first, the old picture's requests go.
        h.set_pair(Some((["c".into(), "b".into()], 1000)));
        h.request("c".into());
        assert_eq!(
            kinds(&h),
            vec![
                ("c".into(), Kind::Image),
                ("b".into(), Kind::Image),
                ("b".into(), Kind::Full)
            ]
        );
        assert_eq!(h.take_dropped(), vec![("a".into(), Kind::Full)]);
        // Back to one picture.
        h.set_pair(None);
        h.request("c".into());
        assert_eq!(kinds(&h), vec![("c".into(), Kind::Image)]);
    }

    #[test]
    fn one_full_decode_at_a_time_for_a_pair_without_holding_up_images() {
        let h = paired("a", "b");
        h.request_full("a".into());
        h.request_full("b".into());
        assert_eq!(take(&h), Some(("b".into(), Kind::Full)));
        assert_eq!(take(&h), None);
        h.request("a".into());
        assert_eq!(take(&h), Some(("a".into(), Kind::Image)));
        assert!(!h.lock().finish("a".into(), Kind::Image));
        assert!(h.lock().finish("b".into(), Kind::Full));
        assert_eq!(take(&h), Some(("a".into(), Kind::Full)));
    }

    #[test]
    fn a_result_read_before_a_rename_is_stale() {
        let (tx, rx) = channel();
        let loader = Loader { handle: idle(), rx };
        let finish = |path: &str, started: u64| {
            let loaded = Loaded {
                path: path.into(),
                full: false,
                held_at: None,
                result: Err(DecodeError::NotFound),
            };
            tx.send((Done::Image(loaded), path.into(), Kind::Image, started))
                .unwrap();
        };
        loader.request("a".into());
        let before = loader.lock().take().unwrap().2;
        loader.names_changed(&["a".into(), "b".into()]);
        loader.lock().finish("a".into(), Kind::Image);
        loader.request("a".into());
        let after = loader.lock().take().unwrap().2;
        finish("a", before);
        finish("c", before);
        finish("a", after);
        let stale: Vec<bool> = loader
            .poll()
            .iter()
            .map(|d| matches!(d, Done::Stale { .. }))
            .collect();
        assert_eq!(stale, [true, false, false]);
    }

    #[test]
    fn a_single_picture_is_not_held_back() {
        let h = idle();
        h.request_full("a".into());
        assert!(take(&h).is_some());
        // As before: a second full decode may run beside it.
        h.request_full("b".into());
        assert!(take(&h).is_some());
    }

    #[test]
    fn a_waiting_full_decode_runs_after_the_first_on_real_threads() {
        let dir = std::env::temp_dir().join(format!("rv-pair-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let paths = ["a.png", "b.png"].map(|n| dir.join(n));
        for path in &paths {
            image::RgbaImage::new(200, 100).save(path).unwrap();
        }
        let loader = Loader::new(None);
        // 100 x 50 pixels at most.
        loader.set_pair(Some((paths.clone(), 100 * 50 * 16 / 3 + 16)));
        for path in &paths {
            loader.request_full(path.clone());
        }
        let mut widths = Vec::new();
        for _ in 0..2 {
            let done = loader.rx.recv_timeout(std::time::Duration::from_secs(10));
            let Ok((Done::Image(loaded), ..)) = done else {
                panic!("a full decode did not arrive");
            };
            assert!(loaded.held_at.is_some());
            widths.push(loaded.result.map(|p| p.texture_width).unwrap());
        }
        assert_eq!(widths, [100, 100]);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
