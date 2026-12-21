//! The slideshow window's choices (stored in settings.json as `slideshow`).

use std::time::Duration;

use serde::{Deserialize, Serialize};

/// Shortest and longest allowed time per image, in seconds.
pub const MIN_INTERVAL: f32 = 0.5;
pub const MAX_INTERVAL: f32 = 60.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Order {
    /// The order of the grid / folder as sorted now.
    #[default]
    Sorted,
    Random,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum VideoMode {
    /// Play a video to its end, then move on.
    #[default]
    PlayToEnd,
    /// Skip videos.
    Skip,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SlideshowOptions {
    /// Seconds per image.
    pub interval: f32,
    pub order: Order,
    /// Start again after the last image.
    pub looping: bool,
    pub fullscreen: bool,
    pub show_name: bool,
    pub videos: VideoMode,
}

impl Default for SlideshowOptions {
    fn default() -> Self {
        Self {
            interval: 3.0,
            order: Order::Sorted,
            looping: true,
            fullscreen: true,
            show_name: false,
            videos: VideoMode::PlayToEnd,
        }
    }
}

impl SlideshowOptions {
    /// Clamps stored values into the allowed range (a hand-edited settings.json can hold anything).
    pub fn sanitized(mut self) -> Self {
        self.interval = if self.interval.is_finite() {
            self.interval.clamp(MIN_INTERVAL, MAX_INTERVAL)
        } else {
            Self::default().interval
        };
        self
    }

    pub fn interval_duration(&self) -> Duration {
        Duration::from_secs_f32(self.sanitized().interval)
    }
}
