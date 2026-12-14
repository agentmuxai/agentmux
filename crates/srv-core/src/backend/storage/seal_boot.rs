// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What every "seal a secret that sat in the database" pass shares: when it may make the Vault key,
//! how it finds the key at boot without ever waiting on a person, and how it scrubs the file of the
//! plaintext it just cleared (`secure_delete`, `VACUUM`, a truncating WAL checkpoint, and a marker
//! row so a rewrite that could not run is retried at the next start).
//!
//! Used by the agent identity tokens (`agent_tokens.rs`) and the agent environments
//! (`env_seal.rs`). It adds no OS secret-store item and no prompt: the key is the Vault key the
//! build already keeps (`backend::vault::seal`).

use rusqlite::params;

use super::error::StoreError;
use super::store::Store;

use crate::backend::vault::seal;

use agentmux_common::time::now_secs;

/// A key may be made only while the Vault has no entries and no agent data is sealed with it: one made
/// over either would leave every one of them unopenable. A count that cannot be read is not a licence
/// to create one. [`seal::key`] refuses to make a key by the same rule once [`seal::note_sealed_data`]
/// has been called, so the Vault's own paths are held to it too.
pub(super) fn may_create_vault_key(vault: &Store) -> bool {
    may_create_vault_key_for(vault, seal::sealed_data_exists())
}

/// The same rule with the process's sealed-data flag passed in, so a test can check the Vault-emptiness
/// half without depending on whichever other test in the binary set the flag.
pub(super) fn may_create_vault_key_for(vault: &Store, sealed_data: bool) -> bool {
    !sealed_data && vault.vault_count().map(|n| n == 0).unwrap_or(false)
}

/// Whether a Vault key may be made at startup, which must never wait on a
/// person. The file store is a file write. The OS stores on Windows create a
/// new item without asking. A Linux Secret Service can be locked and block the
/// write on an unlock prompt, so there the key is left to a Vault operation and
/// the tokens are sealed at the next start after it exists.
///
/// macOS is release builds only. The Keychain item is trusted by the build that
/// wrote it, so a dev or unsigned build that made the key first would leave the
/// installed (signed) app with "saved by a different build" when the person
/// opens the Vault. The file store is the exception: it is that build's own
/// file, so `task dev` is unaffected.
pub(super) fn may_make_key_at_boot() -> bool {
    may_make_key_at_boot_for(
        crate::identity::secret_store::backend_name(),
        std::env::consts::OS,
        !cfg!(debug_assertions),
    )
}

/// The policy above as a pure function, so every target's answer is tested on
/// any runner. `backend` is `secret_store::backend_name()`, `target_os` is
/// `std::env::consts::OS`, and `release` is `!cfg!(debug_assertions)`.
pub(super) fn may_make_key_at_boot_for(backend: &str, target_os: &str, release: bool) -> bool {
    if backend == "file" {
        return true;
    }
    match target_os {
        // Trusted by the build that wrote it, so a non-release build must wait
        // for a Vault operation to make the key.
        "macos" => release,
        // A locked Secret Service can block the write on an unlock prompt.
        "linux" => false,
        _ => true,
    }
}

/// Whether a boot pass may read the OS secret store at all, for the same reasons as
/// [`may_make_key_at_boot`]: a locked Secret Service or a macOS item written by another build can
/// wait on a person. The file store is this build's own, so it always may.
pub fn may_run_boot_pass() -> bool {
    may_make_key_at_boot()
}

/// Rewrites the database so it holds nothing of the plaintext just cleared: `VACUUM` with
/// `secure_delete` on rewrites the file, then a truncating checkpoint drops the WAL frames.
///
/// The checkpoint reports a busy connection in its first column instead of failing, so it is read
/// as a query: a busy result means the WAL may still hold the value, and the pass is a failure.
pub(super) fn rewrite_database(conn: &rusqlite::Connection) -> Result<(), StoreError> {
    conn.execute_batch("VACUUM;")?;
    let busy: i64 = conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get(0))?;
    if busy != 0 {
        return Err(StoreError::Other(
            "the WAL checkpoint is busy: another connection holds a read transaction".to_string(),
        ));
    }
    Ok(())
}

/// `secure_delete`'s value: 0 OFF, 1 ON, 2 FAST. A persistent setting, so a
/// pass that turns it on puts the old value back.
pub(super) fn secure_delete(conn: &rusqlite::Connection) -> Result<i64, StoreError> {
    Ok(conn.query_row("PRAGMA secure_delete", [], |r| r.get(0))?)
}

pub(super) fn set_secure_delete(conn: &rusqlite::Connection, value: i64) -> Result<(), StoreError> {
    let value = match value {
        2 => "FAST",
        1 => "ON",
        _ => "OFF",
    };
    conn.execute_batch(&format!("PRAGMA secure_delete={value};"))?;
    Ok(())
}

/// The Vault key for a boot pass that has `plaintext_rows` rows to seal and `sealed_rows` already
/// sealed, or `None` when it is not available (every row then stays as it is, and `what` names the
/// data in the log). Nothing is read from the OS secret store when there is nothing to seal or open.
///
/// A key already read this process is used. Else the stored key is read. A new key is made only to
/// seal a plaintext row, only while `vault` has no entries (a new key could not open what an old one
/// sealed), and only where that cannot wait on a person at startup ([`may_make_key_at_boot`]).
pub(crate) fn boot_key(vault: &Store, plaintext_rows: i64, sealed_rows: i64, what: &str) -> Option<seal::Key> {
    if plaintext_rows == 0 && sealed_rows == 0 {
        return None;
    }
    if sealed_rows > 0 {
        seal::note_sealed_data();
    }
    if let Some(key) = seal::cached() {
        return Some(key);
    }
    let missing = match seal::key(false) {
        Ok(key) => return Some(key),
        Err(missing) => missing,
    };
    if plaintext_rows > 0 && may_create_vault_key(vault) {
        if may_make_key_at_boot() {
            return match seal::key(true) {
                Ok(key) => Some(key),
                Err(e) => {
                    tracing::warn!(error = %e, "identity: the Vault key could not be made; {what} stay plaintext");
                    None
                }
            };
        }
        // A Linux keychain may be locked: making the key would wait on a person at startup. A
        // Vault operation makes it, and the next start seals what is here.
        tracing::info!("identity: the Vault key is not made at startup here; {what} stay plaintext until a Vault operation makes it");
        return None;
    }
    tracing::warn!(error = %missing, "identity: the Vault key is unavailable; {what} stay as they are");
    None
}

impl Store {
    /// Whether any agent data sealed with the Vault key exists in this store or in the shared definition registry,
    /// and, if it does, records that for the process ([`seal::note_sealed_data`]) so no new Vault key is made. Called
    /// once at startup, before any pass that may make the key and before any Vault path can.
    pub fn note_sealed_agent_data(&self) -> bool {
        let tokens: i64 = self
            .conn
            .lock()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM db_agent_tokens WHERE length(sealed) > 0", [], |r| r.get(0))
            .unwrap_or(0);
        let any = tokens > 0 || self.sealed_env_count() > 0 || self.sealed_signing_key_count() > 0;
        if any {
            seal::note_sealed_data();
        }
        any
    }

    /// How many signing private keys this store, the host's key table and the WAN identity store hold sealed with
    /// the Vault key ([`super::signing_key_seal`]). A count that cannot be read is 0: the boot pass then logs it and
    /// the pass itself refuses to make a key over data it could not count.
    pub fn sealed_signing_key_count(&self) -> i64 {
        let mut count = 0;
        if let Ok(conn) = self.conn.lock() {
            count += super::signing_key_seal::sealed_count(&conn, &super::signing_key_seal::OBJECT_TABLES)
                .unwrap_or(0);
        }
        if let Some(host) = self.host_lan_keys() {
            count += host.sealed_key_count().unwrap_or(0);
        }
        if let Some(wan) = self.wan_identity() {
            count += wan.sealed_key_count().unwrap_or(0);
        }
        count
    }

    /// Whether the process cannot read its sealed signing keys, and why, in the person's terms: set at
    /// boot, and consulted by `GET /agentmux/agents/self/keys` so the agent is told what to do.
    pub fn signing_keys_unavailable(&self) -> Option<String> {
        super::signing_key_seal::unavailable()
    }
}

/// The marker table of the pass for the agent environments (`db_agent_env_seal`, one row, id 1).
pub(super) const ENV_MARKER_TABLE: &str = "db_agent_env_seal";

/// When the rewrite that scrubs what SQLite held of a sealed value last finished, from the one-row
/// marker `table` (one of this module's constants, never input): 0 = not yet. A later start retries
/// the rewrite while it is 0.
pub(super) fn compaction_marker_in(conn: &rusqlite::Connection, table: &str) -> Result<i64, StoreError> {
    match conn.query_row(&format!("SELECT compacted_at FROM {table} WHERE id = 1"), [], |r| r.get(0)) {
        Ok(at) => Ok(at),
        Err(rusqlite::Error::QueryReturnedNoRows) => Ok(0),
        Err(e) => Err(e.into()),
    }
}

pub(super) fn mark_compacted_in(conn: &rusqlite::Connection, table: &str) -> Result<(), StoreError> {
    conn.execute(
        &format!("INSERT INTO {table} (id, compacted_at) VALUES (1, ?1) ON CONFLICT(id) DO UPDATE SET compacted_at = ?1"),
        params![now_secs()],
    )?;
    Ok(())
}

/// Clears what an earlier pass recorded: a pass that sealed new rows describes a file the marker does
/// not, so if the rewrite that follows does not run the next start must retry it.
pub(super) fn clear_compacted_in(conn: &rusqlite::Connection, table: &str) -> Result<(), StoreError> {
    conn.execute(&format!("DELETE FROM {table}"), [])?;
    Ok(())
}
