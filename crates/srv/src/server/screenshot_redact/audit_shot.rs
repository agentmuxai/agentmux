// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The audit picture of a sign-in: one screenshot of the pane after the step, taken by AgentMux on its own
//! initiative (the sign-in autonomy spec's audit section), kept for the person.
//!
//! It composes what exists: the host's pane capture, and the blackout of secret fields every agent screenshot goes
//! through (`redact_host_screenshot`). A capture the host could not check for secret fields is not stored. The PNG is
//! named by its own SHA-256 and kept under `<mux data dir>/audit/signin-shots/`, a folder no agent route hands a path
//! to, and is pruned after 30 days. Nothing here is returned to an agent: the Vault's history row carries `refs()`.

// The Vault's sign-in history calls `take` and `read` (the lease and audit build, #49972); until it lands nothing does.
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::server::ui_handlers::{get_host_ipc, proxy_to_host_timeout};
use crate::server::AppState;

/// How long a picture is kept.
pub(crate) const RETENTION: Duration = Duration::from_secs(30 * 24 * 60 * 60);

const CAPTURE_TIMEOUT: Duration = Duration::from_secs(20);

/// A stored picture: what the history row needs to find it again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AuditShot {
    /// Lowercase hex SHA-256 of the stored (masked) PNG.
    pub sha256: String,
    /// The file name inside the audit folder: `<sha256>.png`.
    pub file: String,
    pub bytes: u64,
    /// Unix seconds it was stored.
    pub at: u64,
}

impl AuditShot {
    /// The short references a history row's `refs` carries for this picture.
    pub fn refs(&self) -> Vec<String> {
        vec![format!("shot:{}", self.sha256)]
    }
}

/// The folder the pictures live in.
pub(crate) fn dir() -> PathBuf {
    crate::backend::base::get_mux_data_dir().join("audit/signin-shots")
}

/// One masked screenshot of `pane` (a browser pane's block id), stored. `Err` says why there is none; a sign-in
/// goes on without it.
pub(crate) async fn take(state: &AppState, pane: &str) -> Result<AuditShot, String> {
    let host = get_host_ipc(state).await?;
    let answer = proxy_to_host_timeout(state, &host, "screenshot", json!({ "block_id": pane }), Some(CAPTURE_TIMEOUT)).await?;
    if answer.get("ok").and_then(|v| v.as_bool()) != Some(true) {
        let why = answer.get("error").and_then(|v| v.as_str()).unwrap_or("unknown host error");
        return Err(format!("no picture of the pane: {why}"));
    }
    let encoded = answer.pointer("/data/png_base64").and_then(|v| v.as_str()).unwrap_or_default().to_string();
    if encoded.is_empty() {
        return Err("no picture of the pane: the host returned no image".to_string());
    }
    let bytes = base64::engine::general_purpose::STANDARD.decode(&encoded).map_err(|e| format!("no picture of the pane: {e}"))?;
    let (bytes, _) = super::redact_host_screenshot(&answer, bytes, encoded)?;
    store(&dir(), &bytes)
}

/// Write `png` into `folder` under its own hash, and drop what is older than [`RETENTION`]. The same picture twice is
/// one file.
fn store(folder: &Path, png: &[u8]) -> Result<AuditShot, String> {
    std::fs::create_dir_all(folder).map_err(|e| format!("create the audit folder: {e}"))?;
    let sha256 = hex::encode(Sha256::digest(png));
    let file = format!("{sha256}.png");
    let path = folder.join(&file);
    if !path.exists() {
        std::fs::write(&path, png).map_err(|e| format!("write the audit picture: {e}"))?;
    }
    prune(folder, SystemTime::now(), RETENTION);
    let at = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    Ok(AuditShot { sha256, file, bytes: png.len() as u64, at })
}

/// Delete the `*.png` files in `folder` last written more than `max_age` before `now`. Best-effort.
fn prune(folder: &Path, now: SystemTime, max_age: Duration) {
    let Ok(entries) = std::fs::read_dir(folder) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("png") {
            continue;
        }
        let Ok(modified) = entry.metadata().and_then(|m| m.modified()) else { continue };
        if now.duration_since(modified).is_ok_and(|age| age > max_age) {
            let _ = std::fs::remove_file(&path);
        }
    }
}

/// Whether `file` is a name this module wrote: 64 lowercase hex digits and `.png`, nothing that names a path.
pub(crate) fn is_audit_file_name(file: &str) -> bool {
    file.strip_suffix(".png").is_some_and(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
}

/// A stored picture's bytes, for the person's own Vault history view. Not for an agent route.
pub(crate) fn read(file: &str) -> Result<Vec<u8>, String> {
    read_from(&dir(), file)
}

fn read_from(folder: &Path, file: &str) -> Result<Vec<u8>, String> {
    if !is_audit_file_name(file) {
        return Err("not an audit picture's name".to_string());
    }
    std::fs::read(folder.join(file)).map_err(|e| format!("the picture is gone or unreadable: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG: &[u8] = b"\x89PNG not really, only bytes";

    #[test]
    fn a_stored_picture_is_named_by_its_hash_and_read_back() {
        let tmp = tempfile::tempdir().unwrap();
        let shot = store(tmp.path(), PNG).unwrap();
        assert_eq!(shot.sha256, hex::encode(Sha256::digest(PNG)));
        assert_eq!(shot.file, format!("{}.png", shot.sha256));
        assert_eq!(shot.bytes, PNG.len() as u64);
        assert_eq!(shot.refs(), vec![format!("shot:{}", shot.sha256)]);
        assert_eq!(read_from(tmp.path(), &shot.file).unwrap(), PNG);
    }

    #[test]
    fn the_same_picture_twice_is_one_file() {
        let tmp = tempfile::tempdir().unwrap();
        let (a, b) = (store(tmp.path(), PNG).unwrap(), store(tmp.path(), PNG).unwrap());
        assert_eq!(a.file, b.file);
        assert_eq!(std::fs::read_dir(tmp.path()).unwrap().count(), 1);
    }

    #[test]
    fn only_a_name_this_module_wrote_is_read() {
        let hash = "a".repeat(64);
        assert!(is_audit_file_name(&format!("{hash}.png")));
        for bad in ["", "x.png", "../etc/passwd", &format!("{hash}.jpg"), &format!("{}.png", "A".repeat(64)), &format!("..\\{hash}.png"), &format!("{}.png", "a".repeat(63))] {
            assert!(!is_audit_file_name(bad), "{bad}");
            assert!(read_from(Path::new("."), bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_picture_older_than_the_retention_goes_and_a_newer_one_stays() {
        let tmp = tempfile::tempdir().unwrap();
        let shot = store(tmp.path(), PNG).unwrap();
        let stray = tmp.path().join("notes.txt");
        std::fs::write(&stray, "kept").unwrap();
        let path = tmp.path().join(&shot.file);
        let now = SystemTime::now();
        prune(tmp.path(), now, RETENTION);
        assert!(path.exists(), "a fresh picture stays");
        prune(tmp.path(), now + RETENTION + Duration::from_secs(60), RETENTION);
        assert!(!path.exists(), "a picture past 30 days goes");
        assert!(stray.exists(), "only pictures are pruned");
    }
}
