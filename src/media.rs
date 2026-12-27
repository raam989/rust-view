//! What kind of file a path is: image, video or audio (by extension).

use std::path::Path;

/// Video files played with mpv (lower case extensions).
pub const VIDEO_EXTENSIONS: &[&str] = &[
    "mp4", "mov", "mkv", "webm", "avi", "m4v", "mpg", "mpeg", "wmv", "flv", "3gp", "mts", "m2ts",
    "ts", "ogv",
];

/// Audio files played with mpv.
pub const AUDIO_EXTENSIONS: &[&str] = &[
    "mp3", "flac", "wav", "m4a", "aac", "ogg", "opus", "wma", "aiff", "aif",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Image,
    Video,
    Audio,
}

/// The kind of `path`, or None if the viewer does not show it.
pub fn kind(path: &Path) -> Option<Kind> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    let ext = ext.as_str();
    if crate::decode::IMAGE_EXTENSIONS.contains(&ext) {
        Some(Kind::Image)
    } else if VIDEO_EXTENSIONS.contains(&ext) {
        Some(Kind::Video)
    } else if AUDIO_EXTENSIONS.contains(&ext) {
        Some(Kind::Audio)
    } else {
        None
    }
}

/// True for video and audio (played by mpv, not decoded as an image).
pub fn is_playable(path: &Path) -> bool {
    matches!(kind(path), Some(Kind::Video | Kind::Audio))
}

/// The name says it is a file the viewer opens, so it can be opened without asking the
/// disk first. Anything else may be a folder, which is found out on a background thread.
pub fn named_like_a_file(path: &Path) -> bool {
    kind(path).is_some() || crate::decode::exe_icons::is_exe_path(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_by_extension() {
        assert_eq!(kind(Path::new("a/b.JPG")), Some(Kind::Image));
        assert_eq!(kind(Path::new("klip.MP4")), Some(Kind::Video));
        assert_eq!(kind(Path::new("dal.flac")), Some(Kind::Audio));
        assert_eq!(kind(Path::new("notes.txt")), None);
        assert_eq!(kind(Path::new("noext")), None);
        assert!(is_playable(Path::new("x.webm")));
        assert!(!is_playable(Path::new("x.heic")));
    }

    #[test]
    fn no_extension_is_in_two_lists() {
        for e in VIDEO_EXTENSIONS.iter().chain(AUDIO_EXTENSIONS) {
            assert!(!crate::decode::IMAGE_EXTENSIONS.contains(e), "{e}");
        }
        for e in VIDEO_EXTENSIONS {
            assert!(!AUDIO_EXTENSIONS.contains(e), "{e}");
        }
    }
}
