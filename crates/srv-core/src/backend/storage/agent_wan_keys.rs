// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Per-agent Ed25519 keypair for general agent-to-agent WAN-tier jekt
//! signing. See `db_agent_wan_keys` in migrations.rs (OBJECT_SCHEMA_VERSION
//! v36).
//!
//! Mirrors `agent_lan_keys.rs`: one row per locally-registered agent_id,
//! minted once (first call to `agent_wan_key_ensure`). Since W3-S the key in
//! use is the channel-wide `wan.db`'s, imported from here once
//! (`Store::channel_wan_key`). The PRIVATE half never leaves srv: srv signs
//! WAN jekts itself (SPEC_WAN_JEKT_SIGNED_BY_SRV_2026_10_14.md); before that
//! it was injected into the agent's MCP env as `AGENTMUX_WAN_KEY`. The public
//! half is what gets published to the account's key directory so a WAN
//! counterpart can verify this agent's outgoing signatures.
//!
//! **Why this is a separate table from `db_agent_lan_keys` rather than a reuse
//! of the same keypair.** The two tiers need different key *lifecycles*, and
//! that difference is structural, not stylistic:
//!
//!  - A LAN public key is permanently trust-on-first-use pinned by every peer
//!    that has ever seen it (`db_lan_peer_pubkey_pins`, no expiry, no re-pin
//!    path), which is exactly why `SPEC_JEKT_HOST_KEY_TTL_ROTATION_2026_09_14.md`
//!    §4 declined to rotate LAN keys — rotation would turn every pinned peer
//!    into a permanent false "active forgery" alarm.
//!  - A WAN public key is served from an authoritative registry the receiver
//!    queries, so rotation is a republish rather than a spoofing alarm, and
//!    the spec intends WAN keys to rotate.
//!
//! One keypair cannot have both lifecycles. Keeping them separate also means
//! a compromise of one tier's key does not hand over the other's.

use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use rusqlite::params;

use super::error::StoreError;
use super::signing_key_seal::{self, WAN_LEGACY};
use super::store::Store;

use crate::backend::vault::seal;

use agentmux_common::time::now_secs;

use super::agent_lan_keys::random_seed_bytes;

/// An agent's WAN signing keypair, both halves base64-encoded for
/// storage/transport, plus the version the publish/rotation phases will use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentWanKeypair {
    pub public_key: String,
    pub private_key: String,
    /// Monotonic version of this keypair, starting at 1. Reserved for the
    /// version-synchronised publish (§3.2) and rotation (§3.6) phases —
    /// nothing reads it yet, and it is stored now only so adopting those
    /// phases needs no second schema change.
    pub key_version: i64,
}

impl Store {
    /// The agent's WAN signing key: the channel-wide `wan.db`'s, the one
    /// srv publishes and signs with at the origin
    /// (`muxbus::relay::wan_sign_at_origin`). This version's key above is
    /// carried over only the first time. No agent holds a copy
    /// (SPEC_WAN_JEKT_SIGNED_BY_SRV_2026_10_14.md): from 2026-10-09 to #4896
    /// the agent signed with this table's key while srv checked `wan.db`'s,
    /// and every WAN jekt went out unsigned.
    pub fn channel_wan_key(
        &self,
        wan: &super::wan_identity::WanIdentityStore,
        agent_id: &str,
    ) -> Result<super::wan_identity::WanAgentKey, StoreError> {
        // A sealed legacy row that does not open fails this call: passing `None` on would let
        // `agent_key_ensure` mint a fresh WAN identity over it.
        let legacy = self.agent_wan_key_load(agent_id)?;
        let import = legacy.as_ref().map(|k| (k.public_key.as_str(), k.private_key.as_str()));
        wan.agent_key_ensure(agent_id, import)
    }

    /// Load this agent's WAN keypair if one has already been minted, without
    /// creating one. The private half is sealed with the Vault key; a sealed row that does not open is
    /// an error, never "no key".
    pub fn agent_wan_key_load(&self, agent_id: &str) -> Result<Option<AgentWanKeypair>, StoreError> {
        let key = agent_id.to_lowercase();
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT public_key, private_key, sealed, key_version FROM db_agent_wan_keys WHERE agent_id = ?1",
        )?;
        match stmt.query_row(params![key], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Vec<u8>>(2)?,
                row.get::<_, i64>(3)?,
            ))
        }) {
            Ok((public_key, private_key, sealed, key_version)) => {
                let private_key =
                    signing_key_seal::open_value(&signing_key_seal::aad(&WAN_LEGACY, &key), &private_key, &sealed)
                        .map_err(StoreError::SealedKeyUnopenable)?;
                crate::backend::transcript::withhold::register(&private_key);
                Ok(Some(AgentWanKeypair { public_key, private_key, key_version }))
            }
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    /// Remove this agent's legacy WAN keypair, so the channel-wide `wan.db` key is not imported from it
    /// again. `true` when a row was removed.
    pub fn agent_wan_key_delete(&self, agent_id: &str) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap();
        let removed = conn.execute("DELETE FROM db_agent_wan_keys WHERE agent_id = ?1", params![agent_id.to_lowercase()])?;
        Ok(removed > 0)
    }

    /// Return this agent's WAN keypair, minting and persisting a fresh random
    /// one on first use. Race-safe under concurrent first-use — same
    /// `INSERT OR IGNORE` + re-read pattern as `agent_lan_key_ensure`: two
    /// concurrent callers for the same never-before-seen agent_id agree on one
    /// keypair instead of each minting and using a different one.
    ///
    /// Note there is deliberately no TTL/rotation branch here yet, unlike
    /// `agent_jekt_key_ensure`. Rotation needs the continuity chain described
    /// in the spec's §3.6 (a new key signed by its predecessor) to be
    /// distinguishable from a registry rewrite; rotating before that exists
    /// would trade one gap for a worse one.
    /// The private key is withheld from transcripts from here on (`transcript::withhold`).
    pub fn agent_wan_key_ensure(&self, agent_id: &str) -> Result<AgentWanKeypair, StoreError> {
        let pair = self.agent_wan_key_ensure_unwithheld(agent_id)?;
        crate::backend::transcript::withhold::register(&pair.private_key);
        Ok(pair)
    }

    fn agent_wan_key_ensure_unwithheld(&self, agent_id: &str) -> Result<AgentWanKeypair, StoreError> {
        let _writing = crate::backend::vault::write_lock();
        let key = agent_id.to_lowercase();
        if let Some(existing) = self.agent_wan_key_load(&key)? {
            return Ok(existing);
        }
        let conn = self.conn.lock().unwrap();
        let seed = random_seed_bytes();
        let (public_bytes, private_bytes) = agentmux_common::jekt_sign::generate_wan_keypair(seed);
        let public_key = BASE64.encode(public_bytes);
        let aad = signing_key_seal::aad(&WAN_LEGACY, &key);
        let (private_key, sealed) =
            signing_key_seal::mint_columns(&aad, &BASE64.encode(private_bytes))?;
        conn.execute(
            "INSERT OR IGNORE INTO db_agent_wan_keys (agent_id, public_key, private_key, sealed, key_version, created_at) \
             VALUES (?1, ?2, ?3, ?4, 1, ?5)",
            params![key, public_key, private_key, sealed, now_secs()],
        )?;
        // Re-read regardless of whether our insert won the race — single
        // source of truth for "what keypair does this agent have," not an
        // assumption that our own insert succeeded.
        let mut stmt = conn.prepare(
            "SELECT public_key, private_key, sealed, key_version FROM db_agent_wan_keys WHERE agent_id = ?1",
        )?;
        let (public_key, private_key, sealed, key_version): (String, String, Vec<u8>, i64) =
            stmt.query_row(params![key], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)))?;
        let private_key =
            signing_key_seal::open_value(&signing_key_seal::aad(&WAN_LEGACY, &key), &private_key, &sealed)
                .map_err(StoreError::SealedKeyUnopenable)?;
        Ok(AgentWanKeypair { public_key, private_key, key_version })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn object_store() -> Store {
        Store::open(std::path::Path::new(":memory:")).unwrap()
    }

    #[test]
    fn load_returns_none_when_unminted() {
        let store = object_store();
        assert!(store.agent_wan_key_load("agentx").unwrap().is_none());
    }

    #[test]
    fn ensure_mints_a_valid_base64_keypair() {
        let store = object_store();
        let keypair = store.agent_wan_key_ensure("agentx").unwrap();
        let pub_bytes = BASE64.decode(&keypair.public_key).unwrap();
        let priv_bytes = BASE64.decode(&keypair.private_key).unwrap();
        assert_eq!(pub_bytes.len(), 32);
        assert_eq!(priv_bytes.len(), 32);
        assert_ne!(keypair.public_key, keypair.private_key);
        assert_eq!(keypair.key_version, 1);
    }

    #[test]
    fn ensure_is_idempotent_same_agent_gets_same_keypair() {
        let store = object_store();
        let first = store.agent_wan_key_ensure("AgentX").unwrap();
        let second = store.agent_wan_key_ensure("agentx").unwrap(); // case-insensitive
        assert_eq!(first, second);
    }

    #[test]
    fn different_agents_get_different_keypairs() {
        let store = object_store();
        let a = store.agent_wan_key_ensure("agentx").unwrap();
        let b = store.agent_wan_key_ensure("agenty").unwrap();
        assert_ne!(a.public_key, b.public_key);
        assert_ne!(a.private_key, b.private_key);
    }

    #[test]
    fn ensure_then_load_round_trips() {
        let store = object_store();
        let minted = store.agent_wan_key_ensure("agentx").unwrap();
        let loaded = store.agent_wan_key_load("agentx").unwrap().unwrap();
        assert_eq!(minted, loaded);
    }

    #[test]
    fn a_minted_keypair_can_sign_and_verify_a_real_jekt() {
        // End-to-end sanity through the actual jekt_sign functions, not just
        // storage round-tripping — proves the stored encoding is exactly what
        // generate_wan_keypair/sign_wan_jekt/verify_wan_jekt expect.
        let store = object_store();
        let keypair = store.agent_wan_key_ensure("agentx").unwrap();
        let private = BASE64.decode(&keypair.private_key).unwrap();
        let public = BASE64.decode(&keypair.public_key).unwrap();
        let sig = agentmux_common::jekt_sign::sign_wan_jekt(
            &private, "msg-1", "agentx", "narko", "stable", "agenty", 1_000, "hello",
        )
        .unwrap();
        assert!(agentmux_common::jekt_sign::verify_wan_jekt(
            &public, "msg-1", "agentx", "narko", "stable", "agenty", 1_000, "hello", &sig,
        ));
    }

    #[test]
    fn an_agents_wan_and_lan_keypairs_are_independent() {
        // The tables must not share key material — see this module's doc
        // comment for why their lifecycles differ. A shared keypair would also
        // make the domain separation in jekt_sign the only thing standing
        // between a LAN signature and a WAN trust claim.
        let store = object_store();
        let wan = store.agent_wan_key_ensure("agentx").unwrap();
        let lan = store.agent_lan_key_ensure("agentx").unwrap();
        assert_ne!(wan.public_key, lan.public_key);
        assert_ne!(wan.private_key, lan.private_key);
    }

    #[test]
    fn channel_wan_key_propagates_an_unopenable_sealed_legacy_key() {
        use crate::backend::storage::error::StoreError;
        use crate::backend::storage::signing_key_seal;
        use crate::backend::vault::seal;
        seal::use_test_key();
        signing_key_seal::clear_unavailable();
        let store = object_store();
        let (_dir, wan) = crate::backend::storage::wan_identity::attach_temp_wan_identity(&store);
        let sealed =
            signing_key_seal::seal_value(&seal::cached().unwrap(), "wan-legacy-v1:someone-else", "another-key").unwrap();
        store
            .conn
            .lock()
            .unwrap()
            .execute(
                "INSERT INTO db_agent_wan_keys (agent_id, public_key, private_key, sealed, key_version, created_at) VALUES ('aria', 'pub', '', ?1, 1, 1)",
                params![sealed],
            )
            .unwrap();
        assert!(
            matches!(store.channel_wan_key(&wan, "aria"), Err(StoreError::SealedKeyUnopenable(_))),
            "a sealed legacy key that cannot open fails the call, never imports as 'no key'"
        );
        assert!(wan.agent_key_load("aria").unwrap().is_none(), "and no fresh WAN key is minted");
    }
}
