// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Per-agent HMAC-SHA256 signing key for host-tier jekt sender verification.
//! See db_agent_jekt_keys in migrations.rs (OBJECT_SCHEMA_VERSION v18) and
//! docs/specs/SPEC_JEKT_TRUST_LAYER_COMPLETION_2026_08_13.md §2.2.
//!
//! One row per locally-registered agent_id. The key is minted once (first
//! call to `agent_jekt_key_ensure` for that agent — normally at spawn, via
//! `agent_config`/`agent_open`) and leaves this srv instance only for that
//! ONE agent: its MCP fetches it with the agent's own identity token
//! (`GET /agentmux/agents/self/keys`, `server/agent_self_keys.rs`), and a copy
//! is written into that agent's own MCP config (`AGENTMUX_JEKT_KEY`) as a
//! fallback — never into any other agent's env, and never served to any
//! other caller. This is what makes the resulting signature mean
//! something: only the agent it claims to be from ever held the key needed
//! to produce it.
//!
//! As of docs/specs/SPEC_JEKT_HOST_KEY_TTL_ROTATION_2026_09_14.md, a key
//! past `JEKT_KEY_TTL_SECS` old is rotated the next time `agent_jekt_key_ensure`
//! is called for it (at that agent's next spawn, or when its MCP fetches its
//! keys) — see that spec for
//! why this is lazy-at-next-mint rather than invalidating a live key.
//! `agent_jekt_key_load` (the verification-read path) is deliberately
//! unaffected: it has no concept of "too old," only "matches" or "doesn't."

use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use rusqlite::params;

use super::error::StoreError;
use super::signing_key_seal::{self, JEKT};
use super::store::Store;
use super::agent_lan_keys::random_seed_bytes;

use crate::backend::vault::seal;

use agentmux_common::time::now_secs;

/// A key older than this is rotated at its agent's next spawn (the next
/// `agent_jekt_key_ensure` call), not invalidated in place — see
/// docs/specs/SPEC_JEKT_HOST_KEY_TTL_ROTATION_2026_09_14.md §2.
pub const JEKT_KEY_TTL_SECS: i64 = 24 * 60 * 60;

/// The decoded key a row holds: opened from the sealed column with the Vault key, else the plaintext
/// column. The associated data binds it to its row (`jekt:<agent_id>`), so a value moved to another
/// agent's row does not open.
fn open_hmac(key: &str, encoded: &str, sealed: &[u8]) -> Result<Vec<u8>, StoreError> {
    let encoded = signing_key_seal::open_value(&signing_key_seal::aad(&JEKT, key), encoded, sealed)
        .map_err(StoreError::SealedKeyUnopenable)?;
    crate::backend::transcript::withhold::register(&encoded);
    BASE64
        .decode(&encoded)
        .map_err(|e| StoreError::Other(format!("agent_jekt_key: stored key is not valid base64: {e}")))
}

impl Store {
    /// Load this agent's signing key if one has already been minted, without
    /// creating one. Returns raw key bytes (decoded from the stored base64).
    pub fn agent_jekt_key_load(&self, agent_id: &str) -> Result<Option<Vec<u8>>, StoreError> {
        let key = agent_id.to_lowercase();
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT hmac_key, sealed FROM db_agent_jekt_keys WHERE agent_id = ?1")?;
        match stmt.query_row(params![key], |row| Ok((row.get::<_, String>(0)?, row.get::<_, Vec<u8>>(1)?))) {
            Ok((encoded, sealed)) => open_hmac(&key, &encoded, &sealed).map(Some),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    /// When this agent's jekt key expires (unix seconds): its creation plus
    /// [`JEKT_KEY_TTL_SECS`]. Until then no `ensure` rotates it, so a holder
    /// of the key needs nothing newer before this time (identity M4d-3).
    pub fn agent_jekt_key_expires_at(&self, agent_id: &str) -> Result<Option<i64>, StoreError> {
        Ok(self.agent_jekt_key_load_with_created_at(&agent_id.to_lowercase())?.map(|(_, created)| created + JEKT_KEY_TTL_SECS))
    }

    /// Load this agent's signing key together with its mint/last-rotation
    /// time, if one has already been minted.
    fn agent_jekt_key_load_with_created_at(&self, agent_id: &str) -> Result<Option<(Vec<u8>, i64)>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt =
            conn.prepare("SELECT hmac_key, sealed, created_at FROM db_agent_jekt_keys WHERE agent_id = ?1")?;
        match stmt.query_row(params![agent_id], |row| {
            let encoded: String = row.get(0)?;
            let sealed: Vec<u8> = row.get(1)?;
            let created_at: i64 = row.get(2)?;
            Ok((encoded, sealed, created_at))
        }) {
            Ok((encoded, sealed, created_at)) => Ok(Some((open_hmac(agent_id, &encoded, &sealed)?, created_at))),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    /// Replace this agent's signing key with a fresh one, if it has one (none is minted for an agent
    /// that never had one). The old key signs nothing from then on. `true` when a key was replaced.
    /// An existing row is opened first: a sealed key that does not open refuses the rotation, it is
    /// never silently replaced.
    pub fn agent_jekt_key_rotate(&self, agent_id: &str) -> Result<bool, StoreError> {
        let _writing = crate::backend::vault::write_lock();
        let key = agent_id.to_lowercase();
        let aad = signing_key_seal::aad(&JEKT, &key);
        let conn = self.conn.lock().unwrap();
        let existing = {
            let mut stmt = conn.prepare("SELECT hmac_key, sealed FROM db_agent_jekt_keys WHERE agent_id = ?1")?;
            match stmt.query_row(params![key], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?))) {
                Ok(row) => Some(row),
                Err(rusqlite::Error::QueryReturnedNoRows) => None,
                Err(e) => return Err(e.into()),
            }
        };
        let Some((encoded, existing_sealed)) = existing else { return Ok(false) };
        open_hmac(&key, &encoded, &existing_sealed)?;
        // Only a row that exists and opens is replaced: a missing row mints nothing (and touches no key).
        let (hmac_key, sealed) =
            signing_key_seal::mint_columns(&aad, &BASE64.encode(random_seed_bytes()))?;
        let changed = conn.execute(
            "UPDATE db_agent_jekt_keys SET hmac_key = ?1, sealed = ?2, created_at = ?3 WHERE agent_id = ?4",
            params![hmac_key, sealed, now_secs(), key],
        )?;
        Ok(changed > 0)
    }

    /// Return this agent's signing key, minting and persisting a fresh
    /// random one on first use. Race-safe under concurrent first-use: the
    /// insert is `OR IGNORE`, and the winning row (whichever call actually
    /// landed first) is always what gets read back and returned, so two
    /// concurrent callers for the same never-before-seen agent_id agree on
    /// one key instead of each minting and using a different one.
    ///
    /// A key older than `JEKT_KEY_TTL_SECS` is rotated here rather than
    /// returned as-is — see docs/specs/SPEC_JEKT_HOST_KEY_TTL_ROTATION_2026_09_14.md.
    ///
    /// The key is withheld from transcripts from here on (`transcript::withhold`).
    pub fn agent_jekt_key_ensure(&self, agent_id: &str) -> Result<Vec<u8>, StoreError> {
        let key = self.agent_jekt_key_ensure_unwithheld(agent_id)?;
        crate::backend::transcript::withhold::register(&BASE64.encode(&key));
        Ok(key)
    }

    fn agent_jekt_key_ensure_unwithheld(&self, agent_id: &str) -> Result<Vec<u8>, StoreError> {
        let _writing = crate::backend::vault::write_lock();
        let key = agent_id.to_lowercase();
        if let Some((existing, created_at)) = self.agent_jekt_key_load_with_created_at(&key)? {
            if now_secs() - created_at < JEKT_KEY_TTL_SECS {
                return Ok(existing);
            }
            let conn = self.conn.lock().unwrap();
            let aad = signing_key_seal::aad(&JEKT, &key);
            let (hmac_key, sealed) =
                signing_key_seal::mint_columns(&aad, &BASE64.encode(random_seed_bytes()))?;
            // Guarded on the stale created_at we just read so two
            // concurrent rotators for the same overdue agent_id agree on
            // one winner instead of each minting a different key — same
            // "re-read regardless of whether our own write won" shape as
            // the first-mint path below.
            conn.execute(
                "UPDATE db_agent_jekt_keys SET hmac_key = ?1, sealed = ?2, created_at = ?3 \
                 WHERE agent_id = ?4 AND created_at = ?5",
                params![hmac_key, sealed, now_secs(), key, created_at],
            )?;
            let mut stmt = conn.prepare("SELECT hmac_key, sealed FROM db_agent_jekt_keys WHERE agent_id = ?1")?;
            let (winning, winning_sealed): (String, Vec<u8>) =
                stmt.query_row(params![key], |row| Ok((row.get(0)?, row.get(1)?)))?;
            return open_hmac(&key, &winning, &winning_sealed);
        }
        let conn = self.conn.lock().unwrap();
        let aad = signing_key_seal::aad(&JEKT, &key);
        let (hmac_key, sealed) =
            signing_key_seal::mint_columns(&aad, &BASE64.encode(random_seed_bytes()))?;
        conn.execute(
            "INSERT OR IGNORE INTO db_agent_jekt_keys (agent_id, hmac_key, sealed, created_at) VALUES (?1, ?2, ?3, ?4)",
            params![key, hmac_key, sealed, now_secs()],
        )?;
        // Re-read regardless of whether our insert won the race — this is
        // the single source of truth for "what key does this agent have,"
        // not an assumption that our own insert succeeded.
        let mut stmt = conn.prepare("SELECT hmac_key, sealed FROM db_agent_jekt_keys WHERE agent_id = ?1")?;
        let (winning, winning_sealed): (String, Vec<u8>) =
            stmt.query_row(params![key], |row| Ok((row.get(0)?, row.get(1)?)))?;
        open_hmac(&key, &winning, &winning_sealed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn object_store() -> Store {
        Store::open(std::path::Path::new(":memory:")).unwrap()
    }

    #[test]
    fn rotate_replaces_an_existing_key_and_mints_none() {
        let store = object_store();
        assert!(!store.agent_jekt_key_rotate("agentx").unwrap(), "no key, nothing replaced");
        assert!(store.agent_jekt_key_load("agentx").unwrap().is_none(), "and none minted");
        let old = store.agent_jekt_key_ensure("agentx").unwrap();
        assert!(store.agent_jekt_key_rotate("AgentX").unwrap());
        let new = store.agent_jekt_key_load("agentx").unwrap().unwrap();
        assert_ne!(old, new);
        assert_eq!(new.len(), 32);
    }

    #[test]
    fn a_stored_key_is_withheld_when_it_is_only_read() {
        let store = object_store();
        // Written by an earlier run: nothing in this process has ensured it.
        let stored = ["stored-jekt-key-0415-", "QwErTyUiOpAsDf=="].concat();
        store.conn.lock().unwrap().execute(
            "INSERT INTO db_agent_jekt_keys (agent_id, hmac_key, created_at) VALUES ('load-only', ?1, ?2)",
            params![stored, now_secs()],
        ).unwrap();
        assert_eq!(crate::backend::transcript::withhold::text(&stored), stored, "not registered yet");
        store.agent_jekt_key_load("load-only").ok();
        assert_eq!(crate::backend::transcript::withhold::text(&stored), crate::backend::transcript::withhold::MARK);
    }

    #[test]
    fn load_returns_none_when_unminted() {
        let store = object_store();
        assert!(store.agent_jekt_key_load("agentx").unwrap().is_none());
    }

    #[test]
    fn ensure_mints_a_32_byte_key() {
        let store = object_store();
        let key = store.agent_jekt_key_ensure("agentx").unwrap();
        assert_eq!(key.len(), 32);
    }

    #[test]
    fn ensure_is_idempotent_same_agent_gets_same_key() {
        let store = object_store();
        let first = store.agent_jekt_key_ensure("AgentX").unwrap();
        let second = store.agent_jekt_key_ensure("agentx").unwrap(); // case-insensitive
        assert_eq!(first, second);
    }

    #[test]
    fn different_agents_get_different_keys() {
        let store = object_store();
        let a = store.agent_jekt_key_ensure("agentx").unwrap();
        let b = store.agent_jekt_key_ensure("agenty").unwrap();
        assert_ne!(a, b);
    }

    #[test]
    fn ensure_then_load_round_trips() {
        let store = object_store();
        let minted = store.agent_jekt_key_ensure("agentx").unwrap();
        let loaded = store.agent_jekt_key_load("agentx").unwrap().unwrap();
        assert_eq!(minted, loaded);
    }

    /// Backdates the stored `created_at` for `agent_id` directly via SQL —
    /// simulates "this key was minted a while ago" without sleeping in a
    /// test.
    fn backdate(store: &Store, agent_id: &str, age_secs: i64) {
        let conn = store.conn.lock().unwrap();
        conn.execute(
            "UPDATE db_agent_jekt_keys SET created_at = ?1 WHERE agent_id = ?2",
            params![now_secs() - age_secs, agent_id],
        )
        .unwrap();
    }

    #[test]
    fn ensure_does_not_rotate_before_ttl_expiry() {
        let store = object_store();
        let first = store.agent_jekt_key_ensure("agentx").unwrap();
        backdate(&store, "agentx", JEKT_KEY_TTL_SECS - 60);
        let second = store.agent_jekt_key_ensure("agentx").unwrap();
        assert_eq!(first, second, "a key under the TTL must be returned unchanged");
    }

    #[test]
    fn ensure_rotates_key_after_ttl_expiry() {
        let store = object_store();
        let first = store.agent_jekt_key_ensure("agentx").unwrap();
        backdate(&store, "agentx", JEKT_KEY_TTL_SECS + 60);
        let second = store.agent_jekt_key_ensure("agentx").unwrap();
        assert_ne!(first, second, "a key past the TTL must be rotated to a fresh one");
        assert_eq!(second.len(), 32);
    }

    #[test]
    fn rotation_is_reflected_by_load_not_just_ensure() {
        let store = object_store();
        let first = store.agent_jekt_key_ensure("agentx").unwrap();
        backdate(&store, "agentx", JEKT_KEY_TTL_SECS + 60);
        let rotated = store.agent_jekt_key_ensure("agentx").unwrap();
        let loaded = store.agent_jekt_key_load("agentx").unwrap().unwrap();
        assert_eq!(loaded, rotated);
        assert_ne!(loaded, first, "load must see the rotated key, not the original");
    }

    #[test]
    fn other_agents_keys_are_unaffected_by_one_agents_rotation() {
        let store = object_store();
        let a_before = store.agent_jekt_key_ensure("agentx").unwrap();
        let b = store.agent_jekt_key_ensure("agenty").unwrap();
        backdate(&store, "agentx", JEKT_KEY_TTL_SECS + 60);
        let a_after = store.agent_jekt_key_ensure("agentx").unwrap();
        assert_ne!(a_before, a_after);
        assert_eq!(b, store.agent_jekt_key_load("agenty").unwrap().unwrap());
    }

    #[test]
    fn a_sealed_key_that_does_not_open_fails_closed_and_is_not_rotated() {
        use crate::backend::storage::signing_key_seal;
        use crate::backend::vault::seal;
        seal::use_test_key();
        signing_key_seal::clear_unavailable();
        let store = object_store();
        let sealed = signing_key_seal::seal_value(&seal::cached().unwrap(), "jekt-v1:someone-else", "other-key").unwrap();
        store
            .conn
            .lock()
            .unwrap()
            .execute(
                "INSERT INTO db_agent_jekt_keys (agent_id, hmac_key, sealed, created_at) VALUES ('agentx', '', ?1, 1)",
                params![sealed.clone()],
            )
            .unwrap();
        assert!(store.agent_jekt_key_load("agentx").is_err());
        assert!(store.agent_jekt_key_ensure("agentx").is_err(), "a key that cannot open is never rotated over");
        assert!(
            store.agent_jekt_key_rotate("agentx").is_err(),
            "a direct rotate refuses over a sealed key it cannot open"
        );
        let now: Vec<u8> = store
            .conn
            .lock()
            .unwrap()
            .query_row("SELECT sealed FROM db_agent_jekt_keys WHERE agent_id = 'agentx'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(now, sealed, "the sealed row is left as it was");
    }
}
