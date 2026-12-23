//! The command line: files, `--help`, `--version` and the measuring / developer options.
//! Parsing has no side effects, so `main` can answer `--help` before anything else starts.

use std::ffi::OsString;
use std::path::PathBuf;

/// Parsed command line options for a normal run.
#[derive(Default)]
pub struct Args {
    /// Files given on the command line (only the first is shown for now).
    pub files: Vec<PathBuf>,
    /// `--bench`: print startup timings after the first frame, then quit.
    pub bench: bool,
    /// `--bench-paging N`: also page forward N times and print paging times.
    pub bench_paging: usize,
    /// `--bench-open-event`: the file arrives through `open_queue`, like the Finder's Apple Event.
    pub bench_open_event: bool,
    /// `--background`: do not take the focus (automated checks).
    pub background: bool,
    /// `--update-test`: pretend to be 0.0.0, so the real public release counts as newer.
    pub update_test: bool,
    /// Developer options for checking the UI (`--screenshot FILE`, `--settings`, `--action NAME`).
    pub dev: crate::app::DevOptions,
}

/// What the command line asks for.
pub enum Parsed {
    Run(Args),
    /// `--help` / `-h`: print [`help`], exit 0.
    Help,
    /// `--version` / `-V`: print [`version`], exit 0.
    Version,
    /// A wrong option: print the message to stderr, exit 2.
    Error(String),
}

/// Developer options: only a `dev-tools` build knows them (some of them change files). A
/// released build stops with an error instead of taking them for file names.
const DEV_FLAGS: &[&str] = &[
    "--action",
    "--screenshot",
    "--settings",
    "--window-size",
    "--update-test",
    "--bench-open-event",
];

/// One line for `--version`.
pub fn version() -> String {
    format!("Rust-View {}\n", env!("CARGO_PKG_VERSION"))
}

/// The `--help` text.
pub fn help() -> String {
    let mut text = format!(
        "Rust-View {} - a fast image viewer and simple editor

Usage: rust-view [OPTIONS] [FILE]...

Options:
  -h, --help            Print this help and exit
  -V, --version         Print the version and exit
      --bench           Print startup timings after the first frame, then quit
      --bench-paging N  Like --bench, and also page forward N times (default 20)
      --background      Do not take the keyboard focus
      --                Everything after this is a file name (for names starting with -)
",
        env!("CARGO_PKG_VERSION")
    );
    if cfg!(feature = "dev-tools") {
        text.push_str(
            "
Developer options (dev-tools build):
      --action NAME     Run an action once the first image is shown (see docs)
      --screenshot FILE Save a picture of the window, then quit
      --settings        Open the settings window
      --window-size WxH Window size in points
      --update-test     Pretend to be version 0.0.0 for the update check
      --bench-open-event  Hand the file over like the Finder does
",
        );
    }
    text
}

/// Parses the arguments (without the program name).
pub fn parse(args: impl IntoIterator<Item = OsString>) -> Parsed {
    let mut out = Args::default();
    let mut args = args.into_iter();
    let dev_tools = cfg!(feature = "dev-tools");
    while let Some(arg) = args.next() {
        let text = arg.to_string_lossy();
        if arg == "--" {
            out.files.extend(args.by_ref().map(PathBuf::from));
        } else if arg == "--help" || arg == "-h" {
            return Parsed::Help;
        } else if arg == "--version" || arg == "-V" {
            return Parsed::Version;
        } else if arg == "--bench" {
            out.bench = true;
        } else if arg == "--background" {
            out.background = true;
        } else if arg == "--bench-paging" {
            out.bench = true;
            out.bench_paging = args
                .next()
                .and_then(|n| n.to_str()?.parse().ok())
                .unwrap_or(20);
        } else if !dev_tools && DEV_FLAGS.iter().any(|f| arg == *f) {
            return Parsed::Error(format!("{text} is only available in development builds"));
        } else if dev_tools && arg == "--bench-open-event" {
            out.bench_open_event = true;
        } else if dev_tools && arg == "--screenshot" {
            out.dev.screenshot = args.next().map(PathBuf::from);
        } else if dev_tools && arg == "--window-size" {
            // Developer help: window size in points, e.g. 700x600 (narrow toolbar checks).
            out.dev.window_size = args.next().and_then(|a| {
                let a = a.to_string_lossy().into_owned();
                let (w, h) = a.split_once('x')?;
                Some([w.parse().ok()?, h.parse().ok()?])
            });
        } else if dev_tools && arg == "--update-test" {
            out.update_test = true;
        } else if dev_tools && arg == "--settings" {
            out.dev.open_settings = true;
        } else if dev_tools && arg == "--action" {
            out.dev
                .actions
                .extend(args.next().map(|a| a.to_string_lossy().into_owned()));
        } else if text.starts_with("-psn_") {
            // Old macOS process serial number argument, ignore.
        } else if text.starts_with('-') && text.len() > 1 {
            return Parsed::Error(format!(
                "unknown option {text} (see --help; use -- before file names starting with -)"
            ));
        } else {
            out.files.push(PathBuf::from(arg));
        }
    }
    Parsed::Run(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_strs(args: &[&str]) -> Parsed {
        parse(args.iter().map(OsString::from))
    }

    fn run(args: &[&str]) -> Args {
        match parse_strs(args) {
            Parsed::Run(a) => a,
            _ => panic!("not a run: {args:?}"),
        }
    }

    #[test]
    fn help_and_version() {
        for a in ["--help", "-h"] {
            assert!(matches!(parse_strs(&[a]), Parsed::Help));
        }
        for a in ["--version", "-V"] {
            assert!(matches!(parse_strs(&[a]), Parsed::Version));
        }
        assert!(matches!(parse_strs(&["a.jpg", "--help"]), Parsed::Help));
        assert!(version().starts_with("Rust-View "));
        assert!(help().contains("Usage: rust-view"));
    }

    #[test]
    fn unknown_options_are_errors() {
        for a in ["--valami", "-x", "--HELP"] {
            assert!(matches!(parse_strs(&[a]), Parsed::Error(_)), "{a}");
        }
    }

    #[test]
    fn files_and_measuring_options() {
        let a = run(&["a.jpg", "--bench", "b.png", "-psn_0_12345", "-"]);
        assert_eq!(
            a.files,
            [PathBuf::from("a.jpg"), "b.png".into(), "-".into()]
        );
        assert!(a.bench);
        let a = run(&["--bench-paging", "5", "--background"]);
        assert!(a.bench && a.background);
        assert_eq!(a.bench_paging, 5);
        assert_eq!(run(&["--bench-paging", "x"]).bench_paging, 20);
    }

    #[test]
    fn everything_after_double_dash_is_a_file() {
        let a = run(&["--background", "--", "--help", "-x.jpg", "--"]);
        assert!(a.background);
        assert_eq!(
            a.files,
            [PathBuf::from("--help"), "-x.jpg".into(), "--".into()]
        );
    }

    #[test]
    fn developer_options() {
        let r = parse_strs(&["--action", "trash", "a.jpg"]);
        if cfg!(feature = "dev-tools") {
            let Parsed::Run(a) = r else { panic!() };
            assert_eq!(a.dev.actions, ["trash"]);
            assert_eq!(a.files, [PathBuf::from("a.jpg")]);
            let a = run(&["--window-size", "600x500", "--update-test"]);
            assert_eq!(a.dev.window_size, Some([600.0, 500.0]));
            assert!(a.update_test);
        } else {
            assert!(matches!(r, Parsed::Error(_)));
            for f in DEV_FLAGS {
                assert!(matches!(parse_strs(&[f]), Parsed::Error(_)), "{f}");
            }
        }
    }
}
