// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The Vault's merge rule as the sync layer's adapter (`user_sync::adapter`): the layer hands over the record's current
//! header and the incoming one, and this answers `Applied`, `KeptLocal` or `Conflict { current }` by the rules of
//! [`super::sync_merge`]. It sees headers only, never a body: which side is current is decided by versions, what a
//! change replaced (`Header::base`, signed by the origin and sealed into the body) and whether the entry is being rotated
//! here. The tags of a conflicted entry, a union of both sides, are put together afterwards from the two bodies.
//!
//! The record's other versions are read from the layer's own log, so a late record that this machine already has an
//! ancestor of is not taken for a change made apart.

use rusqlite::{params, Connection};

use super::sync_activity;
use super::sync_grant;
use super::sync_merge::{self, Change, Decision, Held, Kept, Side as Chose};
use super::sync_seal::Version;
use super::sync_tags;
use super::versions::PENDING;
use crate::backend::user_sync::adapter::{Adapter, AdapterSource, Merge, Side};
use crate::backend::user_sync::record::Header;

/// Whether an entry is being rotated on this machine: a new value is waiting to be confirmed, and no sync may overwrite
/// it (spec 6.3). The Vault's store answers this; the layer does not know.
pub trait Rotations {
    fn rotating(&self, record: &str) -> bool;
}

/// The Vault's rotations as the store holds them, read over the layer's own connection (the log is the store's connection, so
/// a step that holds it cannot ask the store again): an entry is rotating while one of its versions waits to be confirmed.
/// A record names its entry by a link id. A read that fails counts as rotating, so nothing is written over an entry whose
/// state is not known.
pub struct SqlRotations<'a>(pub &'a Connection);

impl Rotations for SqlRotations<'_> {
    fn rotating(&self, record: &str) -> bool {
        self.0
            .query_row(
                "SELECT EXISTS (SELECT 1 FROM db_vault_versions WHERE state = ?2 AND entry_id IN                  (SELECT entry_id FROM db_vault_link_ids WHERE link_id = ?1 UNION SELECT entry_id FROM db_vault_link_aliases WHERE link_id = ?1))",
                params![record, PENDING],
                |r| r.get(0),
            )
            .unwrap_or(true)
    }
}

/// What a record of a Vault's collection is, by its id. One collection holds all three, and each has its own rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// An entry (and anything whose id is not one of the other two): keep-both on a change made apart.
    Entry,
    /// An activity line, `a.<machine>.<seq>` (`sync_activity`): never changes, so never conflicts.
    Activity,
    /// A site grant, `g-<hex>` (`sync_grant`): the later version, a grant or its revoking, is the one to follow.
    Grant,
    /// A tag a merge added, `t-<hex>` (`sync_tags`): the later version, the tag or its taking off, is the one to follow.
    Tag,
}

impl Kind {
    pub fn of(record: &str) -> Kind {
        if sync_activity::parse_record_id(record).is_some() {
            Kind::Activity
        } else if sync_grant::is_record_id(record) {
            Kind::Grant
        } else if sync_tags::is_record_id(record) {
            Kind::Tag
        } else {
            Kind::Entry
        }
    }
}

/// The Vault's adapter, over the layer's log (`conn`) and the Vault's rotations.
pub struct VaultAdapter<'a> {
    pub conn: &'a Connection,
    pub rotations: &'a dyn Rotations,
}

/// Where a round gets the Vault's adapter: built over the connection of the step that needs it, with the rotations read
/// from the same connection. This is what the loop and the `sync.push` handler use for a collection of the Vault's kind.
pub struct VaultSource;

impl AdapterSource for VaultSource {
    fn with(&self, conn: &Connection, f: &mut dyn FnMut(&dyn Adapter)) {
        f(&Noting(VaultAdapter { conn, rotations: &SqlRotations(conn) }))
    }
}

/// The Vault's adapter in a round: what it decides about a record that is applied is noted, in the same step, for the store to
/// take ([`super::sync_take::Taker::take_arrived`]), because the layer is told only `Merge` and a record it holds is never
/// sent again.
struct Noting<'a>(VaultAdapter<'a>);

impl Adapter for Noting<'_> {
    fn merge(&self, local: Option<&Header>, incoming: &Header) -> Merge {
        let decision = self.0.decide(local, incoming);
        super::sync_capture::arrived_mark(self.0.conn, incoming, &decision);
        merge_of(&decision)
    }

    fn replay(&self, local: Option<&Header>, incoming: &Header) -> Merge {
        self.0.merge(local, incoming)
    }

    fn settled(&self, passed: Option<&Header>, state: &Header) {
        let decision = match passed {
            Some(passed) => Decision::Conflict { current: Chose::Incoming, kept: kept_of(passed, state), tags: Vec::new() },
            None => Decision::Applied,
        };
        super::sync_capture::arrived_mark(self.0.conn, state, &decision);
    }

    // Lines, grants and tags keep no losing side.
    fn lost(&self, state: &Header, lost: &Header) {
        if Kind::of(&lost.record) == Kind::Entry {
            let decision = Decision::Conflict { current: Chose::Local, kept: kept_of(lost, state), tags: Vec::new() };
            super::sync_capture::arrived_mark(self.0.conn, lost, &decision);
        }
    }

    // An entry that is here, which its person can keep or delete. Lines and site grants go with their entry.
    fn asks_about(&self, record: &str) -> bool {
        super::sharing_review::is_entry_here(self.0.conn, record)
    }
}

/// How the side `other`, made apart from the current `stands`, is named where it is kept.
fn kept_of(other: &Header, stands: &Header) -> Kept {
    let machine = other.version.machine.clone();
    if other.tombstone {
        Kept::Deleted { machine }
    } else if stands.tombstone {
        Kept::ChangedWhileDeleted { machine }
    } else {
        Kept::SameTime { machine }
    }
}

/// Every version of `record` this machine knows, from any origin: the ones its log holds, and the ones those say they
/// replaced (the signed `base` of each). A version only known as a base has not arrived yet, but it is known to be
/// superseded, so it is not taken for a change made apart when it does. The record being decided, `(origin, seq)`, is
/// not counted: the layer has already written it into the log. Nor is one the layer set aside as dated by a wrong clock.
fn versions_held(conn: &Connection, incoming: &Header) -> rusqlite::Result<Vec<Version>> {
    let mut stmt = conn.prepare(
        "WITH held AS (SELECT * FROM db_sync_log l WHERE collection = ?1 AND record = ?2 AND NOT (origin = ?3 AND seq = ?4) \
         AND NOT EXISTS (SELECT 1 FROM db_sync_aside a WHERE a.collection = l.collection AND a.origin = l.origin AND a.seq = l.seq)) \
         SELECT wall_ms, counter, machine FROM held UNION SELECT base_wall, base_counter, base_machine FROM held WHERE base_wall IS NOT NULL",
    )?;
    let rows = stmt.query_map(params![incoming.collection, incoming.record, incoming.origin, incoming.seq as i64], |r| {
        Ok(Version { wall_ms: r.get(0)?, counter: r.get(1)?, machine: r.get(2)? })
    })?;
    rows.collect()
}

impl VaultAdapter<'_> {
    /// The whole answer for `incoming`, with what is kept and why (the layer is told only `Merge`; taking the record into
    /// the store needs the rest, see `sync_take`).
    pub fn decide(&self, local: Option<&Header>, incoming: &Header) -> Decision {
        match Kind::of(&incoming.record) {
            Kind::Activity => return sync_activity::merge(local.is_some()),
            Kind::Grant | Kind::Tag => {
                let had = versions_held(self.conn, incoming).unwrap_or_default();
                return sync_grant::merge(local.map(|l| &l.version), &had, &incoming.version);
            }
            Kind::Entry => {}
        }
        let held = local.map(|l| {
            // The current version first, then the others it had. If the log can't be read, only the current one is known,
            // which can only turn a late ancestor into a kept version, never lose a change.
            let mut versions = vec![l.version.clone()];
            for v in versions_held(self.conn, incoming).unwrap_or_default() {
                if !versions.contains(&v) {
                    versions.push(v);
                }
            }
            let deleted_base = if l.tombstone { l.base.clone() } else { None };
            Held { versions, deleted: l.tombstone, deleted_base, pending_rotation: self.rotations.rotating(&l.record), tags: Vec::new() }
        });
        let change = Change { version: incoming.version.clone(), base: incoming.base.clone(), tags: (!incoming.tombstone).then(Vec::new) };
        sync_merge::merge(held.as_ref(), &change)
    }
}

/// What the layer is told of a [`Decision`].
pub fn merge_of(decision: &Decision) -> Merge {
    match decision {
        Decision::Applied => Merge::Applied,
        Decision::KeptLocal => Merge::KeptLocal,
        Decision::Conflict { current, .. } => Merge::Conflict { current: if *current == Chose::Local { Side::Local } else { Side::Incoming } },
    }
}

impl Adapter for VaultAdapter<'_> {
    fn merge(&self, local: Option<&Header>, incoming: &Header) -> Merge {
        merge_of(&self.decide(local, incoming))
    }
}

#[cfg(test)]
#[path = "sync_adapter_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "sync_source_tests.rs"]
mod source_tests;
