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
use super::dream_exec::Ran;
use super::{AppState, SelfOwner};
use crate::backend::memory::dream_proposal::MemoryFile;
use crate::backend::memory::pollination_give::{targets_for, Target};
use crate::backend::memory::pollination_hold::{held_note, Held};
use crate::backend::memory::pollination_match::{Kind, Receiver};
use crate::backend::memory::pollination_pointer::{refreshed, Wanted};
use crate::backend::memory::pollination_receive::{holds, HandOver, Offered};
use crate::backend::storage::agent_native_memory_versions::content_hash;
use crate::backend::storage::agent_retirements::state as retire_state;
use crate::backend::storage::dreams::{memory_kind, op, state as dstate, Dream, DreamOp};
use crate::backend::storage::pollination_offers::{intent, kind, state, Offer, Outcome, RECEIVER_PASS_LIMIT};
use crate::backend::storage::AgentDefinition;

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

/// The receiver's note a kept or merged offer ended up in, as it is now; none when it is gone or cannot be read.
fn receiver_note(state_: &AppState, o: &Offer) -> Option<String> {
    let (file, _hash) = o.receipt.rsplit_once(':')?;
    if file.contains(['/', '\\']) || !file.ends_with(".md") {
        return None;
    }
    let dir = SelfOwner::Uid(&o.receiver_agent).dir_for_write(&state_.mstore).ok()?;
    std::fs::read_to_string(dir.join(file)).ok()
}

/// The offers of a personal memory's pass made for hand over that still count (open, kept or merged), grouped by the note they
/// offered, each with what its receiver's note holds now.
struct Group {
    file: String,
    offers: Vec<(Offer, Option<String>)>,
}

/// `Err` when the offers cannot be read.
fn hand_overs(state_: &AppState, dream: &Dream, files: &[MemoryFile]) -> Result<Vec<Group>, String> {
    let offers = state_.id_store.offers_of_source(&dream.agent_id, 0).map_err(|e| e.to_string())?;
    let counts = |o: &&Offer| {
        o.intent == intent::HAND_OVER
            && o.kind == kind::FACT
            && matches!(o.state.as_str(), state::OFFERED | state::ACCEPTED | state::MERGED)
            && files.iter().any(|f| f.name == o.source_note)
    };
    let mut by_note: std::collections::BTreeMap<String, Vec<(Offer, Option<String>)>> = std::collections::BTreeMap::new();
    for o in offers.iter().filter(counts) {
        let note = if o.state == state::OFFERED { None } else { receiver_note(state_, o) };
        by_note.entry(o.source_note.clone()).or_default().push((o.clone(), note));
    }
    Ok(by_note.into_iter().map(|(file, offers)| Group { file, offers }).collect())
}

/// An offer as the rule of §6.1 reads it.
fn offered_of(o: &Offer) -> Offered<'_> {
    Offered { id: &o.id, source_name: "", source_note: &o.source_note, kind: Kind::Fact, text: &o.text, why: &o.reason }
}

fn hand_of(g: &Group) -> Vec<HandOver<'_>> {
    g.offers.iter().map(|(o, note)| HandOver { offer: offered_of(o), state: &o.state, receiver_note: note.as_deref() }).collect()
}

/// Whether a personal memory's pass makes and keeps offers at all: Pollination is on, and it is not a lessons pass or Global Memory.
fn offers_apply(settings: &Settings, dream: &Dream, lessons: bool) -> bool {
    settings.pollination && !lessons && dream.memory_kind == memory_kind::PERSONAL && !dream.agent_id.is_empty()
}

/// The notes of a personal memory's pass that were offered for hand over and that no receiver holds yet (Pollination spec §6.1):
/// the pass may not drop them. None when Pollination is off and for a lessons pass or Global Memory, which make no offers. When the
/// offers cannot be read the rule fails closed: every note is held, and a rewrite of one must keep all it says.
pub(super) fn held(state_: &AppState, settings: &Settings, dream: &Dream, lessons: bool, files: &[MemoryFile]) -> Vec<Held> {
    if !offers_apply(settings, dream, lessons) {
        return Vec::new();
    }
    match hand_overs(state_, dream, files) {
        Ok(groups) => groups.iter().filter_map(|g| held_note(&g.file, &hand_of(g))).collect(),
        Err(e) => {
            tracing::warn!(agent = %dream.agent_id, "pollination: the offers could not be read, so no note is dropped this pass: {e}");
            files.iter().map(|f| Held { file: f.name.clone(), body: f.text.clone(), why: "the offers of this memory could not be read" }).collect()
        }
    }
}

/// Whether the pointer an offer was tied to is made, or still going to be: a pointer that was applied once (and may have been
/// undone since, which the person meant) or that waits for a decision is not written again. One that never was is.
fn pointer_made(state_: &AppState, o: &Offer) -> bool {
    if o.pointer_op_id.is_empty() {
        return false;
    }
    let dream = match state_.id_store.dream_get(&o.pointer_dream_id) {
        Ok(Some(dream)) => dream,
        Ok(None) => return false,
        Err(_) => return true,
    };
    let Ok(ops) = state_.id_store.dream_ops(&o.pointer_dream_id) else { return true };
    // A tie to an operation that was never recorded (the pass was held before it wrote its operations) is no pointer.
    let Some(pointer) = ops.iter().find(|x| x.id == o.pointer_op_id) else { return false };
    !pointer.applied_version_id.is_empty()
        || matches!(dream.state.as_str(), dstate::QUEUED | dstate::RUNNING | dstate::CHECKING | dstate::READY | dstate::HELD)
}

/// The handed-over notes a receiver now holds whose fact the pass replaces with a pointer (Pollination spec §6.2): the note is
/// as it was when offered, a receiver kept or merged it and still holds its text, and no pointer was made for it. None when
/// Pollination is off, for a lessons pass or Global Memory, and when the offers cannot be read.
pub(super) fn pointers(state_: &AppState, settings: &Settings, dream: &Dream, lessons: bool, files: &[MemoryFile]) -> Vec<Wanted> {
    if !offers_apply(settings, dream, lessons) {
        return Vec::new();
    }
    let Ok(groups) = hand_overs(state_, dream, files) else { return Vec::new() };
    let mut wanted: Vec<Wanted> = groups
        .iter()
        .filter(|g| held_note(&g.file, &hand_of(g)).is_none() && !g.offers.iter().any(|(o, _)| pointer_made(state_, o)))
        .filter_map(|g| {
            let current = files.iter().find(|f| f.name == g.file)?;
            let (o, _) = g.offers.iter().find(|(o, note)| {
                matches!(o.state.as_str(), state::ACCEPTED | state::MERGED)
                    && o.source_version == current.hash
                    && note.as_deref().is_some_and(|n| holds(n, &offered_of(o)))
            })?;
            wanted_for(state_, o, &g.file, false)
        })
        .collect();
    wanted.extend(refreshes(state_, &groups, files));
    wanted
}

/// A handed-over note as its pointer is written: who holds it now, as the person knows them, and the receiver's note.
fn wanted_for(state_: &AppState, o: &Offer, file: &str, refresh: bool) -> Option<Wanted> {
    let receiver_note = o.receipt.rsplit_once(':')?.0.to_string();
    let def = state_.mstore.agent_def_get(&o.receiver_agent).ok().flatten();
    let named = def.map(|d| d.name).filter(|n| !n.trim().is_empty());
    // A first pointer may name the agent by its id; a refresh never swaps a readable name for one (the receiver is gone, or the
    // registry could not be read).
    let receiver_name = if refresh { named? } else { named.unwrap_or_else(|| o.receiver_agent.clone()) };
    Some(Wanted { offer_id: o.id.clone(), file: file.to_string(), receiver_name, receiver_note, refresh })
}

/// Whether the pointer an offer was tied to was applied once, so the source's note says where its fact is held.
fn pointer_applied(state_: &AppState, o: &Offer) -> bool {
    if o.pointer_op_id.is_empty() {
        return false;
    }
    let Ok(ops) = state_.id_store.dream_ops(&o.pointer_dream_id) else { return false };
    ops.iter().any(|x| x.id == o.pointer_op_id && !x.applied_version_id.is_empty())
}

/// The pointers whose line is stale (Pollination spec §6.2): the receiver still holds the note the source handed over, and is
/// named now otherwise than the line says. Only a note that is still exactly the pointer srv wrote is listed, so a note a person
/// has edited since, or one that holds its fact again after an undo, is left as it is.
fn refreshes(state_: &AppState, groups: &[Group], files: &[MemoryFile]) -> Vec<Wanted> {
    groups
        .iter()
        .filter_map(|g| {
            let current = files.iter().find(|f| f.name == g.file)?;
            let (o, _) = g.offers.iter().find(|(o, note)| {
                matches!(o.state.as_str(), state::ACCEPTED | state::MERGED)
                    && note.as_deref().is_some_and(|n| holds(n, &offered_of(o)))
                    && pointer_applied(state_, o)
            })?;
            let w = wanted_for(state_, o, &g.file, true)?;
            let text = refreshed(&g.file, &current.text, &w.receiver_name, &w.receiver_note)?;
            (!refresh_seen(state_, &o.source_agent, &g.file, &text)).then_some(w)
        })
        .collect()
}

/// Dreams of an agent read per page, and the pages `refresh_seen` follows before it gives up.
const SEEN_PAGE: usize = 100;
const SEEN_PAGES: usize = 50;

/// Whether a pass of this agent already proposed this very text for the note and it did not stand: it is waiting for a person, was
/// rejected or held, or was applied and then undone (the whole pass, or this operation alone: `dream_undone`). Such a refresh is
/// proposed once, like a first pointer the person decided about. An applied one does not count: the note itself says whether it
/// is current, so a receiver renamed back to an earlier name (whose text an older pass carried) is refreshed again. A pass that
/// failed carried nothing. The agent's whole history is read, a page at a time, so an old decision is not forgotten. A store that
/// cannot be read, or a history longer than `SEEN_PAGES` pages, says yes: no refresh is the safe answer.
pub(super) fn refresh_seen(state_: &AppState, agent: &str, file: &str, text: &str) -> bool {
    let mut before: Option<(i64, String)> = None;
    for _ in 0..SEEN_PAGES {
        let cursor = before.as_ref().map(|(ms, id)| (*ms, id.as_str()));
        let Ok(page) = state_.id_store.dream_list(None, Some(agent), cursor, SEEN_PAGE) else { return true };
        if page.iter().any(|d| d.state != dstate::FAILED && dream_refused(state_, d, file, text)) {
            return true;
        }
        if page.len() < SEEN_PAGE {
            return false;
        }
        before = page.last().map(|d| (d.created_at_ms, d.id.clone()));
    }
    true
}

/// Whether this pass carried the refresh and it does not stand: not applied, or applied and undone. A store that cannot be read says yes.
fn dream_refused(state_: &AppState, d: &Dream, file: &str, text: &str) -> bool {
    let Ok(ops) = state_.id_store.dream_ops(&d.id) else { return true };
    let mut same = ops.iter().filter(|x| x.filename == file && x.new_text == text).peekable();
    if same.peek().is_none() {
        return false;
    }
    let Ok(undone) = state_.id_store.dream_undone(&d.id) else { return true };
    same.any(|x| x.applied_version_id.is_empty() || d.state == dstate::REVERTED || undone.contains(&x.id))
}

/// The pointers still standing that their sources wrote for the offers these operations of a receiver's dream carry out, as
/// (pointer dream, pointer operation). A store that cannot be read is an error, never "none": the receiver's note must not go
/// while a pointer to it may remain.
fn standing_pointers(state_: &AppState, dream_id: &str, ops: &[DreamOp]) -> Result<Vec<(String, String)>, String> {
    const L: &str = "dream.undo";
    let mut out: Vec<(String, String)> = Vec::new();
    for o in ops {
        let offer = match state_.id_store.offer_of_op(dream_id, &o.id) {
            Ok(Some(offer)) => offer,
            Ok(None) => continue,
            Err(e) => return Err(format!("{L}: store: {e}")),
        };
        if offer.pointer_op_id.is_empty() {
            continue;
        }
        let (pointer_dream, pointer_ops) = super::dream_exec::load(state_, &offer.pointer_dream_id, L)?;
        let standing = super::dream_exec::standing(state_, &pointer_dream.id, &pointer_ops, L)?;
        if dstate::is_applied(&pointer_dream.state) && standing.iter().any(|x| x.id == offer.pointer_op_id) {
            out.push((pointer_dream.id.clone(), offer.pointer_op_id.clone()));
        }
    }
    Ok(out)
}

/// Before a receiver's operations are undone: the pointers their source wrote for them are undone first, so the source holds its
/// fact again whenever the receiver's copy goes (Pollination spec §6.5), and no undo leaves a pointer to a fact that is gone.
/// Every pointer is checked before any is undone: `Some(files)` when a source's note was edited since its pointer was written,
/// and then nothing is undone and the receiver's undo waits. A restore (a person who has seen the difference) puts the source's
/// fact back whatever the note is now.
///
/// The receiver's pass is being decided (its lock is held) while a pointer's pass is locked here, so the lock is only tried: a pass
/// that is being decided at the same time makes this undo ask to be tried again, and two undos can never wait on each other.
pub(super) fn undo_pointers(state_: &AppState, dream_id: &str, ops: &[DreamOp], restore: bool, by: &str, now_ms: i64) -> Result<Option<Vec<String>>, String> {
    const L: &str = "dream.undo";
    let pointers = standing_pointers(state_, dream_id, ops)?;
    let mut stale: Vec<String> = Vec::new();
    for (pointer_dream, pointer_op) in &pointers {
        stale.extend(super::dream_undo::undo_would_find_stale(state_, pointer_dream, pointer_op, restore)?);
    }
    if !stale.is_empty() {
        stale.sort();
        stale.dedup();
        return Ok(Some(stale));
    }
    for (pointer_dream, pointer_op) in &pointers {
        let lock = super::dream_exec::decision_lock(pointer_dream);
        let _held = match lock.try_lock() {
            Ok(held) => held,
            Err(std::sync::TryLockError::Poisoned(p)) => p.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => return Err(format!("{L}: the pass that wrote the pointer is being decided; try again")),
        };
        match super::dream_undo::undo_op_locked(state_, pointer_dream, pointer_op, restore, by, now_ms)? {
            Ran::Done { .. } => {}
            Ran::Stale(files) => return Ok(Some(files)),
        }
    }
    Ok(None)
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

#[cfg(test)]
#[path = "tests/dream_offers_refresh_tests.rs"]
mod refresh_tests;
