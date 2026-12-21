// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The raw profile file of `Debug profile` (docs/specs/SPEC_ATTACH_TO_LIVE_INSTANCE_2026_12_19.md, section 2.2): the fuller call tree
//! the host reduces a profile to (function and file names, self time and samples; no address, line, argument or value), written to a
//! file in the attach's own folder under the instance's data folder, so an agent can read past the top twenty. The answer carries the
//! path. A folder is removed a day after its last write, whenever the next profile is written.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde_json::Value;

/// The folder under the data folder that holds the attaches' own folders.
const ROOT_NAME: &str = "debug-attach";
/// How long an attach's folder is kept after its last write.
const KEEP: Duration = Duration::from_secs(24 * 3600);

/// Writes `raw` as `profile-<now_ms>.json` in the folder of the attach `attach_id` under `root`, and removes the folders there that
/// have not been written for `KEEP`. The path of the file.
pub(super) fn write_in(root: &Path, attach_id: &str, raw: &Value, now_ms: i64) -> std::io::Result<PathBuf> {
    // An attach id is a uuid; anything else is not made into a folder name.
    if attach_id.is_empty() || !attach_id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "attach id is not a plain name"));
    }
    let dir = root.join(attach_id);
    std::fs::create_dir_all(&dir)?;
    let file = dir.join(format!("profile-{now_ms}.json"));
    std::fs::write(&file, serde_json::to_vec(raw).map_err(std::io::Error::other)?)?;
    prune(root, &dir, SystemTime::now(), KEEP);
    Ok(file)
}

/// Removes the folders under `root`, other than `keep_dir`, whose newest write is older than `older_than` before `now`.
fn prune(root: &Path, keep_dir: &Path, now: SystemTime, older_than: Duration) {
    let Ok(entries) = std::fs::read_dir(root) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path == keep_dir || !path.is_dir() {
            continue;
        }
        let newest = std::fs::read_dir(&path)
            .map(|files| files.flatten().filter_map(|f| f.metadata().ok()?.modified().ok()).max())
            .ok()
            .flatten()
            .or_else(|| entry.metadata().ok()?.modified().ok());
        if newest.is_some_and(|t| now.duration_since(t).is_ok_and(|age| age > older_than)) {
            let _ = std::fs::remove_dir_all(&path);
        }
    }
}

/// Writes the raw profile for an attach under this instance's data folder; `None` when there is no data folder or the write failed
/// (the profile's answer is complete without the file).
pub(super) async fn write(attach_id: &str, raw: Value) -> Option<PathBuf> {
    let root = agentmux_common::data_paths::DataPaths::from_env()?.data_dir.join(ROOT_NAME);
    let id = attach_id.to_string();
    let now_ms = agentmux_common::time::now_ms();
    tokio::task::spawn_blocking(move || write_in(&root, &id, &raw, now_ms)).await.ok()?.map_err(|e| tracing::warn!(error = %e, "[debug-attach] raw profile not written")).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_raw_profile_is_written_in_the_attachs_own_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let path = write_in(tmp.path(), "a1b2-c3", &json!({ "nodes": [] }), 1234).unwrap();
        assert_eq!(path, tmp.path().join("a1b2-c3").join("profile-1234.json"));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), r#"{"nodes":[]}"#);
    }

    #[test]
    fn an_id_that_is_not_a_plain_name_makes_no_folder() {
        let tmp = tempfile::tempdir().unwrap();
        for bad in ["", "../x", "a/b", "a\\b", "a b"] {
            assert!(write_in(tmp.path(), bad, &json!({}), 1).is_err(), "{bad:?}");
        }
        assert_eq!(std::fs::read_dir(tmp.path()).unwrap().count(), 0);
    }

    #[test]
    fn a_folder_not_written_for_a_day_is_removed_and_a_newer_one_stays() {
        let tmp = tempfile::tempdir().unwrap();
        write_in(tmp.path(), "old", &json!({}), 1).unwrap();
        write_in(tmp.path(), "new", &json!({}), 2).unwrap();
        let now = SystemTime::now() + Duration::from_secs(2 * 24 * 3600);
        // Two days on, with a third attach's folder as the one being written: both earlier folders are past a day.
        std::fs::create_dir(tmp.path().join("mine")).unwrap();
        prune(tmp.path(), &tmp.path().join("mine"), now, KEEP);
        assert!(!tmp.path().join("old").exists() && !tmp.path().join("new").exists());
        assert!(tmp.path().join("mine").exists(), "the folder being written is never pruned");
        // Right after a write, nothing else is old.
        write_in(tmp.path(), "a", &json!({}), 3).unwrap();
        write_in(tmp.path(), "b", &json!({}), 4).unwrap();
        assert!(tmp.path().join("a").exists());
    }
}
