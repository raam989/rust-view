//! "New version available": once per start, in the background, the app asks GitHub for the
//! latest public release. If it is newer, a button above the Ko-fi button opens the releases
//! page. Nothing is downloaded or installed (as in Vid-Ripper).
//!
//! The request goes through the system's `curl` (macOS, Windows 10+, Linux), so no HTTP crate.
//!
//! An image viewer is opened and closed many times a day, so GitHub is asked at most once a
//! day: the answer (time and newer version) is kept in the cache folder, and a start within a
//! day uses that instead of the network.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// The public repository's latest release (API) and its page (button).
const RELEASES_API: &str = "https://api.github.com/repos/raam989/rust-view/releases/latest";
pub const RELEASES_PAGE: &str = "https://github.com/raam989/rust-view/releases/latest";

const START_DELAY: Duration = Duration::from_secs(3);

/// How often GitHub is asked at most.
const CHECK_INTERVAL_SECS: u64 = 24 * 60 * 60;

/// The last answer, kept between starts (`update-check.json` in the cache folder).
#[derive(Serialize, Deserialize, Default, Debug, PartialEq)]
struct Saved {
    /// When GitHub last answered (Unix seconds).
    checked: u64,
    /// The newer version it reported then, if any.
    newer: Option<String>,
}

/// The newer version found ("1.1.0"), if any.
static NEWER: Mutex<Option<String>> = Mutex::new(None);

/// `--update-test`: the app pretends to be version 0.0.0, so any real public release counts
/// as newer (developer check of the button with the real release).
pub static TEST: AtomicBool = AtomicBool::new(false);

/// Starts the check on a background thread (once per start).
pub fn check_in_background() {
    std::thread::Builder::new()
        .name("update-check".into())
        .spawn(|| {
            let test = TEST.load(Ordering::Relaxed);
            let saved = if test { None } else { load_saved() };
            let found = match fresh_answer(saved.as_ref(), unix_now(), current_version()) {
                Some(newer) => {
                    log::info!("update check: saved answer {newer:?}, no request");
                    newer
                }
                None => {
                    std::thread::sleep(START_DELAY);
                    let Some(answer) = latest_release() else {
                        return;
                    };
                    let newer = answer
                        .as_deref()
                        .and_then(|json| newer_release(json, current_version()));
                    log::info!("update check: newer release {newer:?}");
                    if !test {
                        save(&Saved {
                            checked: unix_now(),
                            newer: newer.clone(),
                        });
                    }
                    newer
                }
            };
            if found.is_some() {
                if let Ok(mut newer) = NEWER.lock() {
                    *newer = found;
                }
                crate::wake::wake();
            }
        })
        .ok();
}

/// Developer demo (`--action update-demo`): pretend the check found `version`.
#[cfg(feature = "dev-tools")]
pub fn pretend_newer(version: &str) {
    if let Ok(mut newer) = NEWER.lock() {
        *newer = Some(version.to_owned());
    }
}

/// The newer version found by the check, if any.
pub fn newer_version() -> Option<String> {
    NEWER.lock().ok()?.clone()
}

fn current_version() -> &'static str {
    if TEST.load(Ordering::Relaxed) {
        "0.0.0"
    } else {
        env!("CARGO_PKG_VERSION")
    }
}

/// The saved answer if it is less than a day old: `Some(newer)` (newer still newer than
/// `current`, e.g. not after an update). `None`: ask GitHub.
fn fresh_answer(saved: Option<&Saved>, now: u64, current: &str) -> Option<Option<String>> {
    let saved = saved?;
    if saved.checked > now || now - saved.checked >= CHECK_INTERVAL_SECS {
        return None;
    }
    let still_newer = saved
        .newer
        .clone()
        .filter(|v| matches!((version_key(v), version_key(current)), (Some(a), Some(b)) if a > b));
    Some(still_newer)
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn saved_path() -> Option<std::path::PathBuf> {
    crate::platform::cache_dir().map(|d| d.join("update-check.json"))
}

fn load_saved() -> Option<Saved> {
    let text = std::fs::read_to_string(saved_path()?).ok()?;
    serde_json::from_str(&text).ok()
}

fn save(saved: &Saved) {
    let Some(path) = saved_path() else {
        return;
    };
    let result = (|| -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let text = serde_json::to_string(saved).map_err(std::io::Error::other)?;
        crate::files::write_atomic_bytes(
            &path,
            text.as_bytes(),
            &crate::files::WriteOptions::new(crate::files::WriteMode::Replace),
        )
    })();
    if let Err(e) = result {
        log::warn!("saving the update check failed: {e}");
    }
}

/// GitHub's answer: `Some(Some(json))` a release, `Some(None)` an HTTP error such as 404 (no
/// release yet; still an answer, so it is not asked again within the day), `None` no answer
/// at all (offline, timeout, curl missing: try again at the next start).
fn latest_release() -> Option<Option<String>> {
    let agent = format!("User-Agent: Rust-View/{}", env!("CARGO_PKG_VERSION"));
    let mut command = std::process::Command::new("curl");
    command.args(["-fsSL", "--max-time", "10", "-H", &agent, "-H"]);
    command.args(["Accept: application/vnd.github+json", RELEASES_API]);
    crate::platform::hide_console(&mut command);
    let output = command.output().ok()?;
    match output.status.code() {
        Some(0) => Some(String::from_utf8(output.stdout).ok()),
        Some(22) => {
            log::info!("update check: HTTP error (no public release?)");
            Some(None)
        }
        code => {
            log::info!("update check: no answer, curl exit {code:?}");
            None
        }
    }
}

/// The release's version if it is public (not a draft or pre-release) and newer than `current`.
fn newer_release(json: &str, current: &str) -> Option<String> {
    let data: serde_json::Value = serde_json::from_str(json).ok()?;
    if data["draft"].as_bool() == Some(true) || data["prerelease"].as_bool() == Some(true) {
        return None;
    }
    let tag = data["tag_name"].as_str()?.trim_start_matches('v');
    (version_key(tag)? > version_key(current)?).then(|| tag.to_string())
}

/// Comparable key of "1.2" / "v1.2.3": the numbers, padded to three. None if not a version.
fn version_key(v: &str) -> Option<Vec<u64>> {
    let mut nums = v
        .trim()
        .trim_start_matches('v')
        .split('.')
        .map(|part| part.parse().ok())
        .collect::<Option<Vec<u64>>>()?;
    if nums.is_empty() {
        return None;
    }
    nums.resize(nums.len().max(3), 0);
    Some(nums)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(tag: &str, draft: bool, pre: bool) -> String {
        format!(r#"{{"tag_name":"{tag}","draft":{draft},"prerelease":{pre}}}"#)
    }

    #[test]
    fn asks_at_most_once_a_day() {
        let day = CHECK_INTERVAL_SECS;
        let saved = |checked, newer: Option<&str>| Saved {
            checked,
            newer: newer.map(String::from),
        };
        // Never asked, or a day or more ago: ask.
        assert_eq!(fresh_answer(None, 1000, "1.0.0"), None);
        assert_eq!(
            fresh_answer(Some(&saved(1000, None)), 1000 + day, "1.0.0"),
            None
        );
        // Within the day: the saved answer, no request.
        assert_eq!(
            fresh_answer(Some(&saved(1000, None)), 1000 + day - 1, "1.0.0"),
            Some(None)
        );
        assert_eq!(
            fresh_answer(Some(&saved(1000, Some("1.1.0"))), 2000, "1.0.0"),
            Some(Some("1.1.0".into()))
        );
        // Updated meanwhile: the saved version is no longer newer, the button goes.
        assert_eq!(
            fresh_answer(Some(&saved(1000, Some("1.1.0"))), 2000, "1.1.0"),
            Some(None)
        );
        // A time in the future (clock changed): ask again.
        assert_eq!(fresh_answer(Some(&saved(5000, None)), 1000, "1.0.0"), None);
    }

    #[test]
    fn saved_answer_round_trip() {
        let saved = Saved {
            checked: 42,
            newer: Some("1.2.0".into()),
        };
        let text = serde_json::to_string(&saved).unwrap();
        assert_eq!(serde_json::from_str::<Saved>(&text).unwrap(), saved);
    }

    #[test]
    fn version_order() {
        let order = ["0.0.1", "0.1", "0.1.1", "1.0", "1.0.1", "1.2", "1.10"];
        for w in order.windows(2) {
            assert!(version_key(w[0]) < version_key(w[1]), "{} < {}", w[0], w[1]);
        }
        assert_eq!(version_key("v1.2"), version_key("1.2.0"));
        assert!(version_key("1.0-beta").is_none());
        assert!(version_key("").is_none());
    }

    #[test]
    fn only_newer_public_releases_count() {
        assert_eq!(
            newer_release(&release("v1.1.0", false, false), "1.0.0"),
            Some("1.1.0".into())
        );
        assert_eq!(newer_release(&release("1.0", false, false), "1.0.0"), None);
        assert_eq!(newer_release(&release("v0.9", false, false), "1.0.0"), None);
        assert_eq!(newer_release(&release("v2.0", true, false), "1.0.0"), None);
        assert_eq!(newer_release(&release("v2.0", false, true), "1.0.0"), None);
        assert_eq!(
            newer_release(&release("nightly", false, false), "1.0.0"),
            None
        );
        assert_eq!(newer_release("not json", "1.0.0"), None);
    }
}
