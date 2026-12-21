//! Batch work that is more than a file operation: converting many images (M9).
//!
//! Not to be confused with `files::batch` (trash, copy, move, lossless turn of the
//! selection): that one never decodes pixels, this one does.

pub mod convert;
pub mod options;
pub mod pattern;
