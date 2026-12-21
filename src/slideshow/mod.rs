//! Slideshow core (M10.1), UI-free: options, play order and the per-image timer.

pub mod options;
pub mod playlist;
pub mod timer;

#[cfg(test)]
mod tests;

pub use options::{Order, SlideshowOptions, VideoMode};
pub use playlist::Playlist;
pub use timer::Timer;
