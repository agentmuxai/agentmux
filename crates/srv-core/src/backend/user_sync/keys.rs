// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! A collection's keys on a machine, and how they reach another member (SPEC_USER_DATA_SYNC_LAYER §3.1). A collection
//! has one key for each key epoch it has been in. A key is made on the machine that founds the collection or removes a
//! member, kept by a [`KeyStore`], and handed to another member sealed to that member's box key (the key its install
//! offers for sealing, derived from its WAN seed and signed into the membership chain), one sealed key for each epoch,
//! so a new member can open what was written before it joined. A key is never sent unsealed, and a machine that is not
//! a current member is given none.
//!
//! The Kanban's keys are kept in the shared store beside the board they protect ([`SqlKeys`]). A collection with
//! secrets of its own (a Vault) supplies a [`KeyStore`] that keeps its keys under its own protection.

use rusqlite::{params, Connection, OptionalExtension};
use zeroize::Zeroizing;

use agentmux_common::jekt_sign::{ed25519_sign_b64, ed25519_verify_b64, wan_key_fingerprint};

use super::members::{Kind, Subject};
use super::ops::KeyDelivery;
use super::seal::{self, KeyRing};
use crate::backend::jekt_seal::{self, Recipient};
use crate::backend::vault::seal::Key;

pub(crate) const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS db_sync_keys (
        collection TEXT NOT NULL,
        epoch      INTEGER NOT NULL,
        key        BLOB NOT NULL,
        PRIMARY KEY (collection, epoch)
    );
    -- The entry of the chain each key was kept for: the removal that starts its epoch.
    CREATE TABLE IF NOT EXISTS db_sync_key_entries (
        collection TEXT NOT NULL,
        epoch      INTEGER NOT NULL,
        entry      TEXT NOT NULL,
        PRIMARY KEY (collection, epoch)
    );";

/// Where a machine keeps the keys of the collections it is a member of.
pub trait KeyStore {
    fn get(&self, collection: &str, epoch: u32) -> Option<Key>;
    /// Keeps the key for an epoch. An epoch that already has a key keeps it: false if it could not be kept.
    fn put(&self, collection: &str, epoch: u32, key: &Key) -> bool;
    /// The epochs a key is held for, lowest first.
    fn epochs(&self, collection: &str) -> Vec<u32>;
    /// Forgets the key of an epoch.
    fn forget(&self, collection: &str, epoch: u32);
    /// The entry of the stored chain that starts `epoch`; empty for the founding epoch and for one the chain does not name.
    fn entry(&self, _collection: &str, _epoch: u32) -> String {
        String::new()
    }
    /// Whether the key kept for `epoch` is the one the stored chain names. Only such a key is sealed with, given to a
    /// member or counted as held; another one still opens what was sealed with it, and makes way for the right one.
    fn named(&self, _collection: &str, _epoch: u32) -> bool {
        true
    }
    /// The entry noted for the key kept at `epoch`; empty when none was.
    fn noted(&self, _collection: &str, _epoch: u32) -> String {
        String::new()
    }
    /// Notes the entry the key at `epoch` was kept for, in place of what `put` noted. False if it could not be noted.
    fn note(&self, _collection: &str, _epoch: u32, _entry: &str) -> bool {
        true
    }
}

/// The entry of the chain stored that starts `epoch`; empty for the founding epoch and for one the chain does not name.
pub fn entry_of(conn: &Connection, collection: &str, epoch: u32) -> String {
    let found = conn.query_row("SELECT entry FROM db_sync_epochs WHERE collection = ?1 AND epoch = ?2", params![collection, epoch], |r| r.get::<_, String>(0));
    found.optional().ok().flatten().unwrap_or_default()
}

/// [`KeyStore::named`] over the store. The founding epoch's key is always named, and so is one kept before entries were noted.
fn is_named(conn: &Connection, collection: &str, epoch: u32) -> bool {
    if epoch == 0 || epoch >= PARKED {
        return true;
    }
    let noted = conn.query_row("SELECT entry FROM db_sync_key_entries WHERE collection = ?1 AND epoch = ?2", params![collection, epoch], |r| r.get::<_, String>(0));
    noted.optional().ok().flatten().is_none_or(|entry| !entry.is_empty() && entry == entry_of(conn, collection, epoch))
}

/// Keeps `stored` as the key of `epoch`, noting the entry that starts the epoch now. A key there that the chain does not
/// name makes way; otherwise an epoch that has a key keeps it. False if it could not be kept.
pub(super) fn keep(conn: &Connection, collection: &str, epoch: u32, stored: &[u8]) -> bool {
    if !is_named(conn, collection, epoch) {
        SqlKeys(conn).forget(collection, epoch);
    }
    match conn.execute("INSERT OR IGNORE INTO db_sync_keys (collection, epoch, key) VALUES (?1, ?2, ?3)", params![collection, epoch, stored]) {
        Ok(0) => true,
        Ok(_) => conn
            .execute("INSERT OR REPLACE INTO db_sync_key_entries (collection, epoch, entry) VALUES (?1, ?2, ?3)", params![collection, epoch, entry_of(conn, collection, epoch)])
            .is_ok(),
        Err(_) => false,
    }
}

/// Keys kept in the shared store, for collections whose data is in that store anyway.
pub struct SqlKeys<'a>(pub &'a Connection);

impl KeyStore for SqlKeys<'_> {
    fn get(&self, collection: &str, epoch: u32) -> Option<Key> {
        let bytes: Option<Vec<u8>> =
            self.0.query_row("SELECT key FROM db_sync_keys WHERE collection = ?1 AND epoch = ?2", params![collection, epoch], |r| r.get(0)).optional().ok()?;
        let array: [u8; 32] = bytes?.try_into().ok()?;
        Some(Zeroizing::new(array))
    }

    fn put(&self, collection: &str, epoch: u32, key: &Key) -> bool {
        keep(self.0, collection, epoch, key.as_slice())
    }

    fn forget(&self, collection: &str, epoch: u32) {
        let _ = self.0.execute("DELETE FROM db_sync_keys WHERE collection = ?1 AND epoch = ?2", params![collection, epoch]);
        let _ = self.0.execute("DELETE FROM db_sync_key_entries WHERE collection = ?1 AND epoch = ?2", params![collection, epoch]);
    }

    fn entry(&self, collection: &str, epoch: u32) -> String {
        entry_of(self.0, collection, epoch)
    }

    fn named(&self, collection: &str, epoch: u32) -> bool {
        is_named(self.0, collection, epoch)
    }

    fn noted(&self, collection: &str, epoch: u32) -> String {
        let found = self.0.query_row("SELECT entry FROM db_sync_key_entries WHERE collection = ?1 AND epoch = ?2", params![collection, epoch], |r| r.get::<_, String>(0));
        found.optional().ok().flatten().unwrap_or_default()
    }

    fn note(&self, collection: &str, epoch: u32, entry: &str) -> bool {
        self.0.execute("INSERT OR REPLACE INTO db_sync_key_entries (collection, epoch, entry) VALUES (?1, ?2, ?3)", params![collection, epoch, entry]).is_ok()
    }

    fn epochs(&self, collection: &str) -> Vec<u32> {
        let Ok(mut stmt) = self.0.prepare("SELECT epoch FROM db_sync_keys WHERE collection = ?1 ORDER BY epoch") else { return Vec::new() };
        let rows = stmt.query_map(params![collection], |r| r.get::<_, u32>(0));
        rows.map(|rows| rows.filter_map(Result::ok).collect()).unwrap_or_default()
    }
}

/// The first of the places a key is moved to when its epoch's removal lost a fork: no epoch reaches it.
const PARKED: u32 = 1 << 31;

/// The keys a machine holds for a collection, one per epoch, to seal and open records with.
pub fn ring(store: &dyn KeyStore, collection: &str) -> KeyRing {
    let mut ring = KeyRing::new();
    for epoch in store.epochs(collection) {
        if let Some(key) = store.get(collection, epoch) {
            if epoch < PARKED && store.named(collection, epoch) {
                ring.insert(epoch, key);
            } else {
                ring.open_only(epoch & 0xFFFF, key);
            }
        }
    }
    ring
}

/// Makes and keeps the key for an epoch if there is none: false if it could not be made or kept.
pub fn mint(store: &dyn KeyStore, collection: &str, epoch: u32) -> bool {
    if store.get(collection, epoch).is_some() && store.named(collection, epoch) {
        return true;
    }
    seal::generate_key().is_some_and(|key| store.put(collection, epoch, &key))
}

fn unhex32(s: &str) -> Option<[u8; 32]> {
    super::members::unhex32(s)
}

fn place(epoch: u32, entry: &str) -> String {
    if entry.is_empty() {
        format!("epoch-{epoch}")
    } else {
        format!("epoch-{epoch}-{entry}")
    }
}

/// `key` sealed to a member's box key, for this collection, epoch and the removal `entry` that starts it only: it opens
/// nowhere else, so a machine whose chain starts that epoch with another removal does not take it.
pub fn seal_to(key: &Key, collection: &str, epoch: u32, entry: &str, to: &Subject) -> Option<String> {
    let box_key = unhex32(&to.box_key)?;
    // A sealed key names who it is for: a machine by its signing key, a recovery subject, which has none, by its box key.
    let named_by = match to.kind {
        Kind::Machine => to.public()?,
        Kind::Recovery => box_key,
    };
    let recipient = Recipient { key: box_key, key_fp: wan_key_fingerprint(&named_by), install: None };
    jekt_seal::wrap(key, &recipient, collection, &place(epoch, entry))
}

const DELIVERY_DOMAIN: &str = "agentmux-sync-key-delivery-v1";

/// What a member signs when it delivers a key: the collection, the epoch, the sealed key and the machine it is for, so a delivery
/// is neither another collection's or epoch's, nor altered, nor handed on to a machine it was not made for.
fn delivery_material(collection: &str, epoch: u32, sealed: &str, to: &str) -> String {
    [DELIVERY_DOMAIN, collection, &epoch.to_string(), sealed, to].join("\u{1f}")
}

/// The signature of the delivering member over one sealed key it hands to the machine `to`.
pub fn sign_delivery(private: &[u8; 32], collection: &str, epoch: u32, sealed: &str, to: &str) -> Option<String> {
    ed25519_sign_b64(private, &delivery_material(collection, epoch, sealed, to))
}

/// Whether `from` (a member as the chain lists it) signed this delivery of a sealed key to the machine `to`.
pub fn verify_delivery(from: &Subject, collection: &str, epoch: u32, sealed: &str, to: &str, sig: &str) -> bool {
    from.signing_key.as_deref().and_then(unhex32).is_some_and(|public| ed25519_verify_b64(&public, &delivery_material(collection, epoch, sealed, to), sig))
}

/// The key a sealed one holds, opened with this install's WAN seed; none if it was sealed to another key, for another
/// collection, epoch or removal, or altered.
pub fn open_sealed(sealed: &str, wan_public: &[u8; 32], wan_seed: &[u8; 32], collection: &str, epoch: u32, entry: &str) -> Option<Key> {
    jekt_seal::unwrap(sealed, wan_public, wan_seed, collection, &place(epoch, entry)).ok().map(Zeroizing::new)
}

/// [`open_sealed`] for a recovery subject, with the box secret it keeps.
pub fn open_recovery(sealed: &str, secret: [u8; 32], collection: &str, epoch: u32, entry: &str) -> Option<Key> {
    jekt_seal::unwrap_with_box_secret(sealed, secret, collection, &place(epoch, entry)).ok().map(Zeroizing::new)
}

/// This install's side of key delivery over a [`KeyStore`]: seals what it holds to a member, makes the key of a new
/// epoch, and opens keys another member sealed to it.
pub struct StoreKeys<'a> {
    pub store: &'a dyn KeyStore,
    pub wan_public: [u8; 32],
    pub wan_seed: [u8; 32],
}

impl KeyDelivery for StoreKeys<'_> {
    fn keys_for(&self, collection: &str, to: &Subject) -> Vec<(u32, String)> {
        let epochs = self.store.epochs(collection).into_iter().filter(|e| *e < PARKED && self.store.named(collection, *e));
        epochs.filter_map(|e| Some((e, seal_to(&self.store.get(collection, e)?, collection, e, &self.store.entry(collection, e), to)?))).collect()
    }

    fn mint(&self, collection: &str, epoch: u32) -> bool {
        mint(self.store, collection, epoch)
    }

    fn discard(&self, collection: &str, epoch: u32) {
        self.store.forget(collection, epoch);
    }

    fn held(&self, collection: &str) -> Vec<u32> {
        self.store.epochs(collection).into_iter().filter(|e| *e < PARKED && self.store.named(collection, *e)).collect()
    }

    fn ring(&self, collection: &str) -> KeyRing {
        ring(self.store, collection)
    }

    fn park(&self, collection: &str, epoch: u32) -> bool {
        let held = self.store.epochs(collection);
        if !held.contains(&epoch) {
            return true;
        }
        let Some(key) = self.store.get(collection, epoch) else { return false };
        let mut places = (0..0x7FFF_u32).map(|i| PARKED | (i << 16) | (epoch & 0xFFFF));
        let Some(place) = places.find(|p| !held.contains(p)) else { return false };
        let entry = self.store.noted(collection, epoch);
        if !self.store.put(collection, place, &key) || !self.store.note(collection, place, &entry) {
            return false;
        }
        self.store.forget(collection, epoch);
        true
    }

    fn noted(&self, collection: &str, epoch: u32) -> String {
        self.store.noted(collection, epoch)
    }

    fn unpark(&self, collection: &str) -> bool {
        for place in self.store.epochs(collection).into_iter().filter(|e| *e >= PARKED) {
            let epoch = place & 0xFFFF;
            let entry = self.store.noted(collection, place);
            // Only the very removal it was kept for takes it back: another one at the same epoch never does.
            if entry.is_empty() || entry != self.store.entry(collection, epoch) {
                continue;
            }
            let Some(key) = self.store.get(collection, place) else { return false };
            // The epoch's place may hold another removal's key, which `put` would drop: it is moved aside first, and goes back
            // when that removal does.
            if self.store.noted(collection, epoch) != entry && !self.park(collection, epoch) {
                return false;
            }
            if !self.store.put(collection, epoch, &key) {
                return false;
            }
            self.store.forget(collection, place);
        }
        true
    }

    fn drop_parked(&self, collection: &str, keep: &[String]) {
        for place in self.store.epochs(collection).into_iter().filter(|e| *e >= PARKED) {
            let entry = self.store.noted(collection, place);
            if entry.is_empty() || !keep.contains(&entry) {
                self.store.forget(collection, place);
            }
        }
    }

    fn take(&self, collection: &str, keys: &[(u32, String)]) -> usize {
        keys.iter()
            .filter(|(epoch, _)| *epoch < PARKED)
            .filter(|(epoch, sealed)| {
                let entry = self.store.entry(collection, *epoch);
                open_sealed(sealed, &self.wan_public, &self.wan_seed, collection, *epoch, &entry).is_some_and(|key| self.store.put(collection, *epoch, &key))
            })
            .count()
    }
}
