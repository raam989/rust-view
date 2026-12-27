//! Playing an animation: which frame is on screen and when the next one comes.

use crate::decode::animation::Frame;

/// The playback speeds on offer, slowest first (animations now, videos later).
pub const SPEEDS: [f64; 8] = [0.1, 0.25, 0.5, 0.75, 1.0, 1.5, 2.0, 4.0];

/// The next faster (`delta` > 0) or slower (< 0) speed of the list; stays at its ends.
pub fn step_speed(speed: f64, delta: i32) -> f64 {
    let next = match delta.signum() {
        1 => SPEEDS.iter().find(|&&s| s > speed),
        -1 => SPEEDS.iter().rev().find(|&&s| s < speed),
        _ => None,
    };
    next.copied().unwrap_or(speed)
}

pub struct Playback {
    pub frames: Vec<Frame>,
    /// Index of the frame on screen.
    pub index: usize,
    pub paused: bool,
    /// Start again after the last frame.
    pub looping: bool,
    /// 1.0 is the file's own tempo.
    speed: f64,
    /// The frame slider is being dragged: the clock stands, `paused` stays as it was.
    scrubbing: bool,
    /// Time (egui seconds) when the next frame is due.
    next_at: f64,
}

impl Playback {
    pub fn new(frames: Vec<Frame>) -> Self {
        Self {
            frames,
            index: 0,
            paused: false,
            looping: true,
            speed: 1.0,
            scrubbing: false,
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

    pub fn speed(&self) -> f64 {
        self.speed
    }

    /// Changes the tempo; what is left of the running frame gets shorter or longer with it.
    pub fn set_speed(&mut self, speed: f64, now: f64) {
        if !self.paused && !self.scrubbing && self.next_at.is_finite() && self.next_at > now {
            self.next_at = now + (self.next_at - now) * self.speed / speed;
        }
        self.speed = speed;
    }

    /// The image comes on screen (again): normal speed, looping. The frame and the pause stay.
    pub fn reset_for_show(&mut self, now: f64) {
        self.set_scrubbing(false, now);
        self.set_speed(1.0, now);
        self.looping = true;
    }

    /// Moves to the frame due at `now`. Returns true if the frame changed.
    pub fn advance(&mut self, now: f64) -> bool {
        if self.paused || self.scrubbing {
            return false;
        }
        if self.next_at == f64::NEG_INFINITY {
            self.next_at = now + self.delay();
            return false;
        }
        if now < self.next_at {
            return false;
        }
        let start = self.index;
        let last = self.frames.len() - 1;
        let far_behind = now - self.next_at > 1.0;
        loop {
            if !self.looping && self.index == last {
                self.paused = true;
                break;
            }
            self.index = (self.index + 1) % self.frames.len();
            if !self.looping && self.index == last {
                self.paused = true;
                break;
            }
            if far_behind {
                self.next_at = now + self.delay();
                break;
            }
            self.next_at += self.delay();
            if self.next_at > now {
                break;
            }
        }
        self.index != start
    }

    /// Seconds until the next frame, or None when nothing moves.
    pub fn wait(&self, now: f64) -> Option<f64> {
        (!self.paused && !self.scrubbing).then(|| (self.next_at - now).max(0.0))
    }

    /// Play / pause. Play on the last frame without looping starts from the beginning.
    pub fn toggle_pause(&mut self, now: f64) {
        self.paused = !self.paused;
        if !self.paused {
            if !self.looping && self.index + 1 == self.frames.len() {
                self.index = 0;
            }
            self.next_at = now + self.delay();
        }
    }

    /// Shows frame `index` (the last one if it is past the end).
    pub fn seek(&mut self, index: usize) {
        self.index = index.min(self.frames.len() - 1);
    }

    pub fn scrubbing(&self) -> bool {
        self.scrubbing
    }

    /// The frame slider was grabbed or let go; on release the clock starts again.
    pub fn set_scrubbing(&mut self, on: bool, now: f64) {
        if self.scrubbing && !on {
            self.next_at = now + self.delay();
        }
        self.scrubbing = on;
    }

    /// Steps one frame forward (+1) or back (-1) and pauses.
    pub fn step(&mut self, delta: isize) {
        self.paused = true;
        let n = self.frames.len() as isize;
        self.index = (self.index as isize + delta).rem_euclid(n) as usize;
    }

    /// How long the current frame stays at the current speed (never zero).
    fn delay(&self) -> f64 {
        f64::from(self.frames[self.index].delay_ms.max(1)) / 1000.0 / self.speed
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

    fn near(a: Option<f64>, b: f64) -> bool {
        a.is_some_and(|a| (a - b).abs() < 1e-9)
    }

    #[test]
    fn speed_list_steps_and_stops_at_its_ends() {
        assert_eq!(step_speed(1.0, 1), 1.5);
        assert_eq!(step_speed(1.0, -1), 0.75);
        assert_eq!(step_speed(4.0, 1), 4.0);
        assert_eq!(step_speed(0.1, -1), 0.1);
        assert_eq!(step_speed(1.0, 0), 1.0);
        // A value between two entries goes to the neighbour.
        assert_eq!(step_speed(1.2, 1), 1.5);
        assert_eq!(step_speed(1.2, -1), 1.0);
    }

    #[test]
    fn slow_motion_holds_the_frames_longer() {
        let mut p = playback(&[100, 100]);
        p.set_speed(0.25, 0.0);
        p.advance(0.0);
        assert!(near(p.wait(0.0), 0.4));
        assert!(!p.advance(0.39));
        assert!(p.advance(0.41));
    }

    #[test]
    fn fast_playback_skips_overdue_frames() {
        let mut p = playback(&[20; 10]);
        p.set_speed(4.0, 0.0); // 5 ms a frame
        p.advance(0.0);
        assert!(p.advance(0.0171));
        assert_eq!(p.index, 3);
        assert!(p.wait(0.0171).unwrap() <= 0.005);
        // The tempo is kept: the clock did not restart at the late draw.
        assert!(p.advance(0.0201));
        assert_eq!(p.index, 4);
        // A whole round between two draws shows the same frame: nothing changed.
        assert!(!p.advance(0.0701));
        assert_eq!(p.index, 4);
    }

    #[test]
    fn zero_delays_do_not_hang() {
        let mut p = playback(&[0, 0, 0]);
        p.set_speed(4.0, 0.0);
        p.advance(0.0);
        p.advance(0.9);
        assert!(p.wait(0.9).unwrap() <= 0.001);
    }

    #[test]
    fn speed_change_scales_what_is_left_of_the_frame() {
        let mut p = playback(&[1000, 1000]);
        p.advance(0.0);
        p.set_speed(2.0, 0.6); // 0.4 s left at 1x, 0.2 s at 2x
        assert!(near(p.wait(0.6), 0.2));
        p.set_speed(0.5, 0.7); // 0.1 s left at 2x, 0.4 s at 0.5x
        assert!(near(p.wait(0.7), 0.4));
    }

    #[test]
    fn speed_change_before_the_first_draw_or_paused_leaves_the_clock() {
        let mut p = playback(&[100, 100]);
        p.set_speed(2.0, 3.0);
        assert!(!p.advance(3.0));
        assert!(near(p.wait(3.0), 0.05));
        p.toggle_pause(3.0);
        p.set_speed(0.5, 3.0);
        assert_eq!(p.wait(3.0), None);
        p.toggle_pause(5.0);
        assert!(near(p.wait(5.0), 0.2));
    }

    #[test]
    fn without_looping_it_stops_on_the_last_frame_and_play_starts_over() {
        let mut p = playback(&[100, 100, 100]);
        p.looping = false;
        p.advance(0.0);
        assert!(p.advance(0.11));
        assert!(!p.paused);
        assert!(p.advance(0.21));
        assert_eq!(p.index, 2);
        assert!(p.paused);
        assert_eq!(p.wait(0.21), None);
        assert!(!p.advance(5.0));
        p.toggle_pause(5.0);
        assert_eq!((p.index, p.paused), (0, false));
        assert!(near(p.wait(5.0), 0.1));
        // Skipping frames stops at the end too.
        p.set_speed(4.0, 5.0);
        assert!(p.advance(5.5));
        assert_eq!((p.index, p.paused), (2, true));
    }

    #[test]
    fn looping_switched_off_on_the_last_frame_finishes_it() {
        let mut p = playback(&[100, 100]);
        p.advance(0.0);
        assert!(p.advance(0.11));
        p.looping = false;
        assert!(!p.paused);
        assert!(!p.advance(0.15));
        assert!(!p.advance(0.21));
        assert_eq!((p.index, p.paused), (1, true));
    }

    #[test]
    fn stepping_still_wraps_without_looping() {
        let mut p = playback(&[100, 100, 100]);
        p.looping = false;
        p.step(-1);
        assert_eq!(p.index, 2);
        p.step(1);
        assert_eq!(p.index, 0);
    }

    #[test]
    fn dragging_the_slider_holds_the_playback() {
        let mut p = playback(&[100; 5]);
        p.advance(0.0);
        p.set_scrubbing(true, 0.05);
        p.seek(3);
        assert_eq!(p.wait(0.05), None);
        assert!(!p.advance(9.0));
        p.seek(99);
        assert_eq!(p.index, 4);
        p.seek(1);
        p.set_scrubbing(false, 9.0);
        // It was running, so it goes on, with a fresh clock.
        assert!(near(p.wait(9.0), 0.1));
        assert!(p.advance(9.11));
        assert_eq!(p.index, 2);
        // A paused one stays paused.
        p.toggle_pause(9.2);
        p.set_scrubbing(true, 9.2);
        p.seek(0);
        p.set_scrubbing(false, 9.3);
        assert!(p.paused);
        assert!(!p.advance(20.0));
    }

    #[test]
    fn showing_again_resets_speed_and_looping() {
        let mut p = playback(&[1000, 1000, 1000]);
        p.advance(0.0);
        p.set_speed(0.25, 0.0);
        p.looping = false;
        // The running frame had 4 s; at 1x what is left takes 1 s.
        p.reset_for_show(0.0);
        assert_eq!((p.speed(), p.looping, p.paused), (1.0, true, false));
        assert!(near(p.wait(0.0), 1.0));
        p.step(1);
        p.set_speed(2.0, 1.0);
        p.set_scrubbing(true, 1.0);
        p.reset_for_show(30.0);
        assert_eq!((p.index, p.paused, p.scrubbing()), (1, true, false));
        assert_eq!(p.speed(), 1.0);
    }
}
