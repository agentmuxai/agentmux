// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! What a kind of collection says about merging (SPEC_USER_DATA_SYNC_LAYER §3.3): the layer calls its adapter
//! with the record's current header and the incoming one, and the adapter answers. The layer never decides what a
//! conflict means.

use rusqlite::Connection;

use super::record::Header;

/// An adapter's answer for an incoming record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Merge {
    /// Take the incoming record as the record's current state.
    Applied,
    /// Keep what is here.
    KeptLocal,
    /// Neither wins: both rows stay in the log for the person (a Vault's secrets), and the record's current state
    /// is the side the adapter names, so every machine shows the same one as current.
    Conflict { current: Side },
}

/// Which side of a conflict is the record's current state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Local,
    Incoming,
}

/// One kind of collection's merge rule.
pub trait Adapter {
    fn merge(&self, local: Option<&Header>, incoming: &Header) -> Merge;

    /// [`Adapter::merge`] as `log::recheck` replays a record's versions, most of them taken in long ago: the same answer, and
    /// nothing is told to anyone. What the replay comes to is told once, by [`Adapter::settled`].
    fn replay(&self, local: Option<&Header>, incoming: &Header) -> Merge {
        self.merge(local, incoming)
    }

    /// A recheck made `state` its record's current state, which it was not. `passed` is what was current before, when
    /// `state` was made apart from it and not on top of it: it is the losing side.
    fn settled(&self, _passed: Option<&Header>, _state: &Header) {}

    /// A recheck counted `lost`, which no adapter has been shown, and it does not stand: nothing was made on top of it
    /// and `state` is current. What the kind keeps of a losing side, it keeps now.
    fn lost(&self, _state: &Header, _lost: &Header) {}

    /// Whether a person can be asked to keep or delete `record` (`away`): it is something they see here, such as a Vault's
    /// entry. Not unless a kind says so.
    fn asks_about(&self, _record: &str) -> bool {
        false
    }
}

/// Where a round gets the adapter of the collection it syncs. A Vault's adapter reads the layer's own log, which is the
/// connection a step of the round is lent, so it cannot be built before the step: the round asks its source for the adapter
/// over the connection each step holds. An adapter that needs nothing of the store is its own source.
pub trait AdapterSource {
    /// Calls `f` once with the adapter, built over `conn`.
    fn with(&self, conn: &Connection, f: &mut dyn FnMut(&dyn Adapter));
}

impl<A: Adapter> AdapterSource for A {
    fn with(&self, _conn: &Connection, f: &mut dyn FnMut(&dyn Adapter)) {
        f(self)
    }
}

impl dyn AdapterSource + '_ {
    /// `f` with the adapter over `conn`, and what it returns.
    pub fn using<R>(&self, conn: &Connection, f: impl FnOnce(&dyn Adapter) -> R) -> R {
        let mut f = Some(f);
        let mut out = None;
        self.with(conn, &mut |adapter| {
            if let Some(f) = f.take() {
                out = Some(f(adapter));
            }
        });
        out.expect("an adapter source calls its callback once")
    }
}

/// The newest version wins, for a record whose whole content is one value.
pub struct NewestWins;

impl Adapter for NewestWins {
    fn merge(&self, local: Option<&Header>, incoming: &Header) -> Merge {
        match local {
            Some(l) if l.version >= incoming.version => Merge::KeptLocal,
            _ => Merge::Applied,
        }
    }
}
