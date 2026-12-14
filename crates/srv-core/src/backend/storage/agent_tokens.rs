// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Per-agent local identity token, keyed by the agent's UID (`db_agents.id`).
//!
//! Identity M1 of `docs/specs/SPEC_AGENT_IDENTITY_CARRIED_NOT_DERIVED_2026_09_23.md`
//! (§6, §9.1). See `db_agent_tokens` in migrations.rs (OBJECT_SCHEMA_VERSION
//! v37).
//!
//! **What it is.** A secret the server generates for one agent and hands to
//! that agent's process environment at spawn (`AGENTMUX_AGENT_TOKEN`, set by
//! `build_persistent_spawn_env`). Only the server and the agent it spawned
//! ever hold the value, which is what will let a later phase (M4) map
//! token → UID on a request and treat *that* as the caller's identity,
//! instead of trusting an `agent_id` the request body asserts. Spec §2
//! rule 2: identity is proven, not asserted.
//!
//! **What it is not.** Not the cloud Cognito M2M credential in
//! `muxbus/agent_credentials.rs` — that one needs a prior human login and
//! falls back to a shared token by design, both of which disqualify it
//! (spec §0.3). This is minted locally, with no network and no fallback.
//!
//! **Lifetime.** Long-lived for the agent's lifetime and revoked when the
//! agent is deleted (`purge_agent_dependents`), replaced only on request
//! (`agent_token_rotate`), never renewed on a timer:
//! spec §6.3 — expiry mid-task turns a healthy agent silent, and renewal is a
//! liveness dependency on the very path being secured. Persisted here, in
//! the server's own store, so an srv restart does not strand every running
//! agent with a token nothing can verify (same section). This is the
//! server persisting its own secret where only the server reads it — not a
//! name-keyed, agent-readable file in shared space, which §6.3 rules out.
//!
//! **Keyed by UID, not name.** `db_agent_jekt_keys` and the registry entry
//! files are keyed by display name, so two agents sharing a name share one
//! credential (spec §6.3). This table cannot have that defect: `db_agents.id`
//! is a `PRIMARY KEY`, and every non-template row is a UUID.
//!
//! **Read since M4a** through [`TokenIndex`]: a request carrying
//! `X-Agent-Token` is attributed to the UID the token was minted for
//! (spec §6.5.3). Attribution only — an unknown token is treated as absent,
//! never refused.
//!
//! **At rest.** The token is a secret, so `db_agent_tokens.sealed` holds it
//! sealed with the Vault key (`backend::vault::seal`: ChaCha20-Poly1305, a
//! random nonce, and an AAD of `agent-token:<uid>`, so a value moved to
//! another row doesn't open). The plaintext `token` column stays only for a
//! row the migration could not seal (the key was unavailable, or an older
//! build wrote it); [`Store::seal_agent_tokens`] seals every such row at boot,
//! opens each value back before clearing it, and then rewrites the database
//! with `secure_delete` on (VACUUM + a truncating WAL checkpoint) so the
//! plaintext does not survive in a free page or a WAL frame. A mint or rotate
//! after that writes the sealed column only. The keychain is untouched until
//! this store holds a token: no agent, no key read. The plaintext is unsealed
//! into the index and for a spawn's environment, never logged.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, RwLock};

use rusqlite::params;

use super::agent_lan_keys::random_seed_bytes;
use super::error::StoreError;
use super::store::Store;

use crate::backend::vault::seal::{self, Parts};

use agentmux_common::time::now_secs;

/// 32 bytes of CSPRNG randomness from `random_seed_bytes`, hex-encoded
/// (64 chars); hex rather than base64 so the value is safe in any
/// environment-variable or shell context without quoting.
fn random_token() -> String {
    hex::encode(random_seed_bytes())
}

/// What [`seal::seal`] binds a token to: its row's UID. A sealed token moved
/// to another agent's row does not open.
fn token_aad(uid: &str) -> String {
    format!("agent-token:{uid}")
}

fn token_parts(token: &str) -> Parts {
    Parts(BTreeMap::from([("token".to_string(), token.to_string())]))
}

fn seal_token(key: &seal::Key, uid: &str, token: &str) -> Result<Vec<u8>, String> {
    seal::seal(key, &token_aad(uid), &token_parts(token))
}

fn open_token(key: &seal::Key, uid: &str, sealed: &[u8]) -> Result<String, String> {
    let parts = seal::open(key, &token_aad(uid), sealed)?;
    parts.get("token").map(str::to_string).ok_or_else(|| format!("the sealed token of {uid} holds no token"))
}

/// A row of `db_agent_tokens`: the plaintext column (empty for a sealed row)
/// and the sealed bytes.
struct TokenRow {
    token: String,
    sealed: Vec<u8>,
}

fn read_row(conn: &rusqlite::Connection, uid: &str) -> Result<Option<TokenRow>, StoreError> {
    let mut stmt = conn.prepare("SELECT token, sealed FROM db_agent_tokens WHERE agent_id = ?1")?;
    match stmt.query_row(params![uid], |r| Ok(TokenRow { token: r.get(0)?, sealed: r.get(1)? })) {
        Ok(row) => Ok(Some(row)),
        Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// The token a row holds: opened from the sealed column with the key this
/// process has already read, else the plaintext column. An error means the
/// row's token can't be read here — never that the agent has no token.
fn open_row(uid: &str, row: &TokenRow) -> Result<String, String> {
    if !row.sealed.is_empty() {
        let key = seal::cached().ok_or_else(|| "the Vault key is not available".to_string())?;
        return open_token(&key, uid, &row.sealed);
    }
    if row.token.is_empty() {
        return Err(format!("the stored row for {uid} holds no token"));
    }
    Ok(row.token.clone())
}

/// The two column values to write for `token`: sealed alone when a key is
/// already available and the sealed value opens back to the same bytes, else
/// the plaintext column, which [`Store::seal_agent_tokens`] seals at the next
/// start. A token that can't be sealed must never cost an agent its identity
/// or a spawn.
fn columns_for(key: Option<&seal::Key>, uid: &str, token: &str) -> (String, Vec<u8>) {
    let Some(key) = key else {
        return (token.to_string(), Vec::new());
    };
    match seal_token(key, uid, token) {
        Ok(sealed) => match open_token(key, uid, &sealed) {
            Ok(back) if back == token => (String::new(), sealed),
            _ => {
                tracing::warn!(uid, "identity: a sealed agent token did not open back; keeping it plaintext for the next start");
                (token.to_string(), Vec::new())
            }
        },
        Err(e) => {
            tracing::warn!(uid, error = %e, "identity: an agent token could not be sealed; keeping it plaintext for the next start");
            (token.to_string(), Vec::new())
        }
    }
}

/// A key may be made only while the Vault has no entries: one made over
/// entries would leave every one of them unopenable. A count that cannot be
/// read is not a licence to create one.
fn may_create_vault_key(vault: &Store) -> bool {
    vault.vault_count().map(|n| n == 0).unwrap_or(false)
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
fn may_make_key_at_boot() -> bool {
    may_make_key_at_boot_for(
        crate::identity::secret_store::backend_name(),
        std::env::consts::OS,
        !cfg!(debug_assertions),
    )
}

/// The policy above as a pure function, so every target's answer is tested on
/// any runner. `backend` is `secret_store::backend_name()`, `target_os` is
/// `std::env::consts::OS`, and `release` is `!cfg!(debug_assertions)`.
fn may_make_key_at_boot_for(backend: &str, target_os: &str, release: bool) -> bool {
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

/// When the rewrite that scrubs what SQLite held of a sealed token last
/// finished (0 = not yet). A later start retries while it is 0.
fn compaction_marker(conn: &rusqlite::Connection) -> Result<i64, StoreError> {
    match conn.query_row("SELECT compacted_at FROM db_agent_token_seal WHERE id = 1", [], |r| r.get(0)) {
        Ok(at) => Ok(at),
        Err(rusqlite::Error::QueryReturnedNoRows) => Ok(0),
        Err(e) => Err(e.into()),
    }
}

fn mark_compacted(conn: &rusqlite::Connection) -> Result<(), StoreError> {
    conn.execute(
        "INSERT INTO db_agent_token_seal (id, compacted_at) VALUES (1, ?1)
         ON CONFLICT(id) DO UPDATE SET compacted_at = ?1",
        params![now_secs()],
    )?;
    Ok(())
}

/// Clears what an earlier pass recorded. A pass that sealed new rows describes a file the marker
/// does not: if the rewrite that follows does not run, the next start must retry it even though no
/// plaintext is left.
fn clear_compacted(conn: &rusqlite::Connection) -> Result<(), StoreError> {
    conn.execute("DELETE FROM db_agent_token_seal", [])?;
    Ok(())
}

/// Rewrites the database so it holds nothing of the plaintext just cleared: `VACUUM` with
/// `secure_delete` on rewrites the file, then a truncating checkpoint drops the WAL frames.
///
/// The checkpoint reports a busy connection in its first column instead of failing, so it is read
/// as a query: a busy result means the WAL may still hold the value, and the pass is a failure.
fn rewrite_database(conn: &rusqlite::Connection) -> Result<(), StoreError> {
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
fn secure_delete(conn: &rusqlite::Connection) -> Result<i64, StoreError> {
    Ok(conn.query_row("PRAGMA secure_delete", [], |r| r.get(0))?)
}

fn set_secure_delete(conn: &rusqlite::Connection, value: i64) -> Result<(), StoreError> {
    let value = match value {
        2 => "FAST",
        1 => "ON",
        _ => "OFF",
    };
    conn.execute_batch(&format!("PRAGMA secure_delete={value};"))?;
    Ok(())
}

/// token → UID, in memory, so attributing a request never reads the store
/// (spec §10.1). Attached to the channel's object store only
/// ([`Store::attach_token_index`]) and kept in step with `db_agent_tokens`
/// by the statements that change it — mint (`agent_token_ensure`), replace
/// (`agent_token_rotate`) and revoke (`purge_agent_dependents`) — each under the store's connection
/// lock, so the index never disagrees with a committed row (spec §6.5.3:
/// purge is a sequence of autocommit statements, not a transaction, so
/// the index follows the token statement itself, not the purge's result).
#[derive(Default)]
pub struct TokenIndex {
    maps: RwLock<TokenMaps>,
}

#[derive(Default)]
struct TokenMaps {
    uid_by_token: HashMap<String, String>,
    token_by_uid: HashMap<String, String>,
}

impl TokenIndex {
    /// The UID `token` was minted for, if any.
    pub fn uid_for(&self, token: &str) -> Option<String> {
        let maps = self.maps.read().unwrap_or_else(|e| e.into_inner());
        maps.uid_by_token.get(token).cloned()
    }

    fn insert(&self, uid: &str, token: &str) {
        // A token is never written into a transcript.
        crate::backend::transcript::withhold::register(token);
        let mut maps = self.maps.write().unwrap_or_else(|e| e.into_inner());
        if let Some(old) = maps.token_by_uid.insert(uid.to_string(), token.to_string()) {
            if old != token {
                maps.uid_by_token.remove(&old);
            }
        }
        maps.uid_by_token.insert(token.to_string(), uid.to_string());
    }

    /// Drop `uid`'s token. Called by `purge_agent_dependents` right after
    /// the row's delete, under the same connection lock.
    pub(super) fn forget_uid(&self, uid: &str) {
        let mut maps = self.maps.write().unwrap_or_else(|e| e.into_inner());
        if let Some(token) = maps.token_by_uid.remove(uid) {
            maps.uid_by_token.remove(&token);
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn len(&self) -> usize {
        self.maps
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .uid_by_token
            .len()
    }
}

impl Store {
    /// Build this store's [`TokenIndex`] from `db_agent_tokens` and attach
    /// it, so mint and revoke keep it current from here on. Called once, on
    /// the channel's object store at boot — never on the shared, identity or
    /// migration-time stores, which must not grow an index of their own.
    ///
    /// A sealed row is opened with the key [`Store::seal_agent_tokens`] read at
    /// boot; a row that cannot be opened is logged and left out, so one bad
    /// row never costs every other agent its attribution.
    pub fn attach_token_index(&self) -> Result<Arc<TokenIndex>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let index = Arc::new(TokenIndex::default());
        {
            let mut stmt = conn.prepare("SELECT agent_id, token, sealed FROM db_agent_tokens")?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    TokenRow { token: r.get(1)?, sealed: r.get(2)? },
                ))
            })?;
            for row in rows {
                let (uid, row) = row?;
                match open_row(&uid, &row) {
                    Ok(token) => index.insert(&uid, &token),
                    Err(e) => tracing::warn!(
                        uid,
                        error = %e,
                        "identity: a stored agent token could not be opened; that agent stays unattributed"
                    ),
                }
            }
        }
        *self.token_index.lock().unwrap_or_else(|e| e.into_inner()) = Some(index.clone());
        Ok(index)
    }

    /// Seals every plaintext token left in `db_agent_tokens` with the Vault
    /// key, so no row holds one after this returns (except a row this pass
    /// could not seal, which is kept plaintext rather than lost). Called once
    /// per boot on the channel's object store, before [`Self::attach_token_index`].
    ///
    /// Nothing is read from the keychain until this store has a token to seal
    /// or a sealed one to read: an install where no agent has spawned yet does
    /// not touch the OS secret store. The key is made only while `vault` has no
    /// entries and there is a plaintext row to seal; a later start seals it.
    /// Each value is opened back and compared before the plaintext column is
    /// cleared; only then is the database rewritten so the plaintext does not
    /// survive in a free page or a WAL frame.
    ///
    /// Returns how many rows it sealed: 0 when there was nothing to do or the
    /// key is unavailable, which leaves every row as it was.
    pub fn seal_agent_tokens(&self, vault: &Store) -> Result<usize, StoreError> {
        let (plaintext_rows, sealed_rows) = self.token_row_counts()?;
        if plaintext_rows == 0 && sealed_rows == 0 {
            return Ok(0);
        }
        let key = match seal::cached() {
            Some(key) => Some(key),
            None => match seal::key(false) {
                Ok(key) => Some(key),
                Err(missing) => {
                    // A new key can't open a sealed row and is only made to
                    // seal a plaintext one, only while the Vault is empty, and
                    // only where that cannot wait on a person at startup.
                    if plaintext_rows > 0 && may_create_vault_key(vault) && may_make_key_at_boot() {
                        match seal::key(true) {
                            Ok(key) => Some(key),
                            Err(e) => {
                                tracing::warn!(error = %e, "identity: the Vault key could not be made; agent tokens stay plaintext");
                                None
                            }
                        }
                    } else if plaintext_rows > 0 && may_create_vault_key(vault) {
                        // A Linux keychain may be locked: making the key would
                        // wait on a person at startup. A Vault operation makes
                        // it, and the next start seals what is here.
                        tracing::info!("identity: the Vault key is not made at startup here; agent tokens stay plaintext until a Vault operation makes it");
                        None
                    } else {
                        tracing::warn!(error = %missing, "identity: the Vault key is unavailable; agent tokens stay as they are");
                        None
                    }
                }
            },
        };
        self.seal_agent_tokens_with_key(key.as_ref())
    }

    /// How many rows hold a plaintext token, and how many hold a sealed one.
    /// `length(sealed)` rather than `sealed <> ''`: an empty BLOB never equals
    /// a text literal in SQLite, so that comparison would count every row.
    fn token_row_counts(&self) -> Result<(i64, i64), StoreError> {
        let conn = self.conn.lock().unwrap();
        let plaintext = conn.query_row("SELECT COUNT(*) FROM db_agent_tokens WHERE token <> ''", [], |r| r.get(0))?;
        let sealed = conn.query_row("SELECT COUNT(*) FROM db_agent_tokens WHERE length(sealed) > 0", [], |r| r.get(0))?;
        Ok((plaintext, sealed))
    }

    /// [`Self::seal_agent_tokens`] with the key in hand (or none), so a test can
    /// check the no-key path without the keychain.
    ///
    /// The rewrite runs when this pass cleared a plaintext, and again on a later
    /// start that finds the marker unset: a VACUUM that couldn't run (a full
    /// disk, an I/O error) is retried instead of forgotten.
    fn seal_agent_tokens_with_key(&self, key: Option<&seal::Key>) -> Result<usize, StoreError> {
        let conn = self.conn.lock().unwrap();
        let rows: Vec<(String, String)> = {
            let mut stmt = conn.prepare("SELECT agent_id, token FROM db_agent_tokens WHERE token <> ''")?;
            let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
            rows.collect::<Result<_, _>>()?
        };
        // secure_delete is a persistent setting, so it is put back the way it
        // was: only a pass that clears a token pays the overwrite cost.
        let prior = secure_delete(&conn)?;
        let mut changed_setting = false;
        let mut sealed_rows = 0usize;
        if !rows.is_empty() {
            if let Some(key) = key {
                set_secure_delete(&conn, 1)?;
                changed_setting = prior != 1;
                for (uid, token) in rows {
                    if token.trim().is_empty() {
                        continue;
                    }
                    let sealed = match seal_token(key, &uid, &token) {
                        Ok(sealed) => sealed,
                        Err(e) => {
                            tracing::warn!(uid, error = %e, "identity: an agent token could not be sealed; it stays plaintext");
                            continue;
                        }
                    };
                    match open_token(key, &uid, &sealed) {
                        Ok(back) if back == token => {}
                        _ => {
                            tracing::warn!(uid, "identity: a sealed agent token did not open back; it stays plaintext");
                            continue;
                        }
                    }
                    // The plaintext value is part of the WHERE, so a value that
                    // changed since this pass read it is never cleared without
                    // its replacement.
                    match conn.execute(
                        "UPDATE db_agent_tokens SET sealed = ?2, token = '' WHERE agent_id = ?1 AND token = ?3",
                        params![uid, sealed, token],
                    ) {
                        Ok(n) => sealed_rows += n,
                        Err(e) => tracing::warn!(uid, error = %e, "identity: an agent token could not be stored sealed; it stays plaintext"),
                    }
                }
            }
        }
        let sealed_total: i64 = conn.query_row("SELECT COUNT(*) FROM db_agent_tokens WHERE length(sealed) > 0", [], |r| r.get(0))?;
        let marker = compaction_marker(&conn)?;
        if sealed_rows > 0 || (marker == 0 && sealed_total > 0) {
            // The rows are sealed; overwrite what SQLite still holds of the
            // plaintext. VACUUM rewrites the file with secure_delete on, and a
            // truncating checkpoint drops the WAL frames that wrote it. The
            // marker is stamped only when both ran.
            if prior != 1 {
                changed_setting = true;
            }
            if sealed_rows > 0 {
                // This pass sealed new rows, so an earlier pass's marker no longer
                // describes the file: clear it first, so a rewrite that does not run
                // is retried at the next start even though no plaintext is left.
                if let Err(e) = clear_compacted(&conn) {
                    tracing::warn!(error = %e, "identity: the seal marker could not be cleared; a failed rewrite may not be retried");
                }
            }
            if let Err(e) = set_secure_delete(&conn, 1).and_then(|()| rewrite_database(&conn)) {
                tracing::warn!(error = %e, "identity: the agent tokens are sealed, but the database could not be rewritten; the next start retries");
            } else if let Err(e) = mark_compacted(&conn) {
                tracing::warn!(error = %e, "identity: the database was rewritten but could not be marked; the next start rewrites it again");
            }
        }
        if changed_setting {
            if let Err(e) = set_secure_delete(&conn, prior) {
                tracing::warn!(error = %e, "identity: the database's secure_delete setting could not be put back");
            }
        }
        Ok(sealed_rows)
    }

    /// The attached [`TokenIndex`], if this store has one.
    pub fn token_index(&self) -> Option<Arc<TokenIndex>> {
        self.token_index
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// This agent's token if one has been minted, without minting.
    ///
    /// The verification read (M4) is the production caller; until it lands
    /// only tests read this, hence the `dead_code` allowance outside test
    /// builds. Deletion does not go through here — `purge_agent_dependents`
    /// covers `db_agent_tokens` directly.
    #[cfg_attr(not(any(test, feature = "test-support")), allow(dead_code))]
    pub fn agent_token_load(&self, uid: &str) -> Result<Option<String>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let Some(row) = read_row(&conn, uid)? else {
            return Ok(None);
        };
        let token = open_row(uid, &row).map_err(|e| StoreError::Other(format!("agent_token_load: {e}")))?;
        crate::backend::transcript::withhold::register(&token);
        Ok(Some(token))
    }

    /// This agent's token, minting and persisting one on first use.
    ///
    /// Race-safe under concurrent first use: both spawns take the store's
    /// connection lock, and only a call that finds no readable row mints one,
    /// so two spawns of a never-before-seen agent agree on one token instead
    /// of each holding a different one. An empty `uid` is refused rather than
    /// given a token: a token keyed by `""` would be shared by every caller
    /// that failed to resolve an identity, which is the shared-credential
    /// defect this table exists to remove.
    ///
    /// A token is written sealed when the Vault key is available (the boot
    /// pass makes it) and plaintext only as a fallback, which the next start
    /// seals. A sealed value this key cannot open is not overwritten: the
    /// agent spawns without a token (attribution only), and the row survives
    /// for a later start.
    pub fn agent_token_ensure(&self, uid: &str) -> Result<String, StoreError> {
        if uid.trim().is_empty() {
            return Err(StoreError::Other(
                "agent_token_ensure: refusing to mint a token for an empty uid".to_string(),
            ));
        }
        let conn = self.conn.lock().unwrap();
        if let Some(row) = read_row(&conn, uid)? {
            match open_row(uid, &row) {
                Ok(token) => {
                    crate::backend::transcript::withhold::register(&token);
                    // Still under the connection lock: the index follows the row.
                    if let Some(index) = self.token_index() {
                        index.insert(uid, &token);
                    }
                    return Ok(token);
                }
                Err(e) if !row.sealed.is_empty() => {
                    return Err(StoreError::Other(format!("agent_token_ensure: {e}")));
                }
                Err(e) => {
                    // A row with no token at all is repaired by minting one.
                    tracing::warn!(uid, error = %e, "identity: an empty agent token row; minting a token");
                }
            }
        }
        let token = random_token();
        let (plaintext, sealed) = columns_for(seal::cached().as_ref(), uid, &token);
        conn.execute(
            "INSERT OR REPLACE INTO db_agent_tokens (agent_id, token, sealed, created_at) VALUES (?1, ?2, ?3, ?4)",
            params![uid, plaintext, sealed, now_secs()],
        )?;
        crate::backend::transcript::withhold::register(&token);
        if let Some(index) = self.token_index() {
            index.insert(uid, &token);
        }
        Ok(token)
    }

    /// Replace this agent's token with a new one: the old value stops working at once, because the row and
    /// the index change together under the connection lock, and the agent holds exactly one token afterwards.
    /// An agent with no token yet is given one. The value is not returned: the agent reads it from its next
    /// spawn environment (`agent_token_ensure`), and nothing else needs it. An empty `uid` is refused, as in
    /// `agent_token_ensure`.
    pub fn agent_token_rotate(&self, uid: &str) -> Result<(), StoreError> {
        if uid.trim().is_empty() {
            return Err(StoreError::Other("agent_token_rotate: refusing to rotate the token of an empty uid".to_string()));
        }
        let token = random_token();
        let (plaintext, sealed) = columns_for(seal::cached().as_ref(), uid, &token);
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT OR REPLACE INTO db_agent_tokens (agent_id, token, sealed, created_at) VALUES (?1, ?2, ?3, ?4)",
            params![uid, plaintext, sealed, now_secs()],
        )?;
        // The new value is withheld from transcripts; the old one stays withheld, so a line that already
        // holds it is still redacted when read.
        crate::backend::transcript::withhold::register(&token);
        if let Some(index) = self.token_index() {
            index.insert(uid, &token);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn object_store() -> Store {
        Store::open_in_memory().unwrap()
    }

    #[test]
    fn load_is_none_until_minted_then_ensure_is_stable() {
        let store = object_store();
        assert_eq!(store.agent_token_load("uid-a").unwrap(), None);

        let first = store.agent_token_ensure("uid-a").unwrap();
        assert_eq!(first.len(), 64, "32 random bytes, hex-encoded");
        assert!(first.chars().all(|c| c.is_ascii_hexdigit()));

        // Second ensure returns the persisted value, not a fresh mint.
        assert_eq!(store.agent_token_ensure("uid-a").unwrap(), first);
        assert_eq!(
            store.agent_token_load("uid-a").unwrap().as_deref(),
            Some(first.as_str())
        );
    }

    /// The property M4 will rely on: two agents never share a token, even
    /// when everything a human can see about them (their names) collides.
    /// The table is keyed by UID, so the names never enter into it.
    #[test]
    fn a_minted_or_loaded_token_is_withheld_from_transcripts() {
        use crate::backend::transcript::withhold;
        let store = object_store();
        let minted = store.agent_token_ensure("uid-withhold-a").unwrap();
        assert!(withhold::text(&format!("TOKEN={minted}")).contains(withhold::MARK), "a minted token");
        // A token loaded at boot (a row a previous run minted) is registered when the index is built.
        let conn = store.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO db_agent_tokens (agent_id, token, created_at) VALUES ('uid-withhold-b', 'loaded-at-boot-0123456789abcdef', 1)",
            [],
        )
        .unwrap();
        drop(conn);
        store.attach_token_index().unwrap();
        assert_eq!(withhold::text("TOKEN=loaded-at-boot-0123456789abcdef"), format!("TOKEN={}", withhold::MARK));
    }

    #[test]
    fn distinct_uids_get_distinct_tokens() {
        let store = object_store();
        let a = store.agent_token_ensure("4f3c-agenty").unwrap();
        let b = store.agent_token_ensure("9b2e-agenty").unwrap();
        assert_ne!(a, b);
    }

    #[test]
    fn empty_uid_is_refused_not_given_a_shared_token() {
        let store = object_store();
        assert!(store.agent_token_ensure("").is_err());
        assert!(store.agent_token_ensure("   ").is_err());
        assert_eq!(store.agent_token_load("").unwrap(), None);
    }

    // ---- identity M4a: the index follows the token rows ----------------

    /// Mint puts the token in the index, and attaching to a store that
    /// already holds tokens loads them — an srv restart attributes a running
    /// agent's requests without it respawning.
    #[test]
    fn the_index_follows_mint_and_is_rebuilt_on_attach() {
        let store = object_store();
        let before = store.agent_token_ensure("uid-a").unwrap();
        let index = store.attach_token_index().unwrap();
        assert_eq!(
            index.uid_for(&before).as_deref(),
            Some("uid-a"),
            "loaded on attach"
        );
        let minted = store.agent_token_ensure("uid-b").unwrap();
        assert_eq!(
            index.uid_for(&minted).as_deref(),
            Some("uid-b"),
            "added on mint"
        );
        assert_eq!(index.len(), 2);
    }

    /// A rotate replaces the row and the index together: the old value is refused at once, the new one
    /// works, the agent holds one token, and another agent's token is untouched.
    #[test]
    fn rotate_replaces_the_token_and_the_old_value_stops_working() {
        use crate::backend::transcript::withhold;
        let store = object_store();
        let index = store.attach_token_index().unwrap();
        let old = store.agent_token_ensure("uid-a").unwrap();
        let other = store.agent_token_ensure("uid-b").unwrap();

        store.agent_token_rotate("uid-a").unwrap();

        let new = store.agent_token_load("uid-a").unwrap().unwrap();
        assert_ne!(new, old);
        assert_eq!(new.len(), 64);
        assert_eq!(index.uid_for(&old), None, "the old value is refused");
        assert_eq!(index.uid_for(&new).as_deref(), Some("uid-a"), "the new value works");
        assert_eq!(index.uid_for(&other).as_deref(), Some("uid-b"), "another agent's token is untouched");
        assert_eq!(index.len(), 2, "one token per agent");
        assert_eq!(store.agent_token_ensure("uid-a").unwrap(), new, "a spawn after the rotate reads the new value");
        assert!(withhold::text(&format!("T={new}")).contains(withhold::MARK), "the new value is withheld");
        assert!(withhold::text(&format!("T={old}")).contains(withhold::MARK), "the old value stays withheld");
    }

    /// Each rotate leaves one token; a second rotate retires the first replacement too; an agent with no
    /// token is given one; an empty uid is refused.
    #[test]
    fn rotate_twice_keeps_one_token_and_a_new_agent_is_given_one() {
        let store = object_store();
        let index = store.attach_token_index().unwrap();
        store.agent_token_rotate("uid-new").unwrap();
        let first = store.agent_token_load("uid-new").unwrap().unwrap();
        assert_eq!(index.uid_for(&first).as_deref(), Some("uid-new"));

        store.agent_token_rotate("uid-new").unwrap();
        let second = store.agent_token_load("uid-new").unwrap().unwrap();
        assert_ne!(first, second);
        assert_eq!(index.uid_for(&first), None);
        assert_eq!(index.uid_for(&second).as_deref(), Some("uid-new"));
        assert_eq!(index.len(), 1);

        assert!(store.agent_token_rotate("").is_err());
        assert!(store.agent_token_rotate("  ").is_err());
    }

    /// The rows a restart reloads give the same answer: the replaced value is the one that is loaded.
    #[test]
    fn a_rotated_token_survives_an_index_rebuild() {
        let store = object_store();
        let old = store.agent_token_ensure("uid-a").unwrap();
        store.agent_token_rotate("uid-a").unwrap();
        let new = store.agent_token_load("uid-a").unwrap().unwrap();
        let rebuilt = store.attach_token_index().unwrap();
        assert_eq!(rebuilt.uid_for(&old), None);
        assert_eq!(rebuilt.uid_for(&new).as_deref(), Some("uid-a"));
        assert_eq!(rebuilt.len(), 1);
    }

    /// Purge revokes the token from the index as well as the table.
    #[test]
    fn purge_removes_the_token_from_the_index() {
        let store = object_store();
        let index = store.attach_token_index().unwrap();
        let token = store.agent_token_ensure("uid-a").unwrap();
        {
            let conn = store.conn.lock().unwrap();
            super::super::agents::purge_agent_dependents_for_tests(
                &conn,
                "uid-a",
                store.token_index().as_deref(),
            )
            .unwrap();
        }
        assert_eq!(index.uid_for(&token), None);
        assert_eq!(store.agent_token_load("uid-a").unwrap(), None);
    }

    /// Through the real deletion paths: deleting an agent revokes its token
    /// from the index and tombstones every name its legacy signing keys may
    /// sit under (spec §6.5.4) — for both names one deletion arrives by.
    #[test]
    fn deleting_an_agent_revokes_its_token_and_tombstones_its_names() {
        use crate::backend::storage::agents::test_agent_def;
        for via_instance_delete in [false, true] {
            let store = object_store();
            let index = store.attach_token_index().unwrap();
            let mut def = test_agent_def("uid-agenty", "AgentY", "claude", "agent", 1, "");
            def.slug = "agenty-2".to_string();
            store.agent_def_insert(&mut def).unwrap();
            let token = store.agent_token_ensure("uid-agenty").unwrap();
            assert_eq!(index.uid_for(&token).as_deref(), Some("uid-agenty"));

            let deleted = if via_instance_delete {
                store.instance_delete("uid-agenty").unwrap()
            } else {
                store.agent_def_delete("uid-agenty").unwrap()
            };
            assert!(deleted, "instance_delete={via_instance_delete}");
            assert_eq!(
                index.uid_for(&token),
                None,
                "instance_delete={via_instance_delete}"
            );
            let tombstones = {
                let conn = store.conn.lock().unwrap();
                super::super::agents::key_tombstones_for_tests(&conn)
            };
            let names: Vec<&str> = tombstones.iter().map(|(n, _)| n.as_str()).collect();
            assert!(
                names.contains(&"agenty") && names.contains(&"agenty-2"),
                "{tombstones:?}"
            );
            assert!(tombstones.iter().all(|(_, uid)| uid == "uid-agenty"));
        }
    }

    /// The colliding-names fixture: deleting the second "AgentY" (slug
    /// agenty-2) must not tombstone `agenty`, the first one's slug — its
    /// signing keys sit under that name, and a tombstone would cost the
    /// rightful, live owner its key at M4d (adversarial review of #3571).
    #[test]
    fn deleting_one_of_two_same_named_agents_spares_the_others_slug() {
        use crate::backend::storage::agents::test_agent_def;
        let store = object_store();
        for (id, name, slug) in [
            ("uid-first", "AgentY", "agenty"),
            ("uid-second", "AGENTY", "agenty-2"),
        ] {
            let mut def = test_agent_def(id, name, "claude", "agent", 1, "");
            def.slug = slug.to_string();
            store.agent_def_insert(&mut def).unwrap();
        }
        assert!(store.agent_def_delete("uid-second").unwrap());
        let tombstones = {
            let conn = store.conn.lock().unwrap();
            super::super::agents::key_tombstones_for_tests(&conn)
        };
        assert_eq!(
            tombstones,
            vec![("agenty-2".to_string(), "uid-second".to_string())],
            "only the deleted agent's own slug"
        );
    }

    /// Identity M4a-3 (spec §6.5.4): deleting an agent deletes the signing
    /// keys filed under its slug, so a later agent taking the name gets
    /// fresh ones instead of the dead agent's — through both deletion paths.
    /// The colliding-names fixture: deleting the second "AgentY" (agenty-2)
    /// leaves the first one's `agenty` keys alone.
    #[test]
    fn deleting_an_agent_deletes_the_keys_filed_under_its_slug() {
        use crate::backend::storage::agents::test_agent_def;
        for via_instance_delete in [false, true] {
            let store = object_store();
            for (id, name, slug) in [
                ("uid-first", "AgentY", "agenty"),
                ("uid-second", "AGENTY", "agenty-2"),
            ] {
                let mut def = test_agent_def(id, name, "claude", "agent", 1, "");
                def.slug = slug.to_string();
                store.agent_def_insert(&mut def).unwrap();
            }
            for name in ["agenty", "agenty-2"] {
                store.agent_jekt_key_ensure(name).unwrap();
                store.agent_lan_key_ensure(name).unwrap();
                store.agent_wan_key_ensure(name).unwrap();
            }
            let old_lan = store.agent_lan_key_load("agenty-2").unwrap().unwrap();

            let deleted = if via_instance_delete {
                store.instance_delete("uid-second").unwrap()
            } else {
                store.agent_def_delete("uid-second").unwrap()
            };
            assert!(deleted, "instance_delete={via_instance_delete}");
            assert!(store.agent_jekt_key_load("agenty-2").unwrap().is_none());
            assert!(store.agent_lan_key_load("agenty-2").unwrap().is_none());
            assert!(store.agent_wan_key_load("agenty-2").unwrap().is_none());
            assert!(
                store.agent_jekt_key_load("agenty").unwrap().is_some(),
                "the live agent's keys stay"
            );
            assert!(store.agent_lan_key_load("agenty").unwrap().is_some());
            assert!(store.agent_wan_key_load("agenty").unwrap().is_some());

            // A reuser of the name is minted a fresh keypair, not handed the
            // dead agent's.
            let reused = store.agent_lan_key_ensure("agenty-2").unwrap();
            assert_ne!(
                reused.public_key, old_lan.public_key,
                "instance_delete={via_instance_delete}"
            );
        }
    }

    /// W3-S (`SPEC_WAN_JEKT_VERIFICATION_2026_09_24.md` §2.2): agent WAN keys
    /// live in the channel-wide `wan.db` now, and the same purge reaches it
    /// through both deletion paths — the name's reuser gets a new key, and
    /// the colliding live agent keeps its own.
    #[test]
    fn deleting_an_agent_deletes_its_wan_key_from_the_channel_wide_store() {
        use crate::backend::storage::agents::test_agent_def;
        for via_instance_delete in [false, true] {
            let store = object_store();
            let (_wan_dir, wan) = crate::backend::storage::wan_identity::attach_temp_wan_identity(&store);
            for (id, name, slug) in [
                ("uid-first", "AgentY", "agenty"),
                ("uid-second", "AGENTY", "agenty-2"),
            ] {
                let mut def = test_agent_def(id, name, "claude", "agent", 1, "");
                def.slug = slug.to_string();
                store.agent_def_insert(&mut def).unwrap();
            }
            for name in ["agenty", "agenty-2"] {
                wan.agent_key_ensure(name, None).unwrap();
            }
            let old = wan.agent_key_load("agenty-2").unwrap().unwrap();

            let deleted = if via_instance_delete {
                store.instance_delete("uid-second").unwrap()
            } else {
                store.agent_def_delete("uid-second").unwrap()
            };
            assert!(deleted, "instance_delete={via_instance_delete}");
            assert!(wan.agent_key_load("agenty-2").unwrap().is_none(), "instance_delete={via_instance_delete}");
            assert!(wan.agent_key_load("agenty").unwrap().is_some(), "the live agent's WAN key stays");
            assert_ne!(wan.agent_key_ensure("agenty-2", None).unwrap().public_key, old.public_key);
        }
    }

    /// Identity M4d-1 (spec §6.5.10): deleting an agent also deletes keys
    /// filed under the other names it answered to — display name,
    /// `instance_name`, and `agent.open`'s fallback id — except a name another
    /// agent signs under (here: another row holds `zed-bot` as its slug).
    #[test]
    fn deleting_an_agent_deletes_the_keys_under_all_its_names() {
        use crate::backend::storage::agents::test_agent_def;
        let store = object_store();
        let mut zed = test_agent_def("uid-zed", "Zed Bot", "claude", "agent", 1, "");
        zed.slug = "zb".to_string();
        store.agent_def_insert(&mut zed).unwrap();
        store
            .conn()
            .lock()
            .unwrap()
            .execute("UPDATE db_agents SET instance_name = 'Zeddy' WHERE id = 'uid-zed'", [])
            .unwrap();
        let mut other = test_agent_def("uid-other", "Other", "claude", "agent", 1, "");
        other.slug = "zed-bot".to_string();
        store.agent_def_insert(&mut other).unwrap();
        for name in ["zb", "zed bot", "zeddy", "zed-bot"] {
            store.agent_lan_key_ensure(name).unwrap();
            store.agent_jekt_key_ensure(name).unwrap();
        }

        assert!(store.agent_def_delete("uid-zed").unwrap());
        for gone in ["zb", "zed bot", "zeddy"] {
            assert!(store.agent_lan_key_load(gone).unwrap().is_none(), "{gone}");
            assert!(store.agent_jekt_key_load(gone).unwrap().is_none(), "{gone}");
        }
        assert!(
            store.agent_lan_key_load("zed-bot").unwrap().is_some(),
            "the fallback id another agent holds as its slug stays"
        );
        assert!(store.agent_jekt_key_load("zed-bot").unwrap().is_some());

        // Two template-created agents named "Agent (v2)" (slugs agent-v2,
        // agent-v2-2) both sign their first session as the fallback id
        // `agent--v2-`: deleting one leaves it for the other (review of #3633).
        for (id, slug) in [("uid-v2a", "agent-v2"), ("uid-v2b", "agent-v2-2")] {
            let mut def = test_agent_def(id, "Agent (v2)", "claude", "agent", 1, "");
            def.slug = slug.to_string();
            store.agent_def_insert(&mut def).unwrap();
        }
        store.agent_lan_key_ensure("agent--v2-").unwrap();
        assert!(store.agent_def_delete("uid-v2a").unwrap());
        assert!(
            store.agent_lan_key_load("agent--v2-").unwrap().is_some(),
            "the same-named sibling still signs under it"
        );

        // Renamed after its first launch: the launch name, kept as
        // `instance_name`, keyed its first session's fallback — purged too
        // (Codex P1 on #3633).
        let mut renamed = test_agent_def("uid-renamed", "New Name", "claude", "agent", 1, "");
        renamed.slug = "new-name".to_string();
        store.agent_def_insert(&mut renamed).unwrap();
        store
            .conn()
            .lock()
            .unwrap()
            .execute("UPDATE db_agents SET instance_name = 'Old (launch)' WHERE id = 'uid-renamed'", [])
            .unwrap();
        store.agent_lan_key_ensure("old--launch-").unwrap();
        assert!(store.agent_def_delete("uid-renamed").unwrap());
        assert!(store.agent_lan_key_load("old--launch-").unwrap().is_none());

        // The picker's rename overwrites both the display name and
        // instance_name; the old name is remembered, so its fallback key
        // is still purged at delete (Codex P1 on #3633).
        let mut v2 = test_agent_def("uid-v2-renamed", "Agent (v2)", "claude", "agent", 1, "");
        v2.slug = "agent-v2-r".to_string();
        store.agent_def_insert(&mut v2).unwrap();
        store
            .conn()
            .lock()
            .unwrap()
            .execute("UPDATE db_agents SET instance_name = 'Agent (v2)' WHERE id = 'uid-v2-renamed'", [])
            .unwrap();
        // The earlier "Agent (v2)" pair is gone, so nobody else signs as
        // agent--v2- now except this row's first session.
        assert!(store.agent_def_delete("uid-v2b").unwrap());
        store.agent_lan_key_ensure("agent--v2-").unwrap();
        v2.name = "New Name".to_string();
        store.agent_def_update(&mut v2).unwrap();
        assert!(store.instance_rename("uid-v2-renamed", "New Name").unwrap());
        assert!(store.agent_def_delete("uid-v2-renamed").unwrap());
        assert!(
            store.agent_lan_key_load("agent--v2-").unwrap().is_none(),
            "the pre-rename fallback key is purged"
        );

        // Any write path is recorded — a raw UPDATE stands in for the
        // continuation fold — and never evicted, however many renames
        // (Codex P1/P2 on #3633).
        let mut many = test_agent_def("uid-many", "First Name", "claude", "agent", 1, "");
        many.slug = "many".to_string();
        store.agent_def_insert(&mut many).unwrap();
        store.agent_lan_key_ensure("first-name").unwrap();
        for i in 0..25 {
            store
                .conn()
                .lock()
                .unwrap()
                .execute(
                    "UPDATE db_agents SET name = ?1, instance_name = ?1 WHERE id = 'uid-many'",
                    rusqlite::params![format!("Name {i}")],
                )
                .unwrap();
        }
        assert!(store.agent_def_delete("uid-many").unwrap());
        assert!(store.agent_lan_key_load("first-name").unwrap().is_none(), "the first name, 25 renames ago");
    }

    /// Slug ownership is folded as the key tables fold (`to_lowercase`), not
    /// with SQLite's ASCII-only `lower()`: agents with slugs `Ä` and `ä`
    /// share the key filed under `ä`, so deleting one must leave it for the
    /// other (Codex P2 on #3575).
    #[test]
    fn a_non_ascii_slug_held_by_another_agent_keeps_its_keys() {
        let store = store_with_slugs(&[("uid-upper", "Ä", false), ("uid-lower", "ä", false)]);
        store.agent_lan_key_ensure("ä").unwrap();
        assert!(store.agent_def_delete("uid-lower").unwrap());
        assert!(
            store.agent_lan_key_load("ä").unwrap().is_some(),
            "the live `Ä` agent's key stays"
        );
    }

    /// The guard, through the real deletion path: a slug another row holds —
    /// an ordinary row carrying the same slug (the old consolidation left
    /// such duplicates), or a template, whose `agent.open` launches sign
    /// under it — keeps its keys (adversarial review of #3575).
    #[test]
    fn a_slug_another_row_or_a_template_holds_keeps_its_keys() {
        for other_is_template in [false, true] {
            let store = store_with_slugs(&[
                ("uid-dup-a", "claude", other_is_template),
                ("uid-dup-b", "claude", false),
            ]);
            store.agent_jekt_key_ensure("claude").unwrap();
            store.agent_lan_key_ensure("claude").unwrap();
            assert!(store.agent_def_delete("uid-dup-b").unwrap());
            assert!(
                store.agent_lan_key_load("claude").unwrap().is_some()
                    && store.agent_jekt_key_load("claude").unwrap().is_some(),
                "template={other_is_template}"
            );
        }
    }

    /// Rows with exactly these slugs — forced, since insertion would
    /// suffix a collision away.
    fn store_with_slugs(rows: &[(&str, &str, bool)]) -> Store {
        use crate::backend::storage::agents::test_agent_def;
        let store = object_store();
        for (id, slug, template) in rows {
            let mut def = test_agent_def(id, slug, "claude", "agent", 1, "");
            if *template {
                def.is_seeded = 1;
            }
            store.agent_def_insert(&mut def).unwrap();
            store.test_force_slug(id, slug).unwrap();
        }
        store
    }

    // ---- at rest: the Vault key seals every token ----------------------

    /// A store whose Vault tables exist, so a migration can read the count.
    fn identity_store() -> Store {
        let store = Store::open_in_memory().unwrap();
        store.apply_identity_schema_for_tests().unwrap();
        store
    }

    fn insert_plaintext_row(store: &Store, uid: &str, token: &str) {
        store
            .conn
            .lock()
            .unwrap()
            .execute(
                "INSERT INTO db_agent_tokens (agent_id, token, created_at) VALUES (?1, ?2, 1)",
                params![uid, token],
            )
            .unwrap();
    }

    fn columns(store: &Store, uid: &str) -> (String, Vec<u8>) {
        store
            .conn
            .lock()
            .unwrap()
            .query_row("SELECT token, sealed FROM db_agent_tokens WHERE agent_id = ?1", params![uid], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap()
    }

    /// The one-time pass: every plaintext row is sealed, the value opens back
    /// before the plaintext is cleared, and the load, index and a later mint
    /// all read the same value. A second pass has nothing to do.
    #[test]
    fn the_migration_seals_every_plaintext_row_and_clears_it() {
        use crate::backend::vault::seal;
        seal::use_test_key();
        let store = object_store();
        let plain = [
            ("uid-seal-a", "a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f90"),
            ("uid-seal-b", "0f1e2d3c4b5a69788796a5b4c3d2e1f00f1e2d3c4b5a69788796a5b4c3d2e1f0"),
        ];
        for (uid, token) in plain {
            insert_plaintext_row(&store, uid, token);
        }

        let sealed = store.seal_agent_tokens(&identity_store()).unwrap();
        assert_eq!(sealed, 2);

        for (uid, token) in plain {
            let (column, bytes) = columns(&store, uid);
            assert_eq!(column, "", "the plaintext column is cleared");
            assert!(!bytes.is_empty(), "the token is sealed");
            assert!(
                !bytes.windows(token.len()).any(|w| w == token.as_bytes()),
                "the sealed value does not hold the token"
            );
            assert_eq!(store.agent_token_load(uid).unwrap().as_deref(), Some(token));
        }
        // The boot index reads the sealed rows, and a spawn after it gets the same value.
        let index = store.attach_token_index().unwrap();
        assert_eq!(index.uid_for(plain[0].1).as_deref(), Some("uid-seal-a"));
        assert_eq!(store.agent_token_ensure("uid-seal-a").unwrap(), plain[0].1);
        let (column, _) = columns(&store, "uid-seal-a");
        assert_eq!(column, "", "ensure does not put the plaintext back");
        assert!(
            compaction_marker(&store.conn.lock().unwrap()).unwrap() > 0,
            "the rewrite that scrubs the file is recorded"
        );
        assert_eq!(
            secure_delete(&store.conn.lock().unwrap()).unwrap(),
            0,
            "secure_delete is put back as it was"
        );
        assert_eq!(store.seal_agent_tokens(&identity_store()).unwrap(), 0, "nothing left to seal");
    }

    /// A rewrite that could not run is retried: a later start finds the marker
    /// unset and runs it again, even though no plaintext is left to seal.
    #[test]
    fn a_rewrite_that_could_not_run_is_retried_at_the_next_start() {
        use crate::backend::vault::seal;
        seal::use_test_key();
        let store = object_store();
        insert_plaintext_row(&store, "uid-retry", "a-token-to-seal");
        assert_eq!(store.seal_agent_tokens(&identity_store()).unwrap(), 1);
        // The rewrite failed (a full disk, an I/O error): the marker never went in.
        store
            .conn
            .lock()
            .unwrap()
            .execute("DELETE FROM db_agent_token_seal", [])
            .unwrap();
        assert_eq!(compaction_marker(&store.conn.lock().unwrap()).unwrap(), 0);

        assert_eq!(store.seal_agent_tokens(&identity_store()).unwrap(), 0, "nothing left to seal");
        assert!(
            compaction_marker(&store.conn.lock().unwrap()).unwrap() > 0,
            "the retry ran the rewrite"
        );
    }

    /// A checkpoint that reports busy (another connection holds a read transaction) is a failure,
    /// not a rewrite: the WAL may still hold the plaintext, so the marker is not stamped, and a
    /// start after the reader is gone retries and stamps it.
    #[test]
    fn a_busy_wal_checkpoint_does_not_stamp_the_marker() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("identity.db");
        let store = Store::open(&path).unwrap();
        store
            .conn
            .lock()
            .unwrap()
            .execute(
                "INSERT INTO db_agent_tokens (agent_id, token, sealed, created_at) VALUES ('uid-busy', '', x'0102', 1)",
                [],
            )
            .unwrap();
        // A read transaction held open by a second connection keeps the truncating checkpoint busy.
        let reader = rusqlite::Connection::open(&path).unwrap();
        reader.execute_batch("BEGIN; SELECT COUNT(*) FROM db_agent_tokens;").unwrap();
        // The busy flag is what the rewrite refuses on (VACUUM itself runs with a reader present):
        // without this the test would pass on a VACUUM lock and never exercise the checkpoint.
        {
            let conn = store.conn.lock().unwrap();
            let err = rewrite_database(&conn).unwrap_err().to_string();
            assert!(err.contains("WAL checkpoint is busy"), "the checkpoint's busy flag is the failure: {err}");
        }
        assert_eq!(store.seal_agent_tokens_with_key(None).unwrap(), 0);
        assert_eq!(
            compaction_marker(&store.conn.lock().unwrap()).unwrap(),
            0,
            "a busy checkpoint is not a rewrite: the marker must not be stamped"
        );
        reader.execute_batch("COMMIT;").unwrap();
        drop(reader);
        // No plaintext is left; the unset marker and the sealed row make the next start retry.
        assert_eq!(store.seal_agent_tokens_with_key(None).unwrap(), 0);
        assert!(compaction_marker(&store.conn.lock().unwrap()).unwrap() > 0, "the retry stamped it");
    }

    /// A later pass that seals a new plaintext row clears the earlier pass's marker first, so a
    /// rewrite that cannot run is retried at the next start even though no plaintext is left.
    #[test]
    fn a_later_pass_clears_an_earlier_marker_so_a_failed_rewrite_is_retried() {
        use crate::backend::vault::seal;
        seal::use_test_key();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("identity.db");
        let store = Store::open(&path).unwrap();
        let identity = identity_store();
        insert_plaintext_row(&store, "uid-first", "a-token");
        // The first boot seals it and records the rewrite.
        assert_eq!(store.seal_agent_tokens(&identity).unwrap(), 1);
        assert!(compaction_marker(&store.conn.lock().unwrap()).unwrap() > 0);
        // A token minted after that (the documented no-key fallback) is plaintext for the next boot.
        insert_plaintext_row(&store, "uid-second", "b-token");
        // This pass seals it, clears the earlier marker, and its rewrite cannot run: a reader holds
        // the WAL open.
        let reader = rusqlite::Connection::open(&path).unwrap();
        reader.execute_batch("BEGIN; SELECT COUNT(*) FROM db_agent_tokens;").unwrap();
        let key = seal::cached().unwrap();
        assert_eq!(store.seal_agent_tokens_with_key(Some(&key)).unwrap(), 1);
        assert_eq!(
            compaction_marker(&store.conn.lock().unwrap()).unwrap(),
            0,
            "the earlier marker is cleared before the failed rewrite"
        );
        reader.execute_batch("COMMIT;").unwrap();
        drop(reader);
        // The next start retries the rewrite although no plaintext is left, and the row reads back.
        assert_eq!(store.seal_agent_tokens(&identity).unwrap(), 0);
        assert!(compaction_marker(&store.conn.lock().unwrap()).unwrap() > 0, "the retry stamped it");
        assert_eq!(store.agent_token_load("uid-second").unwrap().as_deref(), Some("b-token"));
    }

    /// The rewrite needs no key: a sealed row whose key is gone still gets the
    /// file scrubbed, so a missing key does not leave the plaintext behind.
    #[test]
    fn the_rewrite_runs_even_when_the_key_is_not_available() {
        let store = object_store();
        store
            .conn
            .lock()
            .unwrap()
            .execute(
                "INSERT INTO db_agent_tokens (agent_id, token, sealed, created_at) VALUES ('uid-no-key', '', x'0102', 1)",
                [],
            )
            .unwrap();
        assert_eq!(store.seal_agent_tokens_with_key(None).unwrap(), 0);
        assert!(
            compaction_marker(&store.conn.lock().unwrap()).unwrap() > 0,
            "the file was scrubbed without a key"
        );
    }

    /// A store with no token at all does nothing: no rewrite, no marker, and
    /// the keychain is not needed.
    #[test]
    fn a_store_with_no_tokens_does_nothing() {
        let store = object_store();
        assert_eq!(store.seal_agent_tokens(&identity_store()).unwrap(), 0);
        assert_eq!(compaction_marker(&store.conn.lock().unwrap()).unwrap(), 0, "no rewrite is recorded");
    }

    /// The no-key path: the rows are left exactly as they were, so a later
    /// start can seal them. Nothing is lost and nothing is half-done.
    #[test]
    fn the_migration_leaves_every_row_alone_when_no_key_is_available() {
        let store = object_store();
        insert_plaintext_row(&store, "uid-nokey", "plain-token-that-must-survive");
        assert_eq!(store.token_row_counts().unwrap(), (1, 0), "an empty sealed column is not a sealed row");
        assert_eq!(store.seal_agent_tokens_with_key(None).unwrap(), 0);
        assert_eq!(columns(&store, "uid-nokey").0, "plain-token-that-must-survive");
        assert_eq!(columns(&store, "uid-nokey").1, Vec::<u8>::new());
        assert_eq!(
            compaction_marker(&store.conn.lock().unwrap()).unwrap(),
            0,
            "nothing was sealed, so nothing is rewritten"
        );
        assert_eq!(
            store.agent_token_load("uid-nokey").unwrap().as_deref(),
            Some("plain-token-that-must-survive"),
            "a plaintext row stays readable"
        );
    }

    /// A mint after the key is in hand is sealed only; load opens it; rotate
    /// replaces the sealed value and clears the plaintext column; an index
    /// rebuild reads the rotated value.
    #[test]
    fn a_mint_and_a_rotate_keep_the_token_sealed_only() {
        use crate::backend::vault::seal;
        seal::use_test_key();
        let store = object_store();
        let index = store.attach_token_index().unwrap();

        let first = store.agent_token_ensure("uid-sealed").unwrap();
        let (column, bytes) = columns(&store, "uid-sealed");
        assert_eq!(column, "", "minted sealed");
        assert!(!bytes.is_empty());
        assert!(!bytes.windows(first.len()).any(|w| w == first.as_bytes()));
        assert_eq!(store.agent_token_load("uid-sealed").unwrap().as_deref(), Some(first.as_str()));
        assert_eq!(index.uid_for(&first).as_deref(), Some("uid-sealed"));

        store.agent_token_rotate("uid-sealed").unwrap();
        let second = store.agent_token_load("uid-sealed").unwrap().unwrap();
        assert_ne!(second, first);
        assert_eq!(columns(&store, "uid-sealed").0, "", "rotated sealed");
        assert_eq!(index.uid_for(&first), None);
        assert_eq!(index.uid_for(&second).as_deref(), Some("uid-sealed"));

        let rebuilt = store.attach_token_index().unwrap();
        assert_eq!(rebuilt.uid_for(&second).as_deref(), Some("uid-sealed"));
        assert_eq!(rebuilt.uid_for(&first), None);
        assert_eq!(rebuilt.len(), 1);
    }

    /// The AAD binds a sealed token to its row: a value sealed for one agent
    /// does not open in another's row, and is not loaded as that agent.
    #[test]
    fn a_sealed_token_moved_to_another_row_does_not_open() {
        use crate::backend::vault::seal;
        use crate::backend::vault::seal::Parts;
        seal::use_test_key();
        let store = object_store();
        let key = seal::cached().expect("the test key");
        let sealed = seal::seal(
            &key,
            "agent-token:uid-owner",
            &Parts(std::collections::BTreeMap::from([("token".to_string(), "owned-token".to_string())])),
        )
        .unwrap();
        store
            .conn
            .lock()
            .unwrap()
            .execute(
                "INSERT INTO db_agent_tokens (agent_id, token, sealed, created_at) VALUES ('uid-thief', '', ?1, 1)",
                params![sealed],
            )
            .unwrap();

        assert!(store.agent_token_load("uid-thief").is_err(), "it does not open");
        let index = store.attach_token_index().unwrap();
        assert_eq!(index.len(), 0, "and is not attributed to anyone");
    }

    /// A key is made only while the Vault is empty. An entry in it, or an
    /// unreadable count, forbids making one.
    #[test]
    fn a_vault_key_may_be_made_only_while_the_vault_is_empty() {
        let empty = identity_store();
        assert!(may_create_vault_key(&empty));
        empty
            .conn
            .lock()
            .unwrap()
            .execute(
                "INSERT INTO db_vault_entries (id, kind, label, sealed) VALUES ('e1', 'api-key', 'A key', x'01')",
                [],
            )
            .unwrap();
        assert!(!may_create_vault_key(&empty));
        assert!(!may_create_vault_key(&object_store()), "no Vault table: no count, no key");
    }

    /// A dev or unsigned macOS build must not make the Vault key at boot: the
    /// Keychain item would carry that build's trust, and the installed signed
    /// app would fail to read it. The file store and release builds still may.
    #[test]
    fn a_macos_build_that_is_not_a_release_makes_no_vault_key_at_boot() {
        assert!(!may_make_key_at_boot_for("keychain", "macos", false));
        assert!(may_make_key_at_boot_for("keychain", "macos", true));
        assert!(may_make_key_at_boot_for("file", "macos", false), "the file store is this build's own file");
        assert!(!may_make_key_at_boot_for("keychain", "linux", true), "a locked keyring would wait on a person");
        assert!(may_make_key_at_boot_for("keychain", "windows", false), "a new item asks nobody");
    }
}
