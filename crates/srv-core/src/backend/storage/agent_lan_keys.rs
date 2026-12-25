// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Per-agent Ed25519 keypair for LAN-tier jekt sender verification.
//! See db_agent_lan_keys in migrations.rs (OBJECT_SCHEMA_VERSION v19) and
//! docs/specs/SPEC_JEKT_LAN_TIER_SIGNING_2026_08_15.md §2.1.
//!
//! Mirrors agent_jekt_keys.rs exactly, asymmetric instead of symmetric: one
//! row per locally-registered agent_id, minted once (first call to
//! `agent_lan_key_ensure`); the PRIVATE half leaves this srv instance only
//! for that ONE agent (its MCP fetches it with its own identity token from
//! `GET /agentmux/agents/self/keys`, with a copy in its MCP config as
//! `AGENTMUX_LAN_KEY`) — never into any other agent's env, and never served
//! to any other caller. The public half is not secret — it's what gets
//! handed to LAN peers on request (see `LanDiscovery::find_agent_lan_pubkey`)
//! so they can verify this agent's outgoing signatures.

use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use rusqlite::params;

use super::error::StoreError;
use super::host_lan_keys::{short, HostKey, HostKeyKind, HostLanKeys};
use super::signing_key_seal::{self, LAN};
use super::store::Store;

use crate::backend::vault::seal;

use agentmux_common::time::now_secs;

/// 32 bytes of randomness via two v4 UUIDs, for every key table in this
/// module (LAN, WAN, jekt, WAN identity) and the agent tokens. Avoids adding a `rand`/`getrandom`
/// dependency: `uuid`'s v4 generation is already CSPRNG-backed, and
/// `ed25519_dalek::SigningKey::from_bytes` accepts any 32 bytes of
/// randomness as a valid seed (deterministic derivation from the seed, not
/// a call into an RNG itself).
pub(super) fn random_seed_bytes() -> [u8; 32] {
    let mut bytes = [0u8; 32];
    bytes[..16].copy_from_slice(uuid::Uuid::new_v4().as_bytes());
    bytes[16..].copy_from_slice(uuid::Uuid::new_v4().as_bytes());
    bytes
}

/// An agent's LAN signing keypair, both halves base64-encoded for
/// storage/transport.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentLanKeypair {
    pub public_key: String,
    pub private_key: String,
}

/// This channel's row for `key` (folded), and when it was minted. The private half is sealed with the
/// Vault key (`signing_key_seal.rs`); a sealed row that does not open is an error, never "no key".
fn read_local(conn: &rusqlite::Connection, key: &str) -> Result<Option<(AgentLanKeypair, i64)>, StoreError> {
    let mut stmt =
        conn.prepare("SELECT public_key, private_key, sealed, created_at FROM db_agent_lan_keys WHERE agent_id = ?1")?;
    match stmt.query_row(params![key], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, Vec<u8>>(2)?,
            row.get::<_, i64>(3)?,
        ))
    }) {
        Ok((_, private_key, sealed, _)) if signing_key_seal::holds_no_key(&private_key, &sealed) => Ok(None),
        Ok((public_key, private_key, sealed, created_at)) => {
            let private_key =
                signing_key_seal::open_value(&signing_key_seal::aad(&LAN, key), &private_key, &sealed)
                    .map_err(StoreError::SealedKeyUnopenable)?;
            Ok(Some((AgentLanKeypair { public_key, private_key }, created_at)))
        }
        Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn write_local(conn: &rusqlite::Connection, key: &str, pair: &AgentLanKeypair, created_at: i64) -> Result<(), StoreError> {
    let aad = signing_key_seal::aad(&LAN, key);
    let (private_key, sealed) = signing_key_seal::mint_columns(&aad, &pair.private_key)?;
    conn.execute(
        "INSERT INTO db_agent_lan_keys (agent_id, public_key, private_key, sealed, created_at) VALUES (?1, ?2, ?3, ?4, ?5) ON CONFLICT (agent_id) DO UPDATE SET public_key = ?2, private_key = ?3, sealed = ?4, created_at = ?5",
        params![key, pair.public_key, private_key, sealed, created_at],
    )?;
    Ok(())
}

/// This channel's key for `key`, made to agree with the host's (`host_lan_keys.rs`): the host's key
/// replaces the channel's own, and a channel key the host has no key for becomes the host's when
/// `publish`. Without a host table, or when it cannot be reached, the channel's own key.
pub(super) fn aligned_name_key(
    conn: &rusqlite::Connection,
    host: Option<&HostLanKeys>,
    key: &str,
    publish: bool,
) -> Result<Option<AgentLanKeypair>, StoreError> {
    let local = read_local(conn, key)?;
    let Some(host) = host else { return Ok(local.map(|(pair, _)| pair)) };
    let candidate = local.as_ref().filter(|_| publish).map(|(pair, at)| HostKey { pair: pair.clone(), created_at: *at });
    match host.claim(HostKeyKind::Name, key, candidate.as_ref()) {
        Ok(Some(h)) => {
            if local.as_ref().map(|(pair, _)| pair) != Some(&h.pair) {
                write_local(conn, key, &h.pair, h.created_at)?;
                tracing::info!(agent = key, key = short(&h.pair.public_key), "LAN key: adopted the host's key for the agent");
            }
            Ok(Some(h.pair))
        }
        Ok(None) => Ok(local.map(|(pair, _)| pair)),
        // A sealed host key that does not open is not an unreachable table: minting a fresh key over it
        // would change the identity every peer pins. Let it fail the call.
        Err(e @ StoreError::SealedKeyUnopenable(_)) => Err(e),
        Err(e) => {
            tracing::warn!(agent = key, error = %e, "LAN key: the host's key table is unreachable, using this channel's own");
            Ok(local.map(|(pair, _)| pair))
        }
    }
}

/// A keypair's private half is never written into a transcript (`transcript::withhold`).
fn withhold_private(pair: Option<&AgentLanKeypair>) {
    if let Some(pair) = pair {
        crate::backend::transcript::withhold::register(&pair.private_key);
    }
}

impl Store {
    /// Load this agent's LAN keypair if one has already been minted,
    /// without creating one. The host's key when it has one (see `host_lan_keys.rs`).
    /// The private key is withheld from transcripts from here on (`transcript::withhold`).
    pub fn agent_lan_key_load(&self, agent_id: &str) -> Result<Option<AgentLanKeypair>, StoreError> {
        let _writing = crate::backend::vault::write_lock();
        let key = agent_id.to_lowercase();
        let host = self.host_lan_keys();
        let conn = self.conn.lock().unwrap();
        let pair = aligned_name_key(&conn, host.as_deref(), &key, true)?;
        withhold_private(pair.as_ref());
        Ok(pair)
    }

    /// This agent's PUBLIC key — the half safe to hand to a LAN
    /// peer's pubkey-lookup query (see `LanDiscovery::find_agent_lan_pubkey`
    /// and the `GET /agentmux/reactive/agent` handler it calls). Only the public
    /// half is returned, but it goes through `agent_lan_key_load`: the keypair is
    /// read and brought level with the host's key (adopted, or published when the
    /// host has none), so a peer is never told a key the agent no longer signs with.
    pub fn agent_lan_public_key_load(&self, agent_id: &str) -> Result<Option<String>, StoreError> {
        Ok(self.agent_lan_key_load(agent_id)?.map(|pair| pair.public_key))
    }

    /// This channel's stored public key for `agent_id`: nothing is opened, and the host table is not asked.
    pub(crate) fn agent_lan_public_key_stored(&self, agent_id: &str) -> Result<Option<String>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT public_key FROM db_agent_lan_keys WHERE agent_id = ?1")?;
        match stmt.query_row(params![agent_id.to_lowercase()], |r| r.get(0)) {
            Ok(public) => Ok(Some(public)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    /// Remove this channel's jekt and LAN keys of `agent_id`, so its next launch makes new ones. Nothing is opened
    /// or sealed. `true` when a row was removed.
    pub(crate) fn agent_signing_keys_remove(&self, agent_id: &str) -> Result<bool, StoreError> {
        let _writing = crate::backend::vault::write_lock();
        let key = agent_id.to_lowercase();
        let conn = self.conn.lock().unwrap();
        let jekt = conn.execute("DELETE FROM db_agent_jekt_keys WHERE agent_id = ?1", params![key])?;
        let lan = conn.execute("DELETE FROM db_agent_lan_keys WHERE agent_id = ?1", params![key])?;
        Ok(jekt + lan > 0)
    }

    /// Replace this agent's LAN keypair with a fresh one, if it has one (none is minted for an agent
    /// that never had one). The old private key signs nothing that verifies from then on. `true` when a
    /// keypair was replaced. The host's key is replaced too, so every channel signs with the new one.
    pub fn agent_lan_key_rotate(&self, agent_id: &str) -> Result<bool, StoreError> {
        let _writing = crate::backend::vault::write_lock();
        let (public_bytes, private_bytes) = agentmux_common::jekt_sign::generate_lan_keypair(random_seed_bytes());
        let key = agent_id.to_lowercase();
        let fresh = AgentLanKeypair { public_key: BASE64.encode(public_bytes), private_key: BASE64.encode(private_bytes) };
        let now = now_secs();
        let conn = self.conn.lock().unwrap();
        if read_local(&conn, &key)?.is_none() {
            return Ok(false);
        }
        // The host's key first, and a failure fails the rotation: with the old key left there, the next
        // load on any channel would adopt it over the new one and undo the rotation.
        if let Some(host) = self.host_lan_keys() {
            host.replace(HostKeyKind::Name, &key, &HostKey { pair: fresh.clone(), created_at: now })?;
        }
        let aad = signing_key_seal::aad(&LAN, &key);
        let (private_key, sealed) = signing_key_seal::mint_columns(&aad, &fresh.private_key)?;
        let changed = conn.execute(
            "UPDATE db_agent_lan_keys SET public_key = ?1, private_key = ?2, sealed = ?3, created_at = ?4 WHERE agent_id = ?5",
            params![fresh.public_key, private_key, sealed, now, key],
        )?;
        Ok(changed > 0)
    }

    /// Return this agent's LAN keypair: the host's if it has one, else this channel's own (which then
    /// becomes the host's), else a fresh random one, minted and published on first use. Race-safe under
    /// concurrent first use: the insert on the channel row and the one on the host row each leave an
    /// existing key alone, so every caller ends up with the one keypair that won.
    pub fn agent_lan_key_ensure(&self, agent_id: &str) -> Result<AgentLanKeypair, StoreError> {
        let pair = self.agent_lan_key_ensure_unwithheld(agent_id)?;
        withhold_private(Some(&pair));
        Ok(pair)
    }

    fn agent_lan_key_ensure_unwithheld(&self, agent_id: &str) -> Result<AgentLanKeypair, StoreError> {
        let _writing = crate::backend::vault::write_lock();
        let key = agent_id.to_lowercase();
        let host = self.host_lan_keys();
        let conn = self.conn.lock().unwrap();
        if let Some(existing) = aligned_name_key(&conn, host.as_deref(), &key, true)? {
            return Ok(existing);
        }
        let seed = random_seed_bytes();
        let (public_bytes, private_bytes) = agentmux_common::jekt_sign::generate_lan_keypair(seed);
        let aad = signing_key_seal::aad(&LAN, &key);
        let (private_key, sealed) =
            signing_key_seal::mint_columns(&aad, &BASE64.encode(private_bytes))?;
        conn.execute(
            "INSERT INTO db_agent_lan_keys (agent_id, public_key, private_key, sealed, created_at) VALUES (?1, ?2, ?3, ?4, ?5) \
             ON CONFLICT (agent_id) DO UPDATE SET public_key = ?2, private_key = ?3, sealed = ?4, created_at = ?5 \
             WHERE private_key = '' AND length(sealed) = 0",
            params![key, BASE64.encode(public_bytes), private_key, sealed, now_secs()],
        )?;
        // Re-read regardless of whether our insert won the race — single
        // source of truth for "what keypair does this agent have," not an
        // assumption that our own insert succeeded. Publishing it to the host here is what makes a
        // second channel, minting at the same moment, end up with this one.
        aligned_name_key(&conn, host.as_deref(), &key, true)?.ok_or(StoreError::NotFound)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn object_store() -> Store {
        Store::open(std::path::Path::new(":memory:")).unwrap()
    }

    #[test]
    fn rotate_replaces_an_existing_keypair_and_mints_none() {
        let store = object_store();
        assert!(!store.agent_lan_key_rotate("agentx").unwrap(), "no keypair, nothing replaced");
        assert!(store.agent_lan_key_load("agentx").unwrap().is_none(), "and none minted");
        let old = store.agent_lan_key_ensure("agentx").unwrap();
        assert!(store.agent_lan_key_rotate("AgentX").unwrap());
        let new = store.agent_lan_key_load("agentx").unwrap().unwrap();
        assert_ne!(old.private_key, new.private_key);
        assert_ne!(old.public_key, new.public_key);
    }

    /// The row an older build leaves after it reads a sealed key's empty plaintext column as the key.
    fn blank_row(store: &Store, public_key: &str) {
        let conn = store.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO db_agent_lan_keys (agent_id, public_key, private_key, sealed, created_at) VALUES ('agentx', ?1, '', x'', 1)",
            params![public_key],
        )
        .unwrap();
    }

    #[test]
    fn a_row_with_no_key_adopts_the_hosts_key() {
        let dir = tempfile::tempdir().unwrap();
        let host = std::sync::Arc::new(HostLanKeys::open(&dir.path().join("identity-store.db")).unwrap());
        let other = object_store();
        other.set_host_lan_keys(host.clone());
        let key = other.agent_lan_key_ensure("agentx").unwrap();
        let store = object_store();
        store.set_host_lan_keys(host);
        blank_row(&store, &key.public_key);

        assert_eq!(store.agent_lan_key_load("agentx").unwrap(), Some(key.clone()));
        assert_eq!(store.agent_lan_key_ensure("agentx").unwrap(), key);
    }

    #[test]
    fn a_row_with_no_key_and_no_host_key_is_minted_over() {
        let store = object_store();
        blank_row(&store, "pub");
        assert!(store.agent_lan_key_load("agentx").unwrap().is_none());
        let key = store.agent_lan_key_ensure("agentx").unwrap();
        assert_ne!(key.public_key, "pub");
        assert_eq!(store.agent_lan_key_load("agentx").unwrap(), Some(key));
    }

    #[test]
    fn a_host_row_with_no_key_takes_the_channels() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("identity-store.db");
        let host = std::sync::Arc::new(HostLanKeys::open(&path).unwrap());
        rusqlite::Connection::open(&path)
            .unwrap()
            .execute(
                "INSERT INTO db_host_lan_keys (kind, subject, public_key, private_key, sealed, created_at) VALUES ('name', 'agentx', 'pub', '', x'', 1)",
                [],
            )
            .unwrap();
        let store = object_store();
        store.set_host_lan_keys(host.clone());
        let key = store.agent_lan_key_ensure("agentx").unwrap();
        assert_ne!(key.public_key, "pub");
        assert_eq!(host.claim(HostKeyKind::Name, "agentx", None).unwrap().unwrap().pair, key);
    }

    #[test]
    fn load_returns_none_when_unminted() {
        let store = object_store();
        assert!(store.agent_lan_key_load("agentx").unwrap().is_none());
        assert!(store.agent_lan_public_key_load("agentx").unwrap().is_none());
    }

    #[test]
    fn ensure_mints_a_valid_base64_keypair() {
        let store = object_store();
        let keypair = store.agent_lan_key_ensure("agentx").unwrap();
        let pub_bytes = BASE64.decode(&keypair.public_key).unwrap();
        let priv_bytes = BASE64.decode(&keypair.private_key).unwrap();
        assert_eq!(pub_bytes.len(), 32);
        assert_eq!(priv_bytes.len(), 32);
        assert_ne!(keypair.public_key, keypair.private_key);
    }

    #[test]
    fn ensure_is_idempotent_same_agent_gets_same_keypair() {
        let store = object_store();
        let first = store.agent_lan_key_ensure("AgentX").unwrap();
        let second = store.agent_lan_key_ensure("agentx").unwrap(); // case-insensitive
        assert_eq!(first, second);
    }

    #[test]
    fn different_agents_get_different_keypairs() {
        let store = object_store();
        let a = store.agent_lan_key_ensure("agentx").unwrap();
        let b = store.agent_lan_key_ensure("agenty").unwrap();
        assert_ne!(a.public_key, b.public_key);
        assert_ne!(a.private_key, b.private_key);
    }

    #[test]
    fn ensure_then_load_round_trips() {
        let store = object_store();
        let minted = store.agent_lan_key_ensure("agentx").unwrap();
        let loaded = store.agent_lan_key_load("agentx").unwrap().unwrap();
        assert_eq!(minted, loaded);
    }

    #[test]
    fn public_key_load_matches_the_public_half_of_the_full_keypair() {
        let store = object_store();
        let minted = store.agent_lan_key_ensure("agentx").unwrap();
        let public_only = store.agent_lan_public_key_load("agentx").unwrap().unwrap();
        assert_eq!(minted.public_key, public_only);
    }

    #[test]
    fn a_minted_keypair_can_sign_and_verify_a_real_jekt() {
        // End-to-end sanity through the actual jekt_sign functions, not just
        // storage round-tripping — proves the stored encoding is exactly
        // what generate_lan_keypair/sign_lan_jekt/verify_lan_jekt expect.
        let store = object_store();
        let keypair = store.agent_lan_key_ensure("agentx").unwrap();
        let private = BASE64.decode(&keypair.private_key).unwrap();
        let public = BASE64.decode(&keypair.public_key).unwrap();
        let sig = agentmux_common::jekt_sign::sign_lan_jekt(
            &private, "msg-1", "agentx", "agenty", 1_000, "hello",
        )
        .unwrap();
        assert!(agentmux_common::jekt_sign::verify_lan_jekt(
            &public, "msg-1", "agentx", "agenty", 1_000, "hello", &sig,
        ));
    }

    fn columns(store: &Store, agent: &str) -> (String, Vec<u8>) {
        store
            .conn
            .lock()
            .unwrap()
            .query_row(
                "SELECT private_key, sealed FROM db_agent_lan_keys WHERE agent_id = ?1",
                params![agent],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap()
    }

    #[test]
    fn a_mint_after_the_vault_key_is_read_writes_the_private_key_sealed_only() {
        use crate::backend::vault::seal;
        seal::use_test_key();
        let store = object_store();
        let minted = store.agent_lan_key_ensure("agentx").unwrap();
        let (plain, sealed) = columns(&store, "agentx");
        assert_eq!(plain, "", "the private key is not left plaintext");
        assert!(!sealed.is_empty());
        assert_eq!(store.agent_lan_key_load("agentx").unwrap().unwrap(), minted, "it opens back");
    }

    #[test]
    fn a_sealed_key_that_does_not_open_fails_closed_and_is_not_reminted() {
        use crate::backend::vault::seal;
        use crate::backend::storage::signing_key_seal;
        seal::use_test_key();
        let store = object_store();
        // Sealed for another row, so it is present but cannot open here.
        let sealed = signing_key_seal::seal_value(&seal::cached().unwrap(), "lan-v1:someone-else", "other-key").unwrap();
        store
            .conn
            .lock()
            .unwrap()
            .execute(
                "INSERT INTO db_agent_lan_keys (agent_id, public_key, private_key, sealed, created_at) VALUES ('agentx', 'pub', '', ?1, 1)",
                params![sealed.clone()],
            )
            .unwrap();
        assert!(store.agent_lan_key_load("agentx").is_err(), "a sealed row that cannot open is not 'no key'");
        assert!(store.agent_lan_key_ensure("agentx").is_err(), "and is never minted over");
        assert_eq!(columns(&store, "agentx").1, sealed, "the sealed row is left as it was");
    }
}
