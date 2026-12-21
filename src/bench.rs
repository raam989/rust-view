//! Startup timing for `--bench`.

use std::time::{Duration, Instant};

/// Collects named time marks measured from process `main()`.
pub struct Bench {
    start: Instant,
    marks: Vec<(&'static str, Duration)>,
    /// `--bench-paging N`: page forward N times after the first image.
    pub paging: usize,
}

impl Bench {
    pub fn start() -> Self {
        Self {
            start: Instant::now(),
            marks: Vec::new(),
            paging: 0,
        }
    }

    /// Records the time elapsed since start under `name`.
    pub fn mark(&mut self, name: &'static str) {
        self.marks.push((name, self.start.elapsed()));
    }

    /// Records a value that is not a time since start (e.g. a paging time), in ms.
    pub fn extra(&mut self, name: &'static str, ms: f64) {
        self.marks
            .push((name, Duration::from_secs_f64(ms / 1000.0)));
    }

    /// Prints all marks as one machine-readable line to stdout.
    pub fn report(&self) {
        let parts: Vec<String> = self
            .marks
            .iter()
            .map(|(name, d)| format!("{name}={:.1}", d.as_secs_f64() * 1000.0))
            .collect();
        println!("BENCH {}", parts.join(" "));
    }
}
