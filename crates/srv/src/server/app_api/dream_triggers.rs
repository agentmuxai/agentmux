// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What queues a dream by itself (SPEC_DREAMS_V2 §7.3, v1 §3): T1, after a compaction; T2, an agent idle for a while; T3,
//! enough built up in its memory; and T4, the nightly sweep. A trigger only adds a dream to the queue; `dream_run` decides
//! when it runs (`dream_schedule`).
//!
//! T2 and T3 speak only for an agent that has had a pass, so that turning Dreams on queues no burst of them, and count only
//! what was written since that pass, so a pass that was held or failed is not queued again over the same memory. T2 also
//! counts a note taken away that the newest pass read, when that pass read the memory to the end.
//!
//! No trigger queues a pass over a memory nothing has changed since its last pass: there is nothing for the pass to read,
//! and a queued dream that cannot run would also stand in the way of the agent's next one. "Changed" means a version written
//! by someone other than a pass or its undo (`memory_changed`), so a pass is never queued over its own output. A note file
//! taken away leaves no version, so it is found by comparing the files the last pass read with the folder, less the ones a
//! pass removed itself. The pass read the memory when it started, so that is the time a change is counted from.
//!
//! The nightly sweep is queued only in the person's local night (`NIGHT_HOURS`), once per local day per agent. A machine that
//! is off through the night skips that day; the next night finds the memory still changed.
//!
//! Global Memory has a nightly pass of its own, queued at the end of that sweep (`queue_nightly_global`), once per local day, and
//! only when an entry was written by someone other than a pass since the last pass read it.

use std::ops::Range;

use super::dream_run::settings;
use super::{AppState, SelfOwner};
use super::dream_global_run::{queue_global, GLOBAL_ID};
use super::dream_target::GLOBAL_WRITER;
use crate::backend::memory::dream_schedule::{built_up, changed_bytes, idle_due, nightly_due};
use crate::backend::memory::dream_proposal::label;
use crate::backend::memory::global_dream;
use crate::backend::storage::dreams::{memory_kind, op as dream_op, state as dstate, trigger, Dream};

/// The local hours (`1:00` up to, not including, `6:00`) in which the nightly sweep is queued.
pub(crate) const NIGHT_HOURS: Range<u32> = 1..6;

/// The person's local day and hour of a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LocalTime {
    /// Days since 0001-01-01 in the person's time zone: one number per local day.
    pub day: i64,
    pub hour: u32,
}

const MS_PER_DAY: i64 = 86_400_000;
/// Days from 0001-01-01 to 1970-01-01.
const DAYS_TO_EPOCH: i64 = 719_163;

pub(crate) fn local_time(ms: i64) -> LocalTime {
    use chrono::{Datelike, Timelike};
    match crate::backend::person_zone::zone().wall_clock(ms) {
        Some(t) => LocalTime { day: i64::from(t.date().num_days_from_ce()), hour: t.hour() },
        // A time out of the calendar's range: the UTC day and hour stand in for it.
        None => LocalTime { day: ms.div_euclid(MS_PER_DAY) + DAYS_TO_EPOCH, hour: (ms.rem_euclid(MS_PER_DAY) / 3_600_000) as u32 },
    }
}

/// The passes of an agent that read its memory and ended: what "since the last pass" counts from. A held or failed pass read
/// nothing to the end, a queued one has not started, and one whose checker could not be reached or read (`Dream::check_failed`)
/// is tried again: nobody judged what it proposed.
fn read_the_memory(d: &Dream) -> bool {
    READ_STATES.contains(&d.state.as_str()) && !d.check_failed()
}

/// How many failed checks since the last pass that read a memory are tried again. From this many, the newest counts as
/// having read it, so the next pass waits for a note to change.
const CHECK_RETRIES: usize = 3;

/// The newest pass whose check failed, once there are `CHECK_RETRIES` of them since one that read the memory and since the
/// memory last changed (`changed_ms`): a changed note gets the tries again. `dreams` are newest first.
fn given_up(dreams: &[Dream], changed_ms: i64) -> Option<&Dream> {
    let of_this_text = |d: &&Dream| d.check_failed() && d.started_at_ms.unwrap_or(d.created_at_ms) >= changed_ms;
    let failed: Vec<&Dream> = dreams.iter().take_while(|d| !read_the_memory(d)).filter(of_this_text).collect();
    failed.first().copied().filter(|_| failed.len() >= CHECK_RETRIES)
}

const READ_STATES: [&str; 6] = [dstate::READY, dstate::APPLIED, dstate::PARTLY, dstate::REFUSED, dstate::REJECTED, dstate::REVERTED];

/// What an agent's memory is to a new pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MemoryState {
    /// It has none: nothing to read.
    Empty,
    /// Its last pass read what is there now.
    Unchanged,
    /// It has something no pass has read.
    Changed,
}

/// Whether the agent's memory changed since its last pass read it. An agent with no memory has not changed; one never
/// dreamed has changed as soon as it has any. A pass read the memory when it started, so a note written while it ran is a
/// change; a note file taken away since (not by a pass) is one too, though it leaves no version.
pub(crate) fn memory_state(state: &AppState, agent_id: &str) -> Result<MemoryState, String> {
    let owner_id = SelfOwner::Uid(agent_id).owner_id(&state.mstore).map_err(|e| e.to_string())?;
    let changed = state.id_store.agent_native_memory_last_change_ms(&owner_id).map_err(|e| e.to_string())?;
    let Some(changed) = changed else { return Ok(MemoryState::Empty) };
    let last = state.id_store.dream_last_read(memory_kind::PERSONAL, agent_id, &READ_STATES).map_err(|e| e.to_string())?;
    let recent = state.id_store.dream_list(Some(memory_kind::PERSONAL), Some(agent_id), None, 50).map_err(|e| e.to_string())?;
    let Some(pass) = given_up(&recent, changed).cloned().or(last) else { return Ok(MemoryState::Changed) };
    let read_at = pass.started_at_ms.or(pass.ended_at_ms).unwrap_or(pass.created_at_ms);
    let changed = changed > read_at || note_taken_away(state, agent_id, &pass, read_at)?;
    Ok(if changed { MemoryState::Changed } else { MemoryState::Unchanged })
}

/// [`memory_state`], for a trigger that only asks whether there is something new.
pub(crate) fn memory_changed(state: &AppState, agent_id: &str) -> Result<bool, String> {
    Ok(memory_state(state, agent_id)? == MemoryState::Changed)
}

/// Whether a note the last pass read is gone from the memory folder, and no pass of the agent took it away. A folder that
/// is not there at all is not a deletion (the agent moved, or never wrote).
fn note_taken_away(state: &AppState, agent_id: &str, pass: &Dream, read_at: i64) -> Result<bool, String> {
    let read: Vec<serde_json::Value> = serde_json::from_str(&pass.read_set).unwrap_or_default();
    let read: Vec<&str> = read
        .iter()
        .filter(|r| r["kind"] == label::MEMORY)
        .filter_map(|r| r["name"].as_str())
        .collect();
    if read.is_empty() {
        return Ok(false);
    }
    let dir = SelfOwner::Uid(agent_id).dir_for_write(&state.mstore).map_err(|e| e.to_string())?;
    if !dir.is_dir() {
        return Ok(false);
    }
    let mut ours: Vec<String> = Vec::new();
    for op in state.id_store.dream_applied_deletions(memory_kind::PERSONAL, agent_id, read_at).map_err(|e| e.to_string())? {
        // A remove takes its file away; a merge writes its file and takes only the ones it merged into it.
        if op.op == dream_op::REMOVE {
            ours.push(op.filename.clone());
        }
        let merged: Vec<serde_json::Value> = serde_json::from_str(&op.merged_bases).unwrap_or_default();
        ours.extend(merged.iter().filter_map(|b| b["file"].as_str()).map(str::to_string));
    }
    Ok(read.iter().any(|name| !dir.join(name).is_file() && !ours.iter().any(|o| o == name)))
}

/// Whether a pass over this memory waits for the person: it is theirs to decide first, and another would stack behind it.
fn waiting_for_person(dreams: &[Dream]) -> bool {
    dreams.iter().any(|d| d.state == dstate::READY)
}

/// Settle a pass that waits for the person with nothing to decide (an earlier version left those `ready`): it would hold up
/// the next passes for good. It is decided as of the time it ended, so nothing written since counts as read.
fn settle_empty(state: &AppState, dreams: &mut [Dream]) {
    for d in dreams.iter_mut().filter(|d| d.state == dstate::READY) {
        if !state.id_store.dream_ops(&d.id).is_ok_and(|ops| ops.is_empty()) {
            continue;
        }
        // One whose every change was dropped says so, as a pass that ends that way does now.
        if d.caps_hit.contains("\"operation ") {
            if let Err(e) = state.id_store.dream_note(&d.id, crate::backend::memory::dream_runner::NOTHING_LEFT) {
                tracing::warn!(dream = %d.id, "dream: an empty pass could not be noted: {e}");
            }
        }
        let at = d.ended_at_ms.unwrap_or(d.created_at_ms);
        match state.id_store.dream_move(&d.id, dstate::READY, dstate::APPLIED, "", "auto", at) {
            Ok(true) => d.state = dstate::APPLIED.to_string(),
            Ok(false) => {}
            Err(e) => tracing::warn!(dream = %d.id, "dream: an empty pass could not be settled: {e}"),
        }
    }
}

/// Queue the nightly sweep of every agent whose memory changed and has not been swept today, when `now` is in the night.
/// Returns how many were queued. A store error on one agent leaves that agent for the next round.
pub(crate) fn queue_nightly(state: &AppState, now_ms: i64) -> usize {
    queue_nightly_at(state, now_ms, local_time(now_ms))
}

pub(crate) fn queue_nightly_at(state: &AppState, now_ms: i64, today: LocalTime) -> usize {
    if !NIGHT_HOURS.contains(&today.hour) {
        return 0;
    }
    let agents = match state.mstore.agent_def_list() {
        Ok(a) => a,
        Err(e) => {
            tracing::warn!("dream.nightly: the agents could not be listed: {e}");
            return 0;
        }
    };
    let mut queued = 0;
    for agent in agents.iter().filter(|a| a.is_seeded == 0) {
        let mut dreams = match state.id_store.dream_list(Some(memory_kind::PERSONAL), Some(&agent.id), None, 50) {
            Ok(d) => d,
            Err(e) => {
                tracing::warn!(agent = %agent.id, "dream.nightly: {e}");
                continue;
            }
        };
        settle_empty(state, &mut dreams);
        let last_sweep = dreams.iter().find(|d| d.trigger_kind == trigger::NIGHTLY).map(|d| local_time(d.created_at_ms).day);
        if !nightly_due(last_sweep, today.day) || waiting_for_person(&dreams) {
            continue;
        }
        match memory_changed(state, &agent.id) {
            Ok(true) => {}
            Ok(false) => continue,
            Err(e) => {
                tracing::warn!(agent = %agent.id, "dream.nightly: {e}");
                continue;
            }
        }
        match super::dream_run::queue_dream(state, &agent.id, trigger::NIGHTLY, now_ms) {
            Ok(_) => queued += 1,
            // One already queued or running for the agent: nothing to add.
            Err(e) => tracing::debug!(agent = %agent.id, "dream.nightly: {e}"),
        }
    }
    if queue_nightly_global(state, now_ms, today) {
        queued += 1;
    }
    queued
}

/// Queue the passes T2 and T3 call for. Returns how many were queued. A store error on one agent leaves it for the next
/// round.
pub(crate) fn queue_by_activity(state: &AppState, now_ms: i64) -> usize {
    queue_by_activity_at(state, now_ms, |agent_id| last_turn_ms(state, agent_id))
}

pub(crate) fn queue_by_activity_at(state: &AppState, now_ms: i64, last_turn: impl Fn(&str) -> Option<i64>) -> usize {
    let agents = match state.mstore.agent_def_list() {
        Ok(a) => a,
        Err(e) => {
            tracing::warn!("dream.activity: the agents could not be listed: {e}");
            return 0;
        }
    };
    let mut queued = 0;
    for agent in agents.iter().filter(|a| a.is_seeded == 0) {
        let trigger_kind = match activity_trigger(state, &agent.id, now_ms, &last_turn) {
            Ok(Some(t)) => t,
            Ok(None) => continue,
            Err(e) => {
                tracing::warn!(agent = %agent.id, "dream.activity: {e}");
                continue;
            }
        };
        match super::dream_run::queue_dream(state, &agent.id, trigger_kind, now_ms) {
            Ok(_) => queued += 1,
            // One already queued or running, or an agent the person's groups leave out: nothing to add.
            Err(e) => tracing::debug!(agent = %agent.id, "dream.activity: {e}"),
        }
    }
    queued
}

/// Which of T3 and T2 an agent's memory calls for now, if either.
fn activity_trigger(
    state: &AppState,
    agent_id: &str,
    now_ms: i64,
    last_turn: &impl Fn(&str) -> Option<i64>,
) -> Result<Option<&'static str>, String> {
    let dreams = state.id_store.dream_list(Some(memory_kind::PERSONAL), Some(agent_id), None, 50).map_err(|e| e.to_string())?;
    // A lessons pass reads conversations, not the notes: it is not the agent's last pass over its memory.
    let Some(last) = dreams.iter().find(|d| d.trigger_kind != trigger::LESSONS) else { return Ok(None) };
    if waiting_for_person(&dreams) {
        return Ok(None);
    }
    let owner_id = SelfOwner::Uid(agent_id).owner_id(&state.mstore).map_err(|e| e.to_string())?;
    let since = last.started_at_ms.unwrap_or(last.created_at_ms);
    let changes = state.id_store.agent_native_memory_changes_since(&owner_id, since).map_err(|e| e.to_string())?;
    if changes.is_empty() {
        // A note taken away leaves no version. Only a pass that read the memory says which notes were there, and asking it
        // only while it is the newest keeps a held or failed pass from being queued again for the same note.
        let gone = read_the_memory(last) && note_taken_away(state, agent_id, last, since)?;
        return Ok((gone && idle_due(last_turn(agent_id), now_ms)).then_some(trigger::IDLE));
    }
    if built_up(changes.len(), changes.iter().map(|(old, new)| changed_bytes(old, new)).sum()) {
        return Ok(Some(trigger::BUILT_UP));
    }
    Ok(idle_due(last_turn(agent_id), now_ms).then_some(trigger::IDLE))
}

/// When the agent's last turn wrote to its conversation; `None` for one with no pane here.
fn last_turn_ms(state: &AppState, agent_id: &str) -> Option<i64> {
    let found = super::agent_block::find_agent_block_by_uid(&state.mstore, agent_id).ok().flatten()?;
    crate::server::restart_resume::last_active_ms(state, agent_id, &found.block).and_then(|ms| i64::try_from(ms).ok())
}

/// Whether an entry of Global Memory a pass may read was written by someone other than a pass since the last Global pass read it
/// or was decided. A pass's own write, and the undo of one, are written under the pass's name (`dream_target::GLOBAL_WRITER`) and
/// are no change, whatever the clock says: a pass is never queued over its own output. A Global Memory no pass has read counts
/// as changed; one with no entry a pass may read has not.
fn global_changed(state: &AppState, passes: &[Dream]) -> Result<bool, String> {
    let entries = state.id_store.bundle_list_global().map_err(|e| e.to_string())?;
    let changed = entries.iter().filter(|b| global_dream::eligible(b)).map(|b| b.updated_at).max().unwrap_or(0);
    let read = passes.iter().filter(|d| read_the_memory(d)).chain(given_up(passes, changed));
    let last_read = read.filter_map(|d| d.decided_at_ms.max(d.ended_at_ms)).max();
    for entry in entries.iter().filter(|b| global_dream::eligible(b)) {
        let Some(read) = last_read else { return Ok(true) };
        if entry.updated_at <= read {
            continue;
        }
        let latest = state.id_store.bundle_version_latest(&entry.id).map_err(|e| e.to_string())?;
        if latest.is_none_or(|v| v.written_by != GLOBAL_WRITER) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The nightly tidy pass of Global Memory (SPEC_DREAMS_V2 §7.3, T4): once per local day, when an entry changed since the last
/// pass read it, and never while an earlier pass of Global Memory waits for a person: it would stack behind it. Returns whether
/// one was queued. The pass runs when `dream_run` lets it (the person away, the machine quiet, the caps).
pub(crate) fn queue_nightly_global(state: &AppState, now_ms: i64, today: LocalTime) -> bool {
    const L: &str = "dream.nightly: Global Memory";
    let mut passes: Vec<Dream> = match state.id_store.dream_list(Some(memory_kind::GLOBAL), None, None, 50) {
        Ok(all) => all.into_iter().filter(|d| d.agent_id == GLOBAL_ID).collect(),
        Err(e) => {
            tracing::warn!("{L}: {e}");
            return false;
        }
    };
    settle_empty(state, &mut passes);
    let last_sweep = passes.iter().find(|d| d.trigger_kind == trigger::NIGHTLY).map(|d| local_time(d.created_at_ms).day);
    if !nightly_due(last_sweep, today.day) || passes.iter().any(|d| d.state == dstate::READY) {
        return false;
    }
    match global_changed(state, &passes) {
        Ok(true) => {}
        Ok(false) => return false,
        Err(e) => {
            tracing::warn!("{L}: {e}");
            return false;
        }
    }
    match queue_global(state, trigger::NIGHTLY, now_ms) {
        Ok(_) => true,
        // One already queued or running, or nothing a pass may read: nothing to add.
        Err(e) => {
            tracing::debug!("{L}: {e}");
            false
        }
    }
}

/// An agent's session was just compacted: queue its dream (T1), unless dreams are off, its memory is unchanged, or a pass over
/// it already waits for the person.
pub(crate) fn on_compaction(state: &AppState, agent_id: &str, now_ms: i64) {
    if !settings(state).enabled {
        return;
    }
    let due = || -> Result<bool, String> {
        let mut dreams = state.id_store.dream_list(Some(memory_kind::PERSONAL), Some(agent_id), None, 50).map_err(|e| e.to_string())?;
        settle_empty(state, &mut dreams);
        Ok(!waiting_for_person(&dreams) && memory_changed(state, agent_id)?)
    };
    match due() {
        Ok(true) => {}
        Ok(false) => return,
        Err(e) => {
            tracing::warn!(agent = %agent_id, "dream.compaction: {e}");
            return;
        }
    }
    if let Err(e) = super::dream_run::queue_dream(state, agent_id, trigger::COMPACTION, now_ms) {
        tracing::debug!(agent = %agent_id, "dream.compaction: {e}");
    }
}

#[cfg(test)]
#[path = "tests/dream_triggers_tests.rs"]
mod tests;
