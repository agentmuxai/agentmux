// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Log-file retention, shared by srv and the CEF host (each rotates its own
//! logs into its own directory).

use std::path::Path;
use std::time::{Duration, SystemTime};

/// Keep the last `keep` runs of a log that the next run starts over: `path` is copied to
/// `path.1`, the earlier copies move up to `.2`, `.3`, and the one past `keep` goes. A log that
/// is empty is not copied, so a run that logged nothing does not push out one that did. The copy
/// leaves `path` where it is (a program that watches how far it has written is not confused).
/// Best effort: a failure leaves the logs as they were. The copies match `cleanup_old_logs`.
pub fn keep_previous_runs(path: &Path, keep: u32) {
    if keep == 0 || std::fs::metadata(path).map_or(true, |m| m.len() == 0) {
        return;
    }
    let numbered = |n: u32| {
        let mut name = path.as_os_str().to_owned();
        name.push(format!(".{n}"));
        std::path::PathBuf::from(name)
    };
    let _ = std::fs::remove_file(numbered(keep));
    for n in (1..keep).rev() {
        if numbered(n).exists() {
            let _ = std::fs::rename(numbered(n), numbered(n + 1));
        }
    }
    let _ = std::fs::copy(path, numbered(1));
}

/// Delete log files (*.log.*) older than `days` to prevent unbounded growth.
/// Only touches files with `.log.` in the name — pointer files and other data are safe.
pub fn cleanup_old_logs(log_dir: &Path, days: u64) {
    let cutoff = SystemTime::now() - Duration::from_secs(days * 86400);
    let Ok(entries) = std::fs::read_dir(log_dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.to_string_lossy().contains(".log.") {
            continue;
        }
        if let Ok(meta) = entry.metadata() {
            if let Ok(modified) = meta.modified() {
                if modified < cutoff {
                    let _ = std::fs::remove_file(&path);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::{File, FileTimes};

    fn aged(dir: &Path, name: &str, age_days: u64) -> std::path::PathBuf {
        let p = dir.join(name);
        let f = File::create(&p).unwrap();
        let t = SystemTime::now() - Duration::from_secs(age_days * 86400);
        f.set_times(FileTimes::new().set_modified(t)).unwrap();
        p
    }

    #[test]
    fn deletes_only_old_rotated_logs() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let old_log = aged(dir, "srv.log.2026-09-01", 30);
        let new_log = aged(dir, "srv.log.2026-09-29", 1);
        let old_other = aged(dir, "current.txt", 30);
        cleanup_old_logs(dir, 7);
        assert!(!old_log.exists(), "an old rotated log is deleted");
        assert!(new_log.exists(), "a recent rotated log stays");
        assert!(old_other.exists(), "a file without `.log.` in its name is never touched");
    }

    #[test]
    fn the_last_runs_are_kept_and_the_oldest_goes() {
        let tmp = tempfile::tempdir().unwrap();
        let log = tmp.path().join("cef-debug.log");
        for run in ["one", "two", "three", "four"] {
            std::fs::write(&log, run).unwrap();
            keep_previous_runs(&log, 3);
        }
        std::fs::write(&log, "five").unwrap();
        let read = |n: &str| std::fs::read_to_string(tmp.path().join(n)).unwrap();
        assert_eq!(read("cef-debug.log"), "five", "the live log is left alone");
        assert_eq!(read("cef-debug.log.1"), "four");
        assert_eq!(read("cef-debug.log.2"), "three");
        assert_eq!(read("cef-debug.log.3"), "two");
        assert!(!tmp.path().join("cef-debug.log.4").exists());
    }

    #[test]
    fn a_run_that_logged_nothing_does_not_push_out_one_that_did() {
        let tmp = tempfile::tempdir().unwrap();
        let log = tmp.path().join("a.log");
        std::fs::write(&log, "the hang").unwrap();
        keep_previous_runs(&log, 3);
        std::fs::write(&log, "").unwrap();
        keep_previous_runs(&log, 3);
        assert_eq!(std::fs::read_to_string(tmp.path().join("a.log.1")).unwrap(), "the hang");
        keep_previous_runs(&tmp.path().join("missing.log"), 3);
    }

    #[test]
    fn a_missing_directory_is_not_an_error() {
        cleanup_old_logs(Path::new("/nonexistent/agentmux-log-retention-test"), 7);
    }
}
