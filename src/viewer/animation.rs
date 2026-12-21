//! Playing an animation: which frame is on screen and when the next one comes.

use crate::decode::animation::Frame;

pub struct Playback {
    pub frames: Vec<Frame>,
    /// Index of the frame on screen.
    pub index: usize,
    pub paused: bool,
    /// Time (egui seconds) when the next frame is due.
    next_at: f64,
}

impl Playback {
    pub fn new(frames: Vec<Frame>) -> Self {
        Self {
            frames,
            index: 0,
            paused: false,
            next_at: f64::NEG_INFINITY,
        }
    }

    /// Memory held by the frames.
    pub fn bytes(&self) -> usize {
        self.frames
            .iter()
            .map(|f| f.image.width() * f.image.height() * 4)
            .sum()
    }

    /// Moves to the frame due at `now`. Returns true if the frame changed.
    pub fn advance(&mut self, now: f64) -> bool {
        if self.paused {
            return false;
        }
        if self.next_at == f64::NEG_INFINITY {
            self.next_at = now + self.delay();
            return false;
        }
        if now < self.next_at {
            return false;
        }
        self.index = (self.index + 1) % self.frames.len();
        self.next_at = if now - self.next_at > 1.0 {
            now + self.delay()
        } else {
            self.next_at + self.delay()
        };
        true
    }

    /// Seconds until the next frame, or None when paused.
    pub fn wait(&self, now: f64) -> Option<f64> {
        (!self.paused).then(|| (self.next_at - now).max(0.0))
    }

    pub fn toggle_pause(&mut self, now: f64) {
        self.paused = !self.paused;
        if !self.paused {
            self.next_at = now + self.delay();
        }
    }

    /// Steps one frame forward (+1) or back (-1) and pauses.
    pub fn step(&mut self, delta: isize) {
        self.paused = true;
        let n = self.frames.len() as isize;
        self.index = (self.index as isize + delta).rem_euclid(n) as usize;
    }

    fn delay(&self) -> f64 {
        self.frames[self.index].delay_ms as f64 / 1000.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::ColorImage;
    use std::sync::Arc;

    fn playback(delays: &[u32]) -> Playback {
        Playback::new(
            delays
                .iter()
                .map(|&delay_ms| Frame {
                    image: Arc::new(ColorImage::filled([1, 1], Default::default())),
                    delay_ms,
                })
                .collect(),
        )
    }

    #[test]
    fn frames_follow_their_delays() {
        let mut p = playback(&[100, 200]);
        assert!(!p.advance(0.0)); // first draw starts the clock
        assert!(!p.advance(0.05));
        assert!(p.advance(0.1));
        assert_eq!(p.index, 1);
        assert!(!p.advance(0.25));
        assert!(p.advance(0.31));
        assert_eq!(p.index, 0); // loops
    }

    #[test]
    fn long_gap_does_not_fast_forward() {
        let mut p = playback(&[100, 100, 100]);
        p.advance(0.0);
        assert!(p.advance(10.0));
        assert_eq!(p.index, 1);
        assert!(!p.advance(10.05));
    }

    #[test]
    fn pause_and_step() {
        let mut p = playback(&[100, 100, 100]);
        p.advance(0.0);
        p.step(-1);
        assert!(p.paused);
        assert_eq!(p.index, 2);
        assert!(!p.advance(5.0));
        assert_eq!(p.wait(5.0), None);
        p.toggle_pause(5.0);
        assert!(p.advance(5.1));
        assert_eq!(p.index, 0);
    }
}
