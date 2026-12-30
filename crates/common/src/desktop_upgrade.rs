// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The record a desktop upgrade leaves when it did not finish
//! (`docs/specs/SPEC_UNATTENDED_UPGRADES_NEVER_WAIT_ON_A_PERSON_2026_12_20.md` §4).
//!
//! The hand-off script of a `setup.exe` upgrade (`crates/launcher`, `upgrade_script`) runs in a temporary folder that the next
//! start removes, so a failure it found would be gone before anyone read it. It writes this record to `upgrade/` in the desktop
//! channel's own instance folder, and the server that starts next reads it (`srv-core`, `update::desktop_notice`).
//!
//! The names match the Headless record (`headless_upgrade`: `result.json`, a log), and the folder differs: Headless keeps its
//! record in its install folder, this one in the channel's instance folder (`DataPaths::instance_dir`); the two are different
//! folders and neither is below the other.
//!
//! On Linux the old launcher writes the same record when the new version of a portable or an AppImage ends at once
//! (`upgrade_linux::start_this_version_again`).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::headless_upgrade::{write_text, Outcome, RESULT_FILE, UPGRADE_DIR};

/// The installer's own log, as far as 64 KB of its end, kept beside the record.
pub const SETUP_LOG: &str = "setup.log";

/// The mark `setup.exe` writes in `runtime/<version>/` when it finishes (`packaging/windows/agentmux.iss`): its time says when
/// that folder was last made whole.
pub const SETUP_DONE: &str = "setup-done.txt";

/// What was started again after the failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Starting {
    /// The version the person had.
    Old,
    /// Nothing: no runnable version was left, or it could not be started.
    #[serde(rename = "none")]
    Nothing,
}

/// What `upgrade/result.json` says.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    pub outcome: Outcome,
    /// The version that was running when the upgrade began.
    pub from: String,
    /// The version the upgrade was for.
    pub to: String,
    pub finished_unix: u64,
    /// One line: what went wrong.
    #[serde(default)]
    pub reason: String,
    pub starting: Starting,
}

/// The folder the record is kept in, for the desktop channel whose instance folder is `instance_dir`.
pub fn record_dir(instance_dir: &Path) -> PathBuf {
    instance_dir.join(UPGRADE_DIR)
}

/// Leave `record` for the next start of the channel whose instance folder is `instance_dir`.
pub fn write(instance_dir: &Path, record: &Record) -> std::io::Result<()> {
    let dir = record_dir(instance_dir);
    std::fs::create_dir_all(&dir)?;
    write_text(&dir.join(RESULT_FILE), &serde_json::to_string(record).map_err(std::io::Error::other)?)
}

/// The record of the channel whose instance folder is `instance_dir`. A missing, unreadable or corrupt record is none.
pub fn read(instance_dir: &Path) -> Option<Record> {
    let text = std::fs::read_to_string(record_dir(instance_dir).join(RESULT_FILE)).ok()?;
    serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()
}

/// Take the record (and the log kept with it) away.
pub fn clear(instance_dir: &Path) {
    let dir = record_dir(instance_dir);
    let _ = std::fs::remove_file(dir.join(RESULT_FILE));
    let _ = std::fs::remove_file(dir.join(SETUP_LOG));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record() -> Record {
        Record { outcome: Outcome::Failed, from: "0.60.88".into(), to: "0.60.89".into(), finished_unix: 100, reason: "the installer ended with code 7".into(), starting: Starting::Old }
    }

    #[test]
    fn the_record_reads_what_the_script_writes_and_its_names_are_fixed() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(record_dir(dir.path())).unwrap();
        // PowerShell's `ConvertTo-Json -Compress`, as the script writes it.
        let text = r#"{"outcome":"failed","from":"0.60.88","to":"0.60.89","finished_unix":100,"reason":"the installer ended with code 7","starting":"old"}"#;
        std::fs::write(record_dir(dir.path()).join(RESULT_FILE), text).unwrap();
        assert_eq!(read(dir.path()), Some(record()));
        write(dir.path(), &Record { reason: "another".into(), ..record() }).unwrap();
        assert_eq!(read(dir.path()).unwrap().reason, "another", "a newer record takes the older one's place");
        let none = serde_json::to_string(&Record { starting: Starting::Nothing, ..record() }).unwrap();
        assert!(none.contains("\"starting\":\"none\""), "{none}");
        clear(dir.path());
        assert_eq!(read(dir.path()), None);
    }

    #[test]
    fn a_byte_order_mark_a_corrupt_record_and_a_missing_one() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(read(dir.path()), None);
        std::fs::create_dir_all(record_dir(dir.path())).unwrap();
        let path = record_dir(dir.path()).join(RESULT_FILE);
        std::fs::write(&path, format!("\u{feff}{}", serde_json::to_string(&record()).unwrap())).unwrap();
        assert_eq!(read(dir.path()), Some(record()));
        std::fs::write(&path, "{ not json").unwrap();
        assert_eq!(read(dir.path()), None);
        std::fs::write(&path, r#"{"outcome":"failed"}"#).unwrap();
        assert_eq!(read(dir.path()), None);
    }
}
