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

/// Whether `table` has `column`. A table that predates the sealed column (an older version's store
/// kept under the home) holds only plain rows, which pass; the probe must not query a column it lacks.
pub(crate) fn column_exists(conn: &Connection, table: &str, column: &str) -> Result<bool, StoreError> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let name: String = row.get(1)?;
        if name == column {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Every sealed row in `conn`'s database (whichever of the sealed tables this store has), opened with `key`.
pub fn probe_connection(conn: &Connection, key: &seal::Key) -> Result<SealedProbe, StoreError> {
    let mut probe = SealedProbe::default();
    probe.merge(super::vault::probe_sealed(conn, key)?);
    probe.merge(super::connector_tokens::probe_sealed(conn, key)?);
    probe.merge(super::contact_lobby::probe_sealed(conn, key)?);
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

/// What a restore checks: the AgentMux home (every channel and installed version's sealed stores are
/// under it), the shared folder, and any explicit database files (`--data-dir` when it is not under the
/// home, or the live stores' files).
#[derive(Debug, Clone, Default)]
pub struct ProbePaths {
    pub home_dir: Option<PathBuf>,
    pub shared_dir: Option<PathBuf>,
    pub extra: Vec<PathBuf>,
}

/// The AgentMux home a store's database file belongs to: the parent of the `channels` or `dev` folder
/// above it (`<home>/channels/<channel>/versions/<version>/data/db/objects.db`, or
/// `<home>/dev/<branch>/data/db/objects.db`).
pub fn agentmux_home_from_db_path(db: &Path) -> Option<PathBuf> {
    let mut dev: Option<&Path> = None;
    for anc in db.ancestors().skip(1) {
        let name = anc.file_name().and_then(|n| n.to_str());
        if name == Some("channels") && anc.parent().and_then(|p| p.file_name()).and_then(|n| n.to_str()) != Some("channels") {
            return anc.parent().map(Path::to_path_buf);
        }
        if name == Some("dev") && dev.is_none() {
            dev = Some(anc);
        }
    }
    dev.and_then(|d| d.parent().map(Path::to_path_buf))
}

/// Every sealed-store database under `home`: shared identity store, legacy root-level files, and each
/// channel/dev/version folder's `data/db/objects.db` and `wan-identity/wan.db`. Missing folders are
/// skipped; only existing files are returned.
fn db_files_under(home: &Path) -> Vec<PathBuf> {
    let mut files = vec![home.join("shared").join("identity-store.db")];
    files.extend(legacy_root_files(home));
    for group in ["channels", "dev"] {
        if let Ok(entries) = std::fs::read_dir(home.join(group)) {
            for e in entries.flatten() {
                let base = e.path();
                if base.is_dir() {
                    files.extend(channel_db_files(&base));
                }
            }
        }
    }
    files.retain(|p| p.is_file());
    files.sort();
    files.dedup();
    files
}

/// The sealed-store databases at the top of `home`, from before channels had folders: the root-level files and each
/// installed version's.
fn legacy_root_files(home: &Path) -> Vec<PathBuf> {
    let mut files = vec![home.join("data").join("db").join("objects.db"), home.join("wan-identity").join("wan.db")];
    if let Ok(entries) = std::fs::read_dir(home.join("versions")) {
        for e in entries.flatten() {
            if e.path().is_dir() {
                files.extend(channel_db_files(&e.path()));
            }
        }
    }
    files
}

/// Where one channel, dev or version folder keeps its sealed-store databases.
fn channel_db_files(base: &Path) -> Vec<PathBuf> {
    let mut files = vec![base.join("wan-identity").join("wan.db"), base.join("data").join("db").join("objects.db")];
    if let Ok(versions) = std::fs::read_dir(base.join("versions")) {
        for v in versions.flatten() {
            let vdir = v.path();
            if vdir.is_dir() {
                files.push(vdir.join("data").join("db").join("objects.db"));
                files.push(vdir.join("wan-identity").join("wan.db"));
            }
        }
    }
    files
}

/// `paths` narrowed to what is sealed with `channel`'s Vault key. Each channel keeps its own (`keychain_name`), but for
/// `stable` and the headless service, which share one and the shared folder. `instance_dir` is the channel's own folder.
pub(crate) fn of_channel(paths: ProbePaths, channel: &str, instance_dir: Option<&Path>) -> ProbePaths {
    let legacy = agentmux_common::data_paths::owns_legacy_state(channel);
    let machine_wide = paths.home_dir.as_ref().map(|home| home.join("shared"));
    let mut shared_dir = paths.shared_dir.filter(|dir| legacy || machine_wide.as_ref() != Some(dir));
    let mut extra = paths.extra;
    if let Some(dir) = instance_dir {
        extra.extend(channel_db_files(dir));
    }
    if let (true, Some(home)) = (legacy, &paths.home_dir) {
        extra.extend(legacy_root_files(home));
        for name in [agentmux_common::data_paths::STABLE_CHANNEL, agentmux_common::data_paths::HEADLESS_CHANNEL] {
            extra.extend(channel_db_files(&home.join("channels").join(name)));
        }
        shared_dir = shared_dir.or(machine_wide);
    }
    ProbePaths { home_dir: None, shared_dir, extra }
}

/// The sealed-store databases and shared definition directories under `paths`: what [`probe_paths`] checks and
/// a Vault key reset discards from ([`super::seal_discard`]).
pub(super) fn sealed_places(paths: &ProbePaths) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let mut files: Vec<PathBuf> = paths.extra.iter().filter(|p| p.is_file()).cloned().collect();
    if let Some(home) = &paths.home_dir {
        files.extend(db_files_under(home));
    }
    let mut shared_dirs: Vec<PathBuf> = Vec::new();
    if let Some(shared) = &paths.shared_dir {
        shared_dirs.push(shared.clone());
    }
    if let Some(home) = &paths.home_dir {
        shared_dirs.push(home.join("shared"));
    }
    shared_dirs.sort();
    shared_dirs.dedup();
    let mut definition_dirs = Vec::new();
    for shared in &shared_dirs {
        let id = shared.join("identity-store.db");
        if id.is_file() {
            files.push(id);
        }
        definition_dirs.push(shared.join("agents").join("definitions"));
    }
    files.sort();
    files.dedup();
    (files, definition_dirs)
}

/// [`probe_connection`] over every sealed-store file under the home, the shared identity store, the
/// shared definitions directory and the file store's entries sealed with the Vault key, plus any extra
/// database files. Missing files are nothing to check; a file that exists is opened read-only (a file
/// that cannot be read is an error, never skipped).
pub fn probe_paths(paths: &ProbePaths, key: &seal::Key) -> Result<SealedProbe, String> {
    let mut probe = SealedProbe::default();
    let (files, definition_dirs) = sealed_places(paths);
    for dir in &definition_dirs {
        probe.merge(probe_definitions_dir(dir, key)?);
    }
    for file in files {
        let conn = Connection::open_with_flags(&file, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map_err(|e| format!("could not open the sealed data to check it ({e})"))?;
        let _ = conn.busy_timeout(Duration::from_secs(2));
        probe.merge(probe_connection(&conn, key).map_err(|e| format!("could not check the sealed data ({e})"))?);
    }
    probe.merge(probe_vault_sealed_entries(key)?);
    Ok(probe)
}

/// The database file an open `Store` reads (None for an in-memory store).
pub(crate) fn store_db_path(store: &Store) -> Option<PathBuf> {
    let conn = store.conn.lock().unwrap_or_else(|e| e.into_inner());
    conn.path().filter(|p| !p.is_empty()).map(PathBuf::from)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_restore_probes_the_stores_of_every_channel_and_version_under_the_home() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let db_dir = home.join("channels").join("dev").join("versions").join("0.0.2").join("data").join("db");
        std::fs::create_dir_all(&db_dir).unwrap();
        let db = db_dir.join("objects.db");
        let key: seal::Key = zeroize::Zeroizing::new([7u8; 32]);
        {
            let conn = Connection::open(&db).unwrap();
            conn.execute_batch("CREATE TABLE db_vault_entries (id TEXT PRIMARY KEY, sealed BLOB NOT NULL);").unwrap();
            let sealed = seal::seal(
                &key,
                "e1",
                &seal::Parts(std::collections::BTreeMap::from([("value".to_string(), "secret".to_string())])),
            )
            .unwrap();
            conn.execute("INSERT INTO db_vault_entries (id, sealed) VALUES (?1, ?2)", rusqlite::params!["e1", sealed])
                .unwrap();
        }
        // An older version's store whose tables predate the `sealed` column holds only plain rows:
        // it must pass, not fail on a missing column.
        let old_dir = home.join("channels").join("dev").join("versions").join("0.0.1").join("data").join("db");
        std::fs::create_dir_all(&old_dir).unwrap();
        {
            let conn = Connection::open(old_dir.join("objects.db")).unwrap();
            conn.execute_batch(
                "CREATE TABLE db_agent_tokens (agent_id TEXT PRIMARY KEY, token TEXT NOT NULL);
                 CREATE TABLE db_vault_entries (id TEXT PRIMARY KEY);
                 CREATE TABLE db_agent_lan_keys (agent_id TEXT PRIMARY KEY, private_key TEXT NOT NULL);",
            )
            .unwrap();
        }
        assert_eq!(agentmux_home_from_db_path(&db), Some(home.to_path_buf()));
        let old_db = old_dir.join("objects.db");
        let files = db_files_under(home);
        assert!(files.contains(&db) && files.contains(&old_db), "every channel/version store is found: {files:?}");
        let conn = Connection::open(&db).unwrap();
        let ok = probe_connection(&conn, &key).unwrap();
        assert_eq!(ok.checked, 1);
        let wrong: seal::Key = zeroize::Zeroizing::new([8u8; 32]);
        let bad = probe_connection(&conn, &wrong).unwrap();
        assert_eq!(bad.checked, 1);
        assert!(bad.first_failure.is_some(), "a sealed row in another channel/version is checked too");
        let old_conn = Connection::open(&old_db).unwrap();
        let old = probe_connection(&old_conn, &wrong).unwrap();
        assert!(old.passed(), "an older store's tables without a sealed column are plain and pass");
    }
}
