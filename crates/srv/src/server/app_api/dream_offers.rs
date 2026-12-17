// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Where an offer ends when the operation that carries it out is applied or undone (docs/specs/SPEC_POLLINATION_BETWEEN_AGENTS_AND_RETIRING_LOST_ONES_2026_12_14.md
//! §5.1, §6.5, step P1). A receiver's keep is an `add` and its merge a `rewrite` (the pass tied each to its offer when it
//! recorded them): applying it moves the offer to `accepted` or `merged` and records the receipt, the note and the hash of its
//! text; undoing it moves the offer to `undone`.
//!
//! It runs after the memory has changed and never fails an apply or an undo: a dream that is not about an offer finds none, and
//! an offer that is no longer where it was (decided another way, expired) is left alone.

use super::dream_run::Settings;
use super::AppState;
use crate::backend::memory::dream_proposal::MemoryFile;
use crate::backend::memory::pollination_give::{targets_for, Target};
use crate::backend::memory::pollination_match::{Kind, Receiver};
use crate::backend::storage::agent_retirements::state as retire_state;
use crate::backend::storage::AgentDefinition;
use crate::backend::memory::pollination_receive::Offered;
use crate::backend::storage::agent_native_memory_versions::content_hash;
use crate::backend::storage::dreams::{memory_kind, op, Dream, DreamOp};
use crate::backend::storage::pollination_offers::{kind, state, Offer, Outcome, RECEIVER_PASS_LIMIT};

/// An open offer made to an agent, with the name of the agent that made it.
pub(super) struct Received {
    offer: Offer,
    source_name: String,
}

impl Received {
    /// The offer as the pass carries it.
    pub(super) fn as_offered(&self) -> Offered<'_> {
        Offered {
            id: &self.offer.id,
            source_name: &self.source_name,
            source_note: &self.offer.source_note,
            kind: if self.offer.kind == kind::POINTER { Kind::Pointer } else { Kind::Fact },
            text: &self.offer.text,
            why: &self.offer.reason,
        }
    }
}

/// The open offers a personal memory's pass is given, oldest first and no more than a pass may decide. None when Pollination is
/// off, for a lessons pass (it reads conversations, not notes) and for Global Memory.
pub(super) fn open_for(state_: &AppState, settings: &Settings, dream: &Dream, lessons: bool, now_ms: i64) -> Vec<Received> {
    if !settings.pollination || lessons || dream.memory_kind != memory_kind::PERSONAL || dream.agent_id.is_empty() {
        return Vec::new();
    }
    let offers = match state_.id_store.offers_open_for(&dream.agent_id, now_ms, RECEIVER_PASS_LIMIT) {
        Ok(offers) => offers,
        Err(e) => {
            tracing::debug!(agent = %dream.agent_id, "pollination: the open offers could not be read: {e}");
            return Vec::new();
        }
    };
    offers
        .into_iter()
        .map(|offer| {
            let named = state_.mstore.agent_def_get(&offer.source_agent).ok().flatten().map(|d| d.name).filter(|n| !n.trim().is_empty());
            Received { source_name: named.unwrap_or_else(|| offer.source_agent.clone()), offer }
        })
        .collect()
}

/// An agent as matching sees it: its seat's area and qualifier, and its name.
fn receiver_of(def: &AgentDefinition) -> Receiver {
    let seat = def.seat.clone().unwrap_or_default();
    Receiver { id: def.id.clone(), name: def.name.clone(), area: seat.area.unwrap_or_default(), qualifier: seat.qualifier.unwrap_or_default() }
}

/// The notes of a personal memory's pass that may be offered, each with the agents whose seat area it matches (Pollination spec
/// §3). None when Pollination is off, for a lessons pass and for Global Memory, and none when the agent has no area of its own: an
/// agent with no area neither sends nor receives. A retired agent is never a receiver.
pub(super) fn targets(state_: &AppState, settings: &Settings, dream: &Dream, lessons: bool, files: &[MemoryFile]) -> Vec<Target> {
    if !settings.pollination || lessons || dream.memory_kind != memory_kind::PERSONAL || dream.agent_id.is_empty() {
        return Vec::new();
    }
    let Ok(defs) = state_.mstore.agent_def_list() else { return Vec::new() };
    let Some(source) = defs.iter().find(|d| d.id == dream.agent_id).map(receiver_of).filter(|s| !s.area.trim().is_empty()) else {
        return Vec::new();
    };
    let retired = |id: &str| matches!(state_.id_store.retirement_latest(id), Ok(Some(r)) if r.state == retire_state::RETIRED);
    let receivers: Vec<Receiver> = defs.iter().filter(|d| !retired(&d.id)).map(receiver_of).collect();
    targets_for(files, &source, &receivers)
}

/// Today's date, as srv writes it on a note it keeps from an offer.
pub(super) fn today(now_ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(now_ms).map(|t| t.format("%Y-%m-%d").to_string()).unwrap_or_default()
}

/// The operations of a dream were applied: the offers they carry out are accepted or merged.
pub(super) fn applied(state_: &AppState, dream_id: &str, ops: &[DreamOp], now_ms: i64) {
    for o in ops {
        let Ok(Some(offer)) = state_.id_store.offer_of_op(dream_id, &o.id) else { continue };
        let to = if o.op == op::ADD { state::ACCEPTED } else { state::MERGED };
        let receipt = format!("{}:{}", o.filename, content_hash(&o.new_text));
        let outcome = Outcome { receiver_dream_id: dream_id, receiver_op_id: &o.id, receipt: &receipt, ..Default::default() };
        if let Err(e) = state_.id_store.offer_move(&offer.id, to, &outcome, now_ms) {
            tracing::debug!(offer = %offer.id, "pollination: the offer was not marked {to}: {e}");
        }
    }
}

/// The operations of a dream were undone: the offers they carried out are undone too.
pub(super) fn undone(state_: &AppState, dream_id: &str, ops: &[DreamOp], now_ms: i64) {
    for o in ops {
        let Ok(Some(offer)) = state_.id_store.offer_of_op(dream_id, &o.id) else { continue };
        if let Err(e) = state_.id_store.offer_move(&offer.id, state::UNDONE, &Outcome::default(), now_ms) {
            tracing::debug!(offer = %offer.id, "pollination: the offer was not marked undone: {e}");
        }
    }
}
