// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! One step of the sync layer on this machine's own store: everything an op needs (this install's identity, the computer's
//! lock, the chains read back from the store, the waiting joins and the keys), then the step. The transport's handlers, the
//! loop and the Vault's sharing all take their steps here, so the same read and the same write-back happen for each.

use super::chain_store;
use super::hlc::Clock;
use super::keys::StoreKeys;
use super::lock::{self, Lock, LEASE_MS};
use super::log;
use super::ops::{self, Ctx, Me, Proof, Trust};
use super::vault_keys::{self, VaultKeys};
use crate::backend::storage::store::Store;
use crate::backend::vault::seal;

/// Who this machine is in the layer: its install id and the keys that id is made from.
pub struct Identity<'a> {
    pub instance_id: &'a str,
    pub public_key: [u8; 32],
    pub private_key: [u8; 32],
}

/// What the transport proved about the caller, as the layer's join check needs it.
struct Proven(Trust);

impl Proof for Proven {
    fn auto_proven(&self, _machine: &str) -> bool {
        self.0.proves()
    }

    fn paired(&self, _machine: &str) -> bool {
        self.0 == Trust::Paired
    }
}

/// `f` over this machine's state: the store stays locked for as long as `f` runs and no longer, so `f` never waits on
/// another machine (that one may be asking this one for the same store). `proven` is whether the machine on the other side
/// is proven to be the person's own. Nothing is signed or written by an install that does not hold the computer's lock
/// (`Ctx::active` says which).
pub fn within<R>(store: &Store, me: &Identity, proven: impl Into<Trust>, now_ms: i64, f: impl FnOnce(&mut Ctx) -> R) -> Result<R, String> {
    // A Vault collection's key is kept sealed under the Vault key, which is only used if this run has read it.
    within_keyed(store, me, proven, now_ms, seal::cached(), f)
}

/// [`within`] with the Vault key the caller already holds (`None`: not read yet, and a Vault collection's key is not opened).
pub fn within_keyed<R>(store: &Store, me: &Identity, proven: impl Into<Trust>, now_ms: i64, vault_key: Option<seal::Key>, f: impl FnOnce(&mut Ctx) -> R) -> Result<R, String> {
    let conn = store.conn().lock().map_err(|_| "the store is busy".to_string())?;
    log::init(&conn).map_err(|e| e.to_string())?;
    if let Some(key) = &vault_key {
        if let Err(e) = vault_keys::clean_up_once(&conn, key) {
            tracing::debug!(error = %e, "sync: the keys of the shared Vaults were not sealed yet; tried again at the next step");
        }
    }
    let active = matches!(lock::acquire(&conn, me.instance_id, now_ms, LEASE_MS).map_err(|e| e.to_string())?, Lock::Held { .. });
    let mut chains = chain_store::load_all(&conn).map_err(|e| format!("a stored membership chain is not sound: {e:?}"))?;
    let mut clock = Clock::new(me.instance_id);
    let mut pending = chain_store::load_pending(&conn).map_err(|e| format!("the waiting joins are not readable: {e:?}"))?;
    let keystore = VaultKeys::new(&conn, vault_key);
    let keys = StoreKeys { store: &keystore, wan_public: me.public_key, wan_seed: me.private_key };
    let proof = Proven(proven.into());
    let answer = {
        let mut ctx = Ctx {
            conn: &conn,
            chains: &mut chains,
            clock: &mut clock,
            pending: &mut pending,
            me: Me { id: me.instance_id, private: &me.private_key },
            proof: &proof,
            keys: &keys,
            now_ms,
            chain_cap: ops::MAX_ENTRIES,
            active,
        };
        f(&mut ctx)
    };
    chain_store::save_pending(&conn, &pending).map_err(|e| e.to_string())?;
    Ok(answer)
}
