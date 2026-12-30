// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A record from another machine, taken into the Vault (docs/specs/SPEC_VAULT_SHARED_ACROSS_MACHINES_LAN_AND_CLOUD_2026_11_01.md
//! sections 6.2 to 6.5): the other half of [`super::sync_capture`], which writes this machine's changes into the log.
//!
//! [`Taker::receive`] hands a record to the sync layer with the Vault's adapter ([`super::sync_adapter`]), and when the layer
//! makes it, or keeps it as the other side of a conflict, puts the result in the store:
//! - A change that follows on from what this machine holds replaces the entry's value. The value it replaces is kept for 7 days
//!   as a version, like an edit made here.
//! - A change made apart from what this machine holds is a conflict, and a value is never merged: the later version is the
//!   entry's value on every machine, and the other is kept as a version that says "changed on <machine> at the same time"
//!   (`versions::KEPT_PREFIX`) and is not pruned. Only the tags are merged, as a union.
//! - A tombstone deletes the entry, its versions and its grants, unless the entry has moved to another Vault, or a rotation of it
//!   is waiting to be confirmed (then the delete is the kept side of a conflict, and the entry stays). An entry that still holds
//!   a value changed apart from the delete is archived instead, where nothing reads it and the person can restore it for 30 days.
//! - A change to an entry this machine deleted brings the entry back when it is the later of the two, under the id the record
//!   names, and the delete is kept as a version that holds no value.
//! - So does a change that arrived and had not been taken when the entry was deleted here: the delete was made without seeing
//!   it. The entry comes back with none of the grants or shares it had.
//!
//! A record names an entry by one of its link ids (`sync_links`), and never makes a second entry for an id that one entry
//! has. A new entry is made with the ids the record carries, the record's own first, in the same transaction as its row, so a
//! capture can never give a taken entry an id of its own in between.
//!
//! What the person keeps to themselves on this machine stays: the agents an entry is shared with and when it was last used are
//! not replaced (`EntryBody::into_row`). What arrives is checked first: a kind this machine does not know, or a secret part the
//! kind does not have, is not taken.
//!
//! Where a conflict keeps nothing in the store, the side that lost is in the log, sealed, until a sweep lets it go: when the
//! entry is not here to attach it to.
//! A pane that lists conflicts reads it from there; this module only says so ([`Effect::KeptInLog`]).
//!
//! Taking and capturing run one at a time on one worker: both read the store, then write it, and neither locks the other out.

use std::cell::RefCell;

use super::kinds;
use super::seal::{self, Key, Parts};
use super::sync_activity::{self, ActivityBody};
use super::sync_adapter::{merge_of, Kind, Rotations, VaultAdapter};
use super::sync_capture;
use super::sync_capture_kinds as noted;
use super::sync_links::{self, LinkOwners, Links};
use super::sync_merge::{Decision, Kept, Side as Chose};
use super::sync_record::{EntryBody, Profiles};
use super::sync_store::{apply_activity, links_of};
use super::sync_tags::{self, merge_tags};
use super::versions::{self, KEPT_PREFIX, PREVIOUS};
use crate::backend::storage::store::Store;
use crate::backend::storage::vault::VaultRow;
use crate::backend::storage::vault_sync::TakeWrite;
use crate::backend::storage::vault_versions::VaultVersionRow;
use crate::backend::user_sync::adapter::{Adapter, Merge};
use crate::backend::user_sync::aside;
use crate::backend::user_sync::hlc::Clock;
use crate::backend::user_sync::log::{self, Outcome, Pins};
use crate::backend::user_sync::record::{Header, Record};
use crate::backend::user_sync::seal::{self as user_seal, KeyRing};

/// What taking a record did to the store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    /// Nothing: the record was held, older than what is here, void, or about an entry this machine does not have (a delete
    /// of one it never had, or of one that moved to another Vault).
    None,
    /// The entry was made or its value replaced.
    Wrote { entry: String },
    /// The entry was deleted.
    Deleted { entry: String },
    /// An activity line another machine made was added to the lines shown with a Machine column.
    Line { machine: String, seq: i64 },
    /// A site grant another machine made was made here, for the entry.
    Granted { entry: String },
    /// A site grant another machine revoked was ended here, for the entry.
    Revoked { entry: String },
    /// The record was not taken into the store, and why (no value in it), and it is not going to be.
    Skipped(String),
    /// The record was not taken into the store yet, and why: a kind this version does not know, or an id another entry holds.
    /// The log holds it and does not send it again, so [`Taker::retake`] takes it again from the log.
    Deferred(String),
    /// The side of a conflict that lost has nowhere in the store to be kept: it stays in the log, sealed.
    KeptInLog(String),
}

/// What [`Taker::receive`] did: what the layer made of the record, what the store did, and the version a conflict kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Taken {
    pub outcome: Outcome,
    pub effect: Effect,
    /// Why a version was kept ("changed on <machine> at the same time"), for a conflict.
    pub kept: Option<String>,
}

/// Whether a rotation of the entry is waiting here, read before the log is locked (the store and the log are one connection).
struct Rotating(bool);

impl Rotations for Rotating {
    fn rotating(&self, _record: &str) -> bool {
        self.0
    }
}

/// The Vault's adapter, keeping its last answer: the layer is told `Merge`, the take needs what was kept and why.
struct Recording<'a> {
    inner: VaultAdapter<'a>,
    last: RefCell<Option<Decision>>,
}

impl Adapter for Recording<'_> {
    fn merge(&self, local: Option<&Header>, incoming: &Header) -> Merge {
        let decision = self.inner.decide(local, incoming);
        let merge = merge_of(&decision);
        *self.last.borrow_mut() = Some(decision);
        merge
    }
}

/// The ids the record's own entry may take: a retired one is allowed for `record`, which is a later change to the entry that
/// had it (see `Store::vault_take_write`). Every other id is as `Store` answers.
struct Reviving<'a> {
    store: &'a Store,
    record: &'a str,
}

impl LinkOwners for Reviving<'_> {
    fn owner_of(&self, id: &str) -> Option<String> {
        self.store.owner_of(id)
    }
    fn retired(&self, id: &str) -> bool {
        id != self.record && self.store.retired(id)
    }
}

/// The entry a record is about.
enum Found {
    None,
    One(String),
    /// The record's ids belong to two entries here.
    Two,
}

/// This machine's side of the sync layer for the Vault: its store, the Vault's keys, this machine's own key, and its profiles.
pub struct Taker<'a> {
    /// This machine's id in the layer (the origin of its own records): the machine a version of its own is "changed on".
    pub machine: &'a str,
    pub store: &'a Store,
    pub ring: &'a KeyRing,
    /// This machine's own key, which seals the values it keeps.
    pub key: &'a Key,
    pub profiles: &'a dyn Profiles,
}

/// The body of `rec`, opened with the Vault's key at the place its header names.
pub(super) fn open_body<T: serde::de::DeserializeOwned>(ring: &KeyRing, rec: &Record) -> Result<T, String> {
    let plain = user_seal::open(ring, &rec.header, &rec.body).map_err(|e| match e {
        user_seal::OpenError::NoKey => format!("no key for epoch {}", rec.header.epoch),
        e => format!("a record that does not open: {e:?}"),
    })?;
    serde_json::from_slice(&plain).map_err(|_| "a record whose body is not what its id says".to_string())
}

/// Why a body is not taken, if it is not: it would make an entry the Vault cannot show or use.
fn refused(body: &EntryBody) -> Option<String> {
    let Some(kind) = kinds::kind(&body.kind) else {
        return Some(format!("a kind this version does not know: {}", body.kind));
    };
    body.parts.keys().find(|p| !kind.parts.contains(&p.as_str())).map(|p| format!("a part the kind {} does not have: {p}", kind.name))
}

fn tags_of(row: &VaultRow) -> Vec<String> {
    serde_json::from_str(&row.tags).unwrap_or_default()
}

fn tags_json(tags: &[String]) -> String {
    serde_json::to_string(tags).unwrap_or_else(|_| "[]".to_string())
}

/// A version this machine keeps of what a take replaced.
fn version(entry_id: &str, created_at: i64, sealed: Vec<u8>, state: String, machine: &str, now_ms: i64) -> VaultVersionRow {
    VaultVersionRow { seq: 0, entry_id: entry_id.to_string(), entry_created_at: created_at, sealed, replaced_at: now_ms, replaced_by: machine.to_string(), how: "synced".to_string(), state }
}

impl Taker<'_> {
    /// Hands `rec` to the layer, and takes its result into the store. An error from the layer (a record that is refused, out of
    /// sequence or at another epoch) comes back as text and the log does not hold the record. An error from the store, or a
    /// record the store cannot take yet ([`Effect::Deferred`]), comes back after the log holds the record, which the layer does
    /// not hand over again: so it is noted, and [`Taker::retake`] takes it again from the log.
    pub fn receive(&self, rec: &Record, pins: &Pins, clock: &mut Clock, now_ms: i64) -> Result<Taken, String> {
        let h = &rec.header;
        // Everything that reads the store comes before the log is locked: the log is the store's own connection.
        let holder = match Kind::of(&h.record) {
            Kind::Entry => match self.find(&self.ids_of(rec))? {
                Found::One(id) => Some(id),
                _ => None,
            },
            _ => None,
        };
        let rotating = match &holder {
            Some(id) => self.rotation_waits(id)?,
            None => false,
        };
        let (outcome, decision) = {
            let conn = self.store.conn().lock().unwrap_or_else(|e| e.into_inner());
            let adapter = Recording { inner: VaultAdapter { conn: &conn, rotations: &Rotating(rotating) }, last: RefCell::new(None) };
            let outcome = log::apply_remote(&conn, rec, pins, clock, now_ms, &adapter).map_err(|e| format!("{e:?}"))?;
            (outcome, adapter.last.into_inner())
        };
        let none = |outcome| Taken { outcome, effect: Effect::None, kept: None };
        // The adapter is not asked about a record the layer already holds or voids.
        let Some(decision) = decision else { return Ok(none(outcome)) };
        // `kept` is why the other side of a conflict is kept, when this record won one: a retake keeps it the same way.
        let (kept, result) = match decision {
            Decision::KeptLocal => return Ok(none(outcome)),
            Decision::Applied => (None, self.current(rec, None, false, now_ms)),
            Decision::Conflict { current: Chose::Incoming, kept, .. } => {
                let label = kept.label();
                let result = self.current(rec, Some(&label), false, now_ms);
                (Some(label), result)
            }
            // This record lost, so it is not the record's current state and `retake` has nothing to do with it.
            Decision::Conflict { current: Chose::Local, kept, .. } => {
                let label = kept.label();
                return match self.keep_or_note(rec, &label, now_ms)? {
                    Ok(effect) => Ok(Taken { outcome, effect, kept: Some(label) }),
                    Err(e) => Err(format!("{e}: the log holds the record, and a later pass keeps it")),
                };
            }
        };
        // The log holds the record now. What the store could not take of it is noted, so a record that is never sent again is
        // still taken; what it took, or is not going to, is not.
        self.note_for_retake(h, matches!(&result, Err(_) | Ok(Effect::Deferred(_))), kept.as_deref())?;
        match result {
            Ok(effect) => Ok(Taken { outcome, effect, kept }),
            Err(e) => Err(format!("{e}: the log holds the record, and `retake` takes it again")),
        }
    }

    /// Keeps `rec`, the side of a conflict that lost, beside its entry. One that cannot be kept now is noted as such, and each
    /// pass tries it again until it can: a retake takes a record's current state, which the losing side is not.
    fn keep_or_note(&self, rec: &Record, label: &str, now_ms: i64) -> Result<Result<Effect, String>, String> {
        let h = &rec.header;
        let result = self.keep_incoming(rec, label, now_ms);
        match &result {
            Ok(_) => sync_capture::kept_now(self.store, &h.collection, &h.record)?,
            Err(_) => sync_capture::keep_later(self.store, h, label)?,
        }
        Ok(result)
    }

    /// The log holds the record now. What the store could not take of it (`again`) is noted, so a record that is never sent again
    /// is still taken; what it took, or is not going to, is not.
    fn note_for_retake(&self, h: &Header, again: bool, lost: Option<&str>) -> Result<(), String> {
        let (vault, record) = (&h.collection, &h.record);
        if again {
            sync_capture::retake_mark(self.store, vault, record, lost).map_err(|e| format!("the log holds the record, and it could not be noted for `retake`: {e}"))
        } else {
            // Clearing a mark that is not needed any more fails harmlessly: the record is taken again, and the take is the same.
            drop(sync_capture::retake_clear(self.store, vault, record));
            Ok(())
        }
    }

    /// Takes into the store the records a round brought into the log of `collection` (the Vault's adapter noted each as the layer
    /// applied it, with what it decided): in the order they arrived, each as `receive` takes a record. One that the store cannot
    /// take yet is noted for [`Taker::retake`]. Run it outside the layer's own step: the log is the store's connection.
    pub fn take_arrived(&self, collection: &str, now_ms: i64) -> Result<Vec<(String, Result<Effect, String>)>, String> {
        let mut out = Vec::new();
        for a in sync_capture::arrived_pending(self.store, collection)? {
            // One set aside since it arrived, its origin having signed a lower version after it, is not taken.
            let rec = {
                let conn = self.store.conn().lock().unwrap_or_else(|e| e.into_inner());
                let set_aside = aside::is_aside(&conn, collection, &a.origin, a.seq).map_err(|e| e.to_string())?;
                log::get(&conn, collection, &a.origin, a.seq).map_err(|e| e.to_string())?.filter(|_| !set_aside)
            };
            let Some(rec) = rec else {
                sync_capture::arrived_clear(self.store, collection, &a.origin, a.seq)?;
                continue;
            };
            // Why the record is to be kept beside the entry, if it is not to be the entry's value.
            let keep = match a.how.as_str() {
                "lost" => Some(a.kept.clone().unwrap_or_default()),
                _ if self.written_over_here(&rec)? => Some(Kept::SameTime { machine: rec.header.version.machine.clone() }.label()),
                _ => None,
            };
            let result = match &keep {
                Some(label) => self.keep_or_note(&rec, label, now_ms)?,
                None => {
                    let won = if a.how == "won" { a.kept.as_deref() } else { None };
                    let result = self.current(&rec, won, false, now_ms);
                    self.note_for_retake(&rec.header, matches!(&result, Err(_) | Ok(Effect::Deferred(_))), won)?;
                    result
                }
            };
            // A value that could not be kept stays here, noted, for the next pass.
            if keep.is_none() || result.is_ok() {
                sync_capture::arrived_clear(self.store, collection, &a.origin, a.seq)?;
            }
            out.push((rec.header.record.clone(), result));
        }
        Ok(out)
    }

    /// Whether this machine wrote a change of `rec`'s entry into the log after `rec` arrived and before the store took it:
    /// that change was made to a value that had never seen `rec`'s, so `rec` is the other side of a conflict, not the
    /// entry's value. The log alone says it follows on. A record of this machine's own that is itself waiting to be
    /// taken is not one written here: it came back from another machine (a restore from a backup).
    fn written_over_here(&self, rec: &Record) -> Result<bool, String> {
        let h = &rec.header;
        if self.store.vault_entry_of_link(&h.record).map_err(|e| e.to_string())?.is_none() {
            return Ok(false);
        }
        let current = log::current(&self.store.conn().lock().unwrap_or_else(|e| e.into_inner()), &h.collection, &h.record).map_err(|e| e.to_string())?;
        let Some(current) = current.filter(|c| c.header.version != h.version && c.header.version.machine == self.machine) else { return Ok(false) };
        let waiting = sync_capture::arrived_pending(self.store, &h.collection)?;
        Ok(!waiting.iter().any(|a| a.origin == current.header.origin && a.seq == current.header.seq))
    }

    /// Takes again the records of `vault` that the log holds and the store did not take (an error, a key not here yet, a kind
    /// this version does not know), from the log's current state of each, as a plain change that follows on: the side of a
    /// conflict that lost stays in the log. A record taken, or no longer in the log, is not noted any more; one that fails again
    /// stays, with the conflict it won (so does one that finds the entry changed here since it was read, which is never written over). Run it after a
    /// capture, at the start of a sync round, and after an upgrade: a change made here is in the log by then.
    pub fn retake(&self, vault: &str, now_ms: i64) -> Result<Vec<(String, Result<Effect, String>)>, String> {
        let mut out = Vec::new();
        for (record, lost) in sync_capture::retake_pending(self.store, vault)? {
            let current = log::current(&self.store.conn().lock().unwrap_or_else(|e| e.into_inner()), vault, &record).map_err(|e| e.to_string())?;
            let Some(rec) = current else {
                sync_capture::retake_clear(self.store, vault, &record)?;
                continue;
            };
            let effect = self.current(&rec, lost.as_deref(), true, now_ms);
            if matches!(effect, Err(_) | Ok(Effect::Deferred(_))) {
                sync_capture::retried(self.store, vault, &record)?;
            } else {
                sync_capture::retake_clear(self.store, vault, &record)?;
            }
            out.push((record, effect));
        }
        Ok(out)
    }

    /// The ids a record names its entry by: its own, then the ones its body says the entry has (a body that does not open, or
    /// a tombstone, names only its own).
    fn ids_of(&self, rec: &Record) -> Vec<String> {
        let mut ids = vec![rec.header.record.clone()];
        if !rec.header.tombstone {
            if let Ok(body) = open_body::<EntryBody>(self.ring, rec) {
                ids.extend(body.link_ids.iter().filter(|i| sync_links::is_link_id(i) && **i != rec.header.record).cloned());
            }
        }
        ids
    }

    /// The entry here that has any of `ids`. Ids that belong to two entries here are not an entry: they are told apart, and
    /// a record that names both is not taken (it would make one entry of two).
    fn find(&self, ids: &[String]) -> Result<Found, String> {
        let mut found: Vec<String> = Vec::new();
        for id in ids {
            if let Some(entry) = self.store.vault_entry_of_link(id).map_err(|e| e.to_string())? {
                if !found.contains(&entry) {
                    found.push(entry);
                }
            }
        }
        Ok(match found.len() {
            0 => Found::None,
            1 => Found::One(found.remove(0)),
            _ => Found::Two,
        })
    }

    /// Whether the entry has a rotation waiting to be confirmed (spec 6.3).
    fn rotation_waits(&self, entry_id: &str) -> Result<bool, String> {
        let Some(row) = self.store.vault_get_any(entry_id).map_err(|e| e.to_string())? else { return Ok(false) };
        Ok(self.store.vault_versions(&row.id, row.created_at).map_err(|e| e.to_string())?.iter().any(|v| v.state == versions::PENDING))
    }

    /// `rec` is now the record's current state: the entry takes its value, or is deleted. `lost` is the other side of a
    /// conflict, which this machine held, and which is kept.
    fn current(&self, rec: &Record, lost: Option<&str>, settled: bool, now_ms: i64) -> Result<Effect, String> {
        match Kind::of(&rec.header.record) {
            Kind::Activity => return self.line(rec),
            Kind::Grant => return self.grant(rec),
            Kind::Tag => return self.tag(rec),
            Kind::Entry => {}
        }
        if !sync_links::is_link_id(&rec.header.record) {
            return Ok(Effect::Skipped("a record whose id is not an entry's".to_string()));
        }
        if rec.header.tombstone {
            return self.delete(rec, lost, settled, now_ms);
        }
        let body: EntryBody = open_body(self.ring, rec)?;
        if let Some(why) = refused(&body) {
            return Ok(Effect::Deferred(why));
        }
        // One try: what was decided was decided against the entry as it was read. An entry changed here since is not written
        // over, and the decision is not run again against it: the change here is sent by the next capture, and `retake` takes
        // the record's state then.
        match self.write(rec, &body, lost, now_ms)? {
            Some(effect) => {
                // Grants that came before the entry did are made now.
                if let Effect::Wrote { entry } = &effect {
                    self.apply_waiting(entry, &rec.header.collection)?;
                }
                Ok(effect)
            }
            None => Err("the entry was changed here while its record was taken, so nothing was overwritten".to_string()),
        }
    }

    /// An entry that is in another Vault here, met by a record of this one. That Vault's own record of it says what this record is: live and
    /// later than it, the record is the entry's past (the source Vault's, taken after the destination's) and does not move it back; earlier, or
    /// ended, it is the entry's move into this Vault. A Vault that is not shared has no record of the entry at all, and nothing another
    /// machine writes moves an entry out of it; a shared one that has not told of the entry yet is waited for. `None` lets the move go on.
    fn moves_in(&self, old: &VaultRow, h: &Header) -> Result<Option<Effect>, String> {
        let store = self.store;
        let there_collection = super::sharing::collection_of(store, &old.vault_id);
        let own_record = sync_capture::identity_of(store, &old.id)?.map(|(_, record)| record);
        let conn = store.conn().lock().unwrap_or_else(|e| e.into_inner());
        if log::collection_epoch(&conn, &there_collection).map_err(|e| e.to_string())?.is_none() {
            return Ok(Some(Effect::Skipped("the entry is in a Vault here that is not shared: a record of another Vault does not move it".to_string())));
        }
        let mut there = log::current(&conn, &there_collection, &h.record).map_err(|e| e.to_string())?;
        if there.is_none() {
            if let Some(record) = own_record.filter(|r| *r != h.record) {
                there = log::current(&conn, &there_collection, &record).map_err(|e| e.to_string())?;
            }
        }
        Ok(match there {
            Some(t) if !t.header.tombstone && t.header.version > h.version => Some(Effect::None),
            Some(_) => None,
            None => Some(Effect::Deferred("the Vault the entry is in here has not told of it yet".to_string())),
        })
    }

    /// One entry is one record. An entry written here under another record than `h`'s has two, and the smaller id's is the one
    /// every machine follows. `Err` is what the take comes to when `h`'s is the larger: it is not taken, but the ids it names
    /// are learned, so a link made from it opens the entry. Otherwise the answer is this machine's own larger record, to be
    /// left for `h`'s, if it has one.
    fn followed(&self, h: &Header, old: &VaultRow, ids: &[String]) -> Result<Result<Option<(String, String)>, Effect>, String> {
        let store = self.store;
        let Some((vault, mine)) = sync_capture::identity_of(store, &old.id)?.filter(|(_, mine)| *mine != h.record) else { return Ok(Ok(None)) };
        if h.record < mine {
            return Ok(Ok(Some((vault, mine))));
        }
        let local = links_of(store, &old.id)?;
        let settled = sync_links::settle(store, &old.id, &local, ids);
        if settled != local {
            store.vault_links_set(&old.id, settled.primary.as_deref(), &settled.aliases).map_err(|e| e.to_string())?;
        }
        // A grant that came naming one of the ids just learned has its entry now.
        self.apply_waiting(&old.id, &h.collection)?;
        Ok(Err(Effect::Skipped("another record of an entry here: the one with the smaller id is followed".to_string())))
    }

    /// One try at writing `body` as the entry's value. `None` if the entry changed here between the read and the write.
    fn write(&self, rec: &Record, body: &EntryBody, lost: Option<&str>, now_ms: i64) -> Result<Option<Effect>, String> {
        let _writing = super::write_lock();
        let h = &rec.header;
        let store = self.store;
        // What an entry here names is the Vault's id on this machine, which is not always its collection's.
        let local_vault = super::sharing::vault_of(store, &h.collection);
        let mut ids = vec![h.record.clone()];
        ids.extend(body.link_ids.iter().filter(|i| **i != h.record).cloned());
        let existing = match self.find(&ids)? {
            Found::None => None,
            Found::One(id) => store.vault_get_any(&id).map_err(|e| e.to_string())?,
            Found::Two => return Ok(Some(Effect::Deferred("its ids belong to two entries here".to_string()))),
        };
        if let Some(stop) = existing.as_ref().filter(|r| r.vault_id != local_vault).map(|old| self.moves_in(old, h)).transpose()?.flatten() {
            return Ok(Some(stop));
        }
        let adopting = match &existing {
            Some(old) => match self.followed(h, old, &ids)? {
                Ok(adopting) => adopting,
                Err(stop) => return Ok(Some(stop)),
            },
            None => None,
        };
        let entry_id = existing.as_ref().map_or_else(|| uuid::Uuid::new_v4().to_string(), |r| r.id.clone());
        // The ids: the record's own, then the ones the sender says the entry has. A new entry takes the record's as its own.
        let local = if existing.is_some() { links_of(store, &entry_id)? } else { Links::default() };
        let links = sync_links::settle(&Reviving { store, record: &h.record }, &entry_id, &local, &ids);
        if existing.is_none() && links.primary.as_deref() != Some(h.record.as_str()) {
            return Ok(Some(Effect::Deferred("its id is held by another entry here".to_string())));
        }
        let sealed = seal::seal(self.key, &entry_id, &Parts(body.parts.clone()))?;
        let mut row = body.into_row(&entry_id, &local_vault, sealed, existing.as_ref(), self.profiles);
        let machine = h.version.machine.as_str();
        // This machine's own larger record is left for the smaller: if what the entry holds here is not what that record
        // says, this machine's value is kept beside it as a version of its own, as for a change made at the same time.
        let adopt_label = Kept::SameTime { machine: self.machine.to_string() }.label();
        // A delete made here that had not seen this record gives way to it: the entry comes back, and says it was deleted.
        let deleted_here = existing.is_none() && sync_capture::deleted_here(store, &h.collection, &h.record)?;
        let undone = Kept::Deleted { machine: self.machine.to_string() }.label();
        let lost = if deleted_here { Some(undone.as_str()) } else { lost };
        // So is a change made here that is in no log yet: the record was not made with it in view.
        let lost = match &existing {
            Some(old) if lost.is_none() && self.differs(old, &row, body) && (adopting.is_some() || self.unsent(old)?) => Some(adopt_label.as_str()),
            _ => lost,
        };
        let mut kept = Vec::new();
        match (&existing, lost) {
            // A conflict: the value this machine held is kept as it was, and so are its tags that ask the person more.
            (Some(old), Some(why)) => {
                kept.push(version(&old.id, old.created_at, old.sealed.clone(), format!("{KEPT_PREFIX}{why}"), machine, now_ms));
                row.tags = tags_json(&merge_tags(&body.tags, &tags_of(old)));
            }
            // A change that follows on: the value it replaces is kept for 7 days, if it differs.
            (Some(old), None) => {
                let same = seal::open(self.key, &old.id, &old.sealed).is_ok_and(|p| p.0 == body.parts);
                if !same {
                    kept.push(version(&old.id, old.created_at, old.sealed.clone(), PREVIOUS.to_string(), machine, now_ms));
                }
            }
            // The entry was deleted here, and this change is later than the delete: it comes back, and the delete is kept.
            (None, Some(why)) => kept.push(version(&entry_id, row.created_at, Vec::new(), format!("{KEPT_PREFIX}{why}"), machine, now_ms)),
            (None, None) => {}
        }
        // A tag a merge added here stays on through a change made without having seen it.
        if let Some(old) = &existing {
            let merged = noted::merged_tags(&store.conn().lock().unwrap_or_else(|e| e.into_inner()), &h.collection, &old.id)?;
            row.tags = tags_json(&merge_tags(&serde_json::from_str::<Vec<String>>(&row.tags).unwrap_or_default(), &merged));
        }
        let write = TakeWrite {
            row: &row,
            was: existing.as_ref(),
            primary: links.primary.as_deref(),
            aliases: &links.aliases,
            revive: existing.is_none().then_some(h.record.as_str()),
            kept: &kept,
        };
        if !store.vault_take_write(&write).map_err(|e| e.to_string())? {
            return Ok(None);
        }
        // An entry sync set aside comes back with a later value; one a person or an agent archived stays archived.
        super::tidy::bring_back(store, &entry_id)?;
        if deleted_here {
            sync_capture::forget_gone(store, &h.collection, &h.record)?;
        }
        // What was written is what is marked as seen, not what the store holds by now: a change made here after the write is
        // not in the log, and the next capture has to send it.
        sync_capture::mark_seen(store, &row, &h.record, self.key, self.profiles)?;
        self.note_tags(&h.collection, &row, &body.tags, &links.ids())?;
        // The record this machine wrote it under is ended by its next capture, so a machine that has only that one (a
        // new member) does not make a second entry of it.
        if let Some((vault, mine)) = adopting.filter(|(vault, _)| !vault.is_empty()) {
            sync_capture::end_record(store, &vault, &mine)?;
        }
        Ok(Some(Effect::Wrote { entry: entry_id }))
    }

    /// An activity line another machine made: added once, to the lines of other machines. A line names the machine that made
    /// it, and only that machine may make it; a line never changes, so a delete of one is not taken.
    fn line(&self, rec: &Record) -> Result<Effect, String> {
        let h = &rec.header;
        let Some((machine, seq)) = sync_activity::parse_record_id(&h.record) else { return Ok(Effect::Skipped("not an activity line".to_string())) };
        if h.tombstone {
            return Ok(Effect::Skipped("an activity line is never deleted".to_string()));
        }
        if machine != h.origin {
            return Ok(Effect::Skipped("an activity line named for another machine".to_string()));
        }
        let mut body: ActivityBody = open_body(self.ring, rec)?;
        // A line names its entry by its record; here the entry has an id of its own, if it is here.
        if let Some(entry) = self.store.vault_entry_of_link(&body.entry_id).map_err(|e| e.to_string())? {
            body.entry_id = entry;
        }
        Ok(match apply_activity(self.store, machine, seq, &body)? {
            Decision::Applied => Effect::Line { machine: machine.to_string(), seq },
            _ => Effect::None,
        })
    }

    /// `rec`, a tombstone, is now the record's current state. A conflict's other side is the entry's last value, which the
    /// delete takes with it: it stays in the log.
    ///
    /// A tombstone in a Vault is also what a move to another Vault leaves behind, and the two Vaults' records come separately,
    /// in either order. An entry that moved is not deleted by its old Vault's tombstone: not when the new Vault's record is
    /// already in the log, and not on first sight either, when it may still come in this round. The delete waits one round
    /// (`settled` is false then, true when [`Taker::retake`] takes it again), and by then the new Vault's record has moved the
    /// entry, which keeps its grants, versions and ids; if it has not, the entry is deleted.
    fn delete(&self, rec: &Record, lost: Option<&str>, settled: bool, now_ms: i64) -> Result<Effect, String> {
        let h = &rec.header;
        let Some(id) = self.store.vault_entry_of_link(&h.record).map_err(|e| e.to_string())? else { return Ok(Effect::None) };
        let Some(row) = self.store.vault_get_any(&id).map_err(|e| e.to_string())? else { return Ok(Effect::None) };
        // An entry that moved to another Vault is not deleted by its old Vault's tombstone.
        if row.vault_id != super::sharing::vault_of(self.store, &h.collection) {
            return Ok(Effect::None);
        }
        // Nor by the end of a record it is no longer written under (it follows another's, see `write`).
        if sync_capture::identity_of(self.store, &id)?.is_some_and(|(_, mine)| mine != h.record) {
            return Ok(Effect::None);
        }
        let moved = log::live_elsewhere(&self.store.conn().lock().unwrap_or_else(|e| e.into_inner()), &h.collection, &h.record).map_err(|e| e.to_string())?;
        if moved {
            return Ok(Effect::None);
        }
        // An entry an earlier delete set aside has nothing left for this one to end.
        if super::tidy::is_set_aside(self.store, &id)? {
            return Ok(Effect::None);
        }
        // A change made here that is in no log yet: the delete was made without it, and a removal never beats a later
        // edit. The next capture writes the entry again.
        if self.unsent(&row)? {
            return Ok(Effect::KeptInLog(format!("deleted on {} while it was changed here", h.version.machine)));
        }
        // A rotation may have started since the tombstone came (a rotation holds a pending value beside the entry, and is not a
        // change to it): the delete does not take the pending value with it, and is kept beside the entry, as a delete that
        // came while the entry was being rotated is.
        if self.rotation_waits(&id)? {
            return self.keep_incoming(rec, &format!("deleted on {} while this was being rotated", h.version.machine), now_ms);
        }
        if !settled {
            return Ok(Effect::Deferred("deleted in this Vault: it waits one round, in case the entry moved to another Vault whose record has not come yet".to_string()));
        }
        // A value changed apart from the delete, or one that is only here, is not destroyed with the entry: the entry is set
        // aside instead, where nothing reads it and the person can restore it. The log lets the other side of a conflict go,
        // so here is where it lasts.
        if lost.is_some() || super::versions::holds_value_only_here(self.store, &row)? {
            super::tidy::set_aside(self.store, &row, &format!("deleted on {}; a value only this computer has is still in it", h.version.machine))?;
        } else {
            self.store.vault_delete(&id).map_err(|e| e.to_string())?;
        }
        sync_capture::forget(self.store, &id)?;
        Ok(Effect::Deleted { entry: id })
    }

    fn unsent(&self, row: &VaultRow) -> Result<bool, String> {
        sync_capture::changed_since_seen(self.store, row, self.key, self.profiles)
    }

    /// Whether `old`, the entry as it is stored, differs from `new`, the row `body` makes of it.
    fn differs(&self, old: &VaultRow, new: &VaultRow, body: &EntryBody) -> bool {
        let same_parts = seal::open(self.key, &old.id, &old.sealed).is_ok_and(|p| p.0 == body.parts);
        old.kind != new.kind || old.label != new.label || old.fields != new.fields || old.tags != new.tags || !same_parts
    }

    /// `rec` lost a conflict: this machine's value stays, and `rec` is kept beside it as a version, with its tags.
    fn keep_incoming(&self, rec: &Record, label: &str, now_ms: i64) -> Result<Effect, String> {
        let _writing = super::write_lock();
        let h = &rec.header;
        let label = label.to_string();
        let Some(id) = self.store.vault_entry_of_link(&h.record).map_err(|e| e.to_string())? else { return Ok(Effect::KeptInLog(label)) };
        let machine = h.version.machine.as_str();
        let state = format!("{KEPT_PREFIX}{label}");
        // A delete that lost holds no value; a value that lost is sealed under this machine's key, like the entry's own.
        let (sealed, theirs) = if h.tombstone {
            (Vec::new(), None)
        } else {
            let body: EntryBody = open_body(self.ring, rec)?;
            if let Some(why) = refused(&body) {
                return Ok(Effect::Skipped(why));
            }
            (seal::seal(self.key, &id, &Parts(body.parts.clone()))?, Some(body.tags.clone()))
        };
        // One try, as in `current`: an entry changed here since it was read is not written over.
        let Some(row) = self.store.vault_get_any(&id).map_err(|e| e.to_string())? else { return Ok(Effect::KeptInLog(label)) };
        let mut next = row.clone();
        if let Some(theirs) = &theirs {
            next.tags = tags_json(&merge_tags(&tags_of(&row), theirs));
        }
        let links = links_of(self.store, &id)?;
        let kept = [version(&id, row.created_at, sealed, state, machine, now_ms)];
        let write = TakeWrite { row: &next, was: Some(&row), primary: links.primary.as_deref(), aliases: &links.aliases, revive: None, kept: &kept };
        // Asked before the write: a change made here that is in no log yet stays unseen, so the next capture sends it.
        let unsent = self.unsent(&row)?;
        if !self.store.vault_take_write(&write).map_err(|e| e.to_string())? {
            return Err("the entry was changed here while its record was taken, so nothing was overwritten".to_string());
        }
        if !unsent {
            sync_capture::mark_seen(self.store, &next, &h.record, self.key, self.profiles)?;
        }
        // A machine that took this record before the one that won added nothing from it, so what was added here is sent.
        self.note_tags(&h.collection, &next, &tags_of(&row), &links.ids())?;
        Ok(Effect::Wrote { entry: id })
    }

    /// Notes the tags of `row` that a merge brought: those `from` lacks are still to be sent, and one the log already
    /// carries is noted as sent, so that the person taking it off here ends its record.
    fn note_tags(&self, vault: &str, row: &VaultRow, from: &[String], links: &[String]) -> Result<(), String> {
        let tags = tags_of(row);
        let conn = self.store.conn().lock().unwrap_or_else(|e| e.into_inner());
        for tag in tags.iter().filter(|t| sync_tags::may_merge(t)) {
            let carried = links.iter().any(|id| matches!(log::current(&conn, vault, &sync_tags::record_id(id, tag)), Ok(Some(c)) if !c.header.tombstone));
            if carried || !from.contains(tag) {
                noted::note_merged_tag(&conn, vault, &row.id, tag, carried)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "sync_take_tests.rs"]
mod tests;
