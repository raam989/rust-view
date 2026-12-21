//! File logging to the platform log folder.

use simplelog::{ConfigBuilder, LevelFilter, WriteLogger};

/// A log above this size is moved aside at startup.
const MAX_LOG_BYTES: u64 = 1_000_000;

/// If `log` is over `max` bytes it becomes `old` (replacing an older one), so one previous
/// log is always kept and the folder never grows without bound.
fn rotate_if_big(log: &std::path::Path, old: &std::path::Path, max: u64) {
    if std::fs::metadata(log).is_ok_and(|m| m.len() > max)
        && let Err(e) = std::fs::rename(log, old)
    {
        // Better a growing log than none: it is appended to as before.
        eprintln!("log rotation failed: {e}");
    }
}

/// Starts logging to `rust-view.log`. Failure to log is never fatal.
pub fn init() {
    let Some(dir) = crate::platform::log_dir() else {
        return;
    };
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let path = dir.join("rust-view.log");
    rotate_if_big(&path, &dir.join("rust-view.old.log"), MAX_LOG_BYTES);
    let file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path);
    if let Ok(file) = file {
        let config = ConfigBuilder::new().set_time_format_rfc3339().build();
        let _ = WriteLogger::init(LevelFilter::Info, config, file);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_big_log_becomes_the_old_log_and_only_one_old_log_is_kept() {
        let dir = crate::files::tests::test_dir("log-rotate");
        let (log, old) = (dir.join("a.log"), dir.join("a.old.log"));
        std::fs::write(&log, "small").unwrap();
        rotate_if_big(&log, &old, 10);
        assert!(log.exists() && !old.exists(), "under the limit: untouched");
        std::fs::write(&log, "0123456789ab").unwrap();
        std::fs::write(&old, "older").unwrap();
        rotate_if_big(&log, &old, 10);
        assert!(!log.exists());
        assert_eq!(std::fs::read_to_string(&old).unwrap(), "0123456789ab");
    }
}
