//! The per-image timer. Time is a parameter (a `Duration` since any fixed origin), never read
//! from the clock here, so tests are exact.
//!
//! The interval counts from the moment the image was *shown*, not from when it was requested,
//! so a slow decode does not shorten the visible time.

use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq)]
enum State {
    /// The next image was requested but is not on screen yet: nothing counts.
    Waiting,
    /// Like `Waiting`, but paused meanwhile: the image will start paused.
    WaitingPaused,
    /// On screen since `since`; `used` is the time already counted before a pause.
    Running {
        since: Duration,
        used: Duration,
    },
    Paused {
        used: Duration,
    },
}

#[derive(Debug, Clone, Copy)]
pub struct Timer {
    interval: Duration,
    state: State,
}

impl Timer {
    pub fn new(interval: Duration) -> Self {
        Self {
            interval,
            state: State::Waiting,
        }
    }

    /// A new image was requested: stop counting until it is shown.
    pub fn wait_for_image(&mut self) {
        self.state = if self.is_paused() {
            State::WaitingPaused
        } else {
            State::Waiting
        };
    }

    /// The image is on screen now: count from `now`. While paused, only the counter resets
    /// (the pause stays).
    pub fn image_shown(&mut self, now: Duration) {
        self.state = match self.state {
            State::Paused { .. } | State::WaitingPaused => State::Paused {
                used: Duration::ZERO,
            },
            _ => State::Running {
                since: now,
                used: Duration::ZERO,
            },
        };
    }

    pub fn is_paused(&self) -> bool {
        matches!(self.state, State::Paused { .. } | State::WaitingPaused)
    }

    #[cfg(test)]
    pub fn is_waiting(&self) -> bool {
        matches!(self.state, State::Waiting | State::WaitingPaused)
    }

    /// Stops counting, remembering how much of the interval is used.
    pub fn pause(&mut self, now: Duration) {
        match self.state {
            State::Running { since, used } => {
                self.state = State::Paused {
                    used: used + now.saturating_sub(since),
                };
            }
            State::Waiting => self.state = State::WaitingPaused,
            _ => {}
        }
    }

    /// Continues from the remaining time.
    pub fn resume(&mut self, now: Duration) {
        match self.state {
            State::Paused { used } => self.state = State::Running { since: now, used },
            State::WaitingPaused => self.state = State::Waiting,
            _ => {}
        }
    }

    /// Time left until the switch (`None` while waiting or paused).
    pub fn remaining(&self, now: Duration) -> Option<Duration> {
        match self.state {
            State::Running { since, used } => {
                let elapsed = used + now.saturating_sub(since);
                Some(self.interval.saturating_sub(elapsed))
            }
            _ => None,
        }
    }

    /// True when the image has been visible for the whole interval.
    pub fn due(&self, now: Duration) -> bool {
        self.remaining(now) == Some(Duration::ZERO)
    }
}
