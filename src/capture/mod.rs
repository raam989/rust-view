//! Screenshot (C), UI-free: the choices, the file name and the command line.
//!
//! The picture is always taken by the system tool into a *file* (then the viewer opens it),
//! so the editor and saving work on it like on any other file. The side effects (running the
//! tool, looking at the disk) are passed in as parameters, so the tests use fakes.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::meta::dates::Civil;

/// The `delay` choices of the window, in seconds.
pub const DELAYS: [u32; 4] = [0, 3, 5, 10];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// The whole (main) screen.
    #[default]
    Full,
    /// One window, picked with the system's window chooser.
    Window,
    /// A rectangle, drawn with the mouse.
    Area,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Format {
    #[default]
    Png,
    Jpg,
}

impl Format {
    pub fn extension(self) -> &'static str {
        match self {
            Format::Png => "png",
            Format::Jpg => "jpg",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScreenshotOptions {
    pub mode: Mode,
    /// Seconds to wait before the picture (one of `DELAYS`).
    pub delay: u32,
    /// Hide this app while the picture is taken.
    pub hide_app: bool,
    pub format: Format,
    /// Where the file goes; None: the Desktop.
    pub folder: Option<PathBuf>,
    /// Also put the picture on the clipboard.
    pub clipboard: bool,
}

impl Default for ScreenshotOptions {
    fn default() -> Self {
        Self {
            mode: Mode::Full,
            delay: 0,
            hide_app: true,
            format: Format::Png,
            folder: None,
            clipboard: false,
        }
    }
}

impl ScreenshotOptions {
    /// Clamps hand-edited values.
    pub fn sanitized(mut self) -> Self {
        if !DELAYS.contains(&self.delay) {
            self.delay = 0;
        }
        self
    }
}

/// "2026-12-18 14-03-22": the date for the file name (no colons: they are awkward in names).
pub fn stamp(c: Civil) -> String {
    format!(
        "{:04}-{:02}-{:02} {:02}-{:02}-{:02}",
        c.year, c.month, c.day, c.hour, c.minute, c.second
    )
}

/// `dir/base.ext`, or `dir/base 2.ext`, `base 3.ext`... if that exists already.
pub fn unique_path(dir: &Path, base: &str, ext: &str, exists: &dyn Fn(&Path) -> bool) -> PathBuf {
    let first = dir.join(format!("{base}.{ext}"));
    if !exists(&first) {
        return first;
    }
    (2u32..)
        .map(|n| dir.join(format!("{base} {n}.{ext}")))
        .find(|p| !exists(p))
        .unwrap_or(first)
}

/// The command line of macOS `screencapture` for `opts`, writing to `out`.
pub fn screencapture_args(opts: &ScreenshotOptions, out: &Path) -> Vec<String> {
    let mut args: Vec<String> = Vec::new();
    match opts.mode {
        Mode::Full => args.extend(["-x".into(), "-m".into()]),
        Mode::Window => args.push("-iW".into()),
        Mode::Area => args.push("-is".into()),
    }
    if opts.delay > 0 {
        args.push("-T".into());
        args.push(opts.delay.to_string());
    }
    args.push("-t".into());
    args.push(opts.format.extension().into());
    args.push(out.to_string_lossy().into_owned());
    args
}

#[derive(Debug, PartialEq)]
pub enum Outcome {
    Saved(PathBuf),
    /// No file came out (the user pressed Esc in the selection).
    Cancelled,
}

/// Runs the tool (`run` gets the arguments, returns whether it could be started) and checks
/// that a non-empty file appeared (`file_ok`).
pub fn take(
    opts: &ScreenshotOptions,
    out: &Path,
    run: &dyn Fn(&[String]) -> std::io::Result<()>,
    file_ok: &dyn Fn(&Path) -> bool,
) -> Result<Outcome, String> {
    run(&screencapture_args(opts, out)).map_err(|e| e.to_string())?;
    Ok(if file_ok(out) {
        Outcome::Saved(out.to_path_buf())
    } else {
        Outcome::Cancelled
    })
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    fn civil() -> Civil {
        Civil {
            year: 2026,
            month: 12,
            day: 18,
            hour: 14,
            minute: 3,
            second: 9,
        }
    }

    #[test]
    fn stamp_has_no_colons() {
        assert_eq!(stamp(civil()), "2026-12-18 14-03-09");
    }

    #[test]
    fn unique_name_counts_up() {
        let dir = Path::new("/d");
        let taken = ["/d/a.png", "/d/a 2.png"];
        let exists = |p: &Path| taken.contains(&p.to_str().unwrap());
        assert_eq!(
            unique_path(dir, "a", "png", &exists),
            Path::new("/d/a 3.png")
        );
        assert_eq!(unique_path(dir, "b", "png", &exists), Path::new("/d/b.png"));
    }

    #[test]
    fn command_lines() {
        let out = Path::new("/d/s.png");
        let mut o = ScreenshotOptions::default();
        assert_eq!(
            screencapture_args(&o, out),
            ["-x", "-m", "-t", "png", "/d/s.png"]
        );
        o.mode = Mode::Window;
        o.delay = 5;
        o.format = Format::Jpg;
        assert_eq!(
            screencapture_args(&o, Path::new("/d/s.jpg")),
            ["-iW", "-T", "5", "-t", "jpg", "/d/s.jpg"]
        );
        o.mode = Mode::Area;
        o.delay = 0;
        assert_eq!(
            screencapture_args(&o, out),
            ["-is", "-t", "jpg", "/d/s.png"]
        );
    }

    #[test]
    fn take_reports_saved_cancelled_and_failed() {
        let o = ScreenshotOptions::default();
        let out = Path::new("/d/s.png");
        let seen = RefCell::new(Vec::new());
        let run = |a: &[String]| {
            *seen.borrow_mut() = a.to_vec();
            Ok(())
        };
        assert_eq!(
            take(&o, out, &run, &|_| true),
            Ok(Outcome::Saved(out.to_path_buf()))
        );
        assert_eq!(seen.borrow().last().unwrap(), "/d/s.png");
        assert_eq!(take(&o, out, &run, &|_| false), Ok(Outcome::Cancelled));
        let failing = |_: &[String]| Err(std::io::Error::other("no tool"));
        assert_eq!(
            take(&o, out, &failing, &|_| true),
            Err("no tool".to_owned())
        );
    }

    #[test]
    fn sanitize_and_defaults() {
        let o = ScreenshotOptions {
            delay: 7,
            ..Default::default()
        };
        assert_eq!(o.sanitized().delay, 0);
        assert!(ScreenshotOptions::default().hide_app);
        let back: ScreenshotOptions = serde_json::from_str(r#"{"mode":"area"}"#).unwrap();
        assert_eq!(back.mode, Mode::Area);
        assert_eq!(back.format, Format::Png);
    }
}
