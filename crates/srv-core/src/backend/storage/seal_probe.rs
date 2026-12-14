// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Checks a candidate Vault key against the sealed data on this machine (a key restore's verification,
//! `SPEC_VAULT_KEY_BACKUP_AND_RESTORE_2026_12_14.md` §3.4). Every sealed row anywhere in the stores —
//! Vault entries and earlier versions, connector tokens and clients, the signing keys (channel, host and
//! `wan.db`), agent identity tokens, agent and pane environments, sealed provider sign-ins, and file-store
//! entries sealed with the Vault key — must open with the key. A row that is still plain (not yet sealed)
//! passes, not fails. Nothing here writes or deletes; it only opens.

use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{Connection, OpenFlags};

use super::error::StoreError;
use super::store::Store;
use crate::backend::vault::seal;

/// How many sealed rows were checked and the first that did not open, described in words (no reset,
/// no value).
#[derive(Default, Debug, Clone, PartialEq, Eq)]
pub struct SealedProbe {
    pub checked: usize,
    pub first_failure: Option<String>,
}

impl SealedProbe {
    pub fn note_checked(&mut self, n: usize) {
        self.checked += n;
    }

    pub fn note_failure(&mut self, what: impl Into<String>) {
        if self.first_failure.is_none() {
            self.first_failure = Some(what.into());
        }
    }

    pub fn merge(&mut self, other: SealedProbe) {
        self.checked += other.checked;
        if self.first_failure.is_none() {
            self.first_failure = other.first_failure;
        }
    }

    pub fn passed(&self) -> bool {
        self.first_failure.is_none()
    }
}

/// Whether `table` exists in this database (a channel store or the identity store has only some of them).
pub(crate) fn table_exists(conn: &Connection, table: &str) -> Result<bool, StoreError> {
    let n: i64 = conn.query_row(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
        [table],
        |r| r.get(0),
    )?;
    Ok(n > 0)
}

/// Every sealed row in `conn`'s database (whichever of the sealed tables this store has), opened with `key`.
pub fn probe_connection(conn: &Connection, key: &seal::Key) -> Result<SealedProbe, StoreError> {
    let mut probe = SealedProbe::default();
    probe.merge(super::vault::probe_sealed(conn, key)?);
    probe.merge(super::connector_tokens::probe_sealed(conn, key)?);
    probe.merge(super::signing_key_seal::probe_object_signing_keys(conn, key)?);
    probe.merge(super::signing_key_seal::probe_wan_signing_keys(conn, key)?);
    probe.merge(super::host_lan_keys::probe_sealed(conn, key)?);
    probe.merge(super::agent_tokens::probe_sealed(conn, key)?);
    probe.merge(super::env_seal::probe_sealed(conn, key)?);
    probe.merge(super::block_env_seal::probe_sealed(conn, key)?);
    probe.merge(super::sealed_signins::probe_sealed(conn, key)?);
    Ok(probe)
}

/// Check the file store's entries against a candidate Vault key (a restore's verification): every file
/// sealed with the Vault key must open with `key`; a plain file, or one sealed by `systemd-creds` or
/// DPAPI, is not checked and passes. No file store (the keychain is the store) has nothing to check.
pub fn probe_vault_sealed_entries(key: &seal::Key) -> Result<SealedProbe, String> {
    let Some(dir) = crate::identity::secret_store::file_store_dir() else { return Ok(SealedProbe::default()) };
    let mut probe = SealedProbe::default();
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(probe),
        Err(e) => return Err(format!("secret store read failed: {e}")),
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.len() != 64 || !name.bytes().all(|b| b.is_ascii_hexdigit()) {
            continue;
        }
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let bytes = std::fs::read(&path).map_err(|e| format!("secret store read failed: {e}"))?;
        if !bytes.starts_with(crate::identity::secret_sealing::VAULT_MARKER) {
            continue;
        }
        probe.note_checked(1);
        if crate::identity::secret_sealing::vault_open_with(key, &name, bytes).is_err() {
            probe.note_failure("a secret-store entry sealed with the Vault key");
        }
    }
    Ok(probe)
}

/// The sealed environments a shared definition record holds (`<definitions>/<id>.json`), in `dir`.
pub fn probe_definitions_dir(dir: &Path, key: &seal::Key) -> Result<SealedProbe, String> {
    let mut probe = SealedProbe::default();
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(probe),
        Err(e) => return Err(format!("could not read the shared definitions ({e})")),
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() || path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let Ok(bytes) = std::fs::read(&path) else { continue };
        let Ok(record) = serde_json::from_slice::<serde_json::Value>(&bytes) else { continue };
        let Some(data) = record.get("data") else { continue };
        let Some(id) = data.get("id").and_then(|v| v.as_str()) else { continue };
        let Some(content) = data.get("content").and_then(|v| v.as_array()) else { continue };
        for c in content {
            if c.get("content_type").and_then(|v| v.as_str()) != Some(crate::backend::agent_env::CONTENT_TYPE) {
                continue;
            }
            let Some(text) = c.get("content").and_then(|v| v.as_str()) else { continue };
            match super::env_seal::probe_cell(key, id, text) {
                Ok(true) => probe.note_checked(1),
                Ok(false) => {}
                Err(_) => {
                    probe.note_checked(1);
                    probe.note_failure(format!("the environment of the agent {id:?} in the shared definition"));
                }
            }
        }
    }
    Ok(probe)
}

/// What a restore checks when the server is not running: the database files it reads, the shared
/// definitions directory, and the configured secret store's own files.
#[derive(Debug, Clone)]
pub struct ProbePaths {
    pub identity_store: PathBuf,
    pub objects: PathBuf,
    pub wan: PathBuf,
    pub definitions: PathBuf,
}

/// [`probe_connection`] over the files, read-only, plus the definitions directory and the file store's
/// entries sealed with the Vault key. Missing files are nothing to check; a file that exists is opened
/// read-only (a file that cannot be read is an error, never skipped).
pub fn probe_paths(paths: &ProbePaths, key: &seal::Key) -> Result<SealedProbe, String> {
    let mut probe = SealedProbe::default();
    for file in [&paths.identity_store, &paths.objects, &paths.wan] {
        if !file.exists() {
            continue;
        }
        let conn = Connection::open_with_flags(file, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map_err(|e| format!("could not open the sealed data to check it ({e})"))?;
        let _ = conn.busy_timeout(Duration::from_secs(2));
        probe.merge(probe_connection(&conn, key).map_err(|e| format!("could not check the sealed data ({e})"))?);
    }
    probe.merge(probe_definitions_dir(&paths.definitions, key)?);
    probe.merge(probe_vault_sealed_entries(key)?);
    Ok(probe)
}

impl Store {
    /// Every sealed row this store, its host key table, its `wan.db` and its shared definition registry
    /// hold, opened with `key` (see [`SealedProbe`]).
    pub(crate) fn probe_sealed_rows(&self, key: &seal::Key) -> Result<SealedProbe, StoreError> {
        let mut probe = {
            let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
            probe_connection(&conn, key)?
        };
        if let Some(defs) = self.shared_def_registry() {
            match probe_definitions_dir(defs.root(), key) {
                Ok(more) => probe.merge(more),
                Err(e) => return Err(StoreError::Other(e)),
            }
        }
        if let Some(wan) = self.wan_identity() {
            probe.merge(wan.probe_sealed_with(key)?);
        }
        Ok(probe)
    }
}
