// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The history dream's run in srv (docs/specs/SPEC_DREAMS_V2_AUTONOMOUS_PASSES_AND_HISTORY_2026_12_09.md §4.3, §5, §7): it
//! reads an agent's finished conversations through the record's read-only handle, asks the private cloud route what they
//! show, and records the kept entries in the history layer (`memory::history_pass`). It never writes the record or the
//! memory folder.
//!
//! **Off until the person turns it on** (`dreams:history`, default off, and Dreams must be on): the conversation text goes
//! to a model, and only to AgentMux's private cloud route (§4.3, in code: this module calls that route and no other, and
//! holds when its key is missing). The text is scrubbed of secrets before it is built into a prompt.
//!
//! When: the same local night as the memory sweep (`NIGHT_HOURS`), one agent per round, once per local day per agent, after
//! the agent's own memory dream has ended, and not while the person is typing or the machine is under load. A pass is
//! capped by what the pass, the agent's day and the fleet's night may spend (`dream_budget`), and reads at most
//! `MAX_CHUNKS_PER_PASS` chunks; a backlog is worked off over nights, newest sessions first.

use std::collections::HashMap;
use std::sync::Mutex;

use serde_json::{json, Value};

use super::dream_run::{ask_private, settings, Settings, BEDROCK_PROPOSER, MAX_OUTPUT_TOKENS};
use super::dream_triggers::{local_time, NIGHT_HOURS};
use super::AppState;
use crate::backend::memory::dream_budget;
use crate::backend::memory::dream_prompt::Caps;
use crate::backend::memory::history_pass::{run_pass, PassEnd, PassPlan};
use crate::backend::memory::history_view::{passes, topic_index};
use crate::backend::storage::dreams::{memory_kind, state as dstate};

pub(crate) const SETTING_HISTORY: &str = "dreams:history";

/// The most chunks one pass reads: the call budget of a night for one agent.
const MAX_CHUNKS_PER_PASS: usize = 6;

/// Whether the person turned history dreaming on.
pub(crate) fn enabled(extra: &HashMap<String, serde_json::Value>) -> bool {
    extra.get(SETTING_HISTORY).and_then(|v| v.as_bool()).unwrap_or(false)
}

/// Whether the private cloud route can be called: its key is in the Vault (it is not opened here) and it serves the proposer.
pub(crate) fn private_route_ready(state: &AppState) -> bool {
    let Some(route) = crate::backend::model_gateway::catalog::route("bedrock") else { return false };
    crate::server::model_oneshot::family_of("bedrock", BEDROCK_PROPOSER).is_some()
        && crate::backend::vault::route_key::present(&state.identity_store, route.key_label)
}

/// What a pass may spend, in millionths of a dollar: the pass cap, or what is left of the agent's day or the fleet's night,
/// whichever is least. `*_spent` is what the last day cost already, memory and history together.
pub(crate) fn budget_left(agent_day_spent: u64, fleet_day_spent: u64) -> u64 {
    dream_budget::PASS_MICRO_USD
        .min(dream_budget::AGENT_DAY_MICRO_USD.saturating_sub(agent_day_spent))
        .min(dream_budget::FLEET_DAY_MICRO_USD.saturating_sub(fleet_day_spent))
}

/// How a run ended.
#[derive(Debug)]
pub(crate) enum Run {
    /// Nothing was read: a rule said wait, and it can be tried again.
    Held(String),
    Ended(PassEnd),
}

/// Run one history pass of one agent now. Held, with why, when history is off, the private route cannot be called or the
/// budget is used up; nothing is read then.
pub(crate) async fn run_history(state: &AppState, agent_id: &str, now_ms: i64) -> Result<Run, String> {
    const L: &str = "dream.history";
    let all = settings(state);
    if !all.enabled || !enabled(&state.config_watcher.get_settings().extra) {
        return Ok(Run::Held("history dreaming is off".into()));
    }
    if !private_route_ready(state) {
        return Ok(Run::Held("no private cloud route to send conversations to".into()));
    }
    let agent = state.mstore.agent_def_get(agent_id).map_err(|e| format!("{L}: store: {e}"))?.ok_or_else(|| format!("{L}: no agent {agent_id}"))?;
    if agent.is_seeded != 0 {
        return Err(format!("{L}: {} is a template, not an agent with a history", agent.name));
    }

    let since = now_ms - dream_budget::WINDOW_MS;
    let store = &state.id_store;
    let agent_spent = store.dream_spent_micro_usd(Some(&agent.id), since).map_err(|e| format!("{L}: {e}"))?
        + store.history_spent_micro_usd_since(&agent.id, since).map_err(|e| format!("{L}: {e}"))?;
    let fleet_spent = store.dream_spent_micro_usd(None, since).map_err(|e| format!("{L}: {e}"))?
        + store.history_fleet_spent_micro_usd_since(since).map_err(|e| format!("{L}: {e}"))?;
    let budget = budget_left(agent_spent, fleet_spent);
    if budget == 0 {
        return Ok(Run::Held("nightly budget".into()));
    }

    let caps = Caps { max_input_tokens: all.max_tokens, max_output_tokens: u64::from(MAX_OUTPUT_TOKENS), ..Caps::default() };
    let pass_id = uuid::Uuid::new_v4().to_string();
    let (history, store, called, id) = (state.history_service.clone(), state.id_store.clone(), state.clone(), agent.id.clone());
    // The record's first read of a long history scans it: off the async workers. The pass's own awaits (the store, the model
    // call) run on this thread through `block_on`.
    let runtime = tokio::runtime::Handle::current();
    let ended = tokio::task::spawn_blocking(move || {
        let handle = history.record_handle();
        let (sessions, problems) = handle.sessions(&id, 0, i64::MAX);
        if !problems.is_empty() {
            tracing::warn!(agent = %id, problems = ?problems, "dream history: some of the record could not be read");
        }
        let plan = PassPlan { agent_id: &id, pass_id: &pass_id, sessions: &sessions, caps: &caps, max_chunks: MAX_CHUNKS_PER_PASS, budget_micro_usd: budget };
        let lines_of = |session: &str, from: i64, to: i64| handle.read(&id, session, from, to).map(|read| read.lines);
        let call = |prompt: String| {
            let (st, agent) = (called.clone(), id.clone());
            async move { ask_private(&st, BEDROCK_PROPOSER, &agent, prompt).await }
        };
        runtime.block_on(run_pass(&store, &plan, now_ms, lines_of, call))
    })
    .await
    .map_err(|e| format!("{L}: {e}"))?
    .map_err(|e| format!("{L}: {e}"))?;
    Ok(Run::Ended(ended))
}

/// The most entries one answer of `layer` carries, newest first.
const MAX_ENTRIES_SHOWN: usize = 500;
/// The most chunk reads one answer of `layer` groups into passes.
const MAX_READS_SHOWN: usize = 500;

/// The answer of `agent:memory:history_layer` (SPEC_DREAMS_V2 §5.7): an agent's topic index, its current entries (all, or one
/// topic's) with the link each one carries (session id and message range), the passes that wrote them, and whether history
/// dreaming is on and can run, so the view can offer to turn it on. Read only.
pub(crate) fn layer(state: &AppState, agent_id: &str, topic: Option<&str>) -> Result<Value, String> {
    const L: &str = "agent:memory:history_layer";
    let agent = state.mstore.agent_def_get(agent_id).map_err(|e| format!("{L}: store: {e}"))?.ok_or_else(|| format!("{L}: no agent {agent_id}"))?;
    let store = &state.id_store;
    let topics = store.history_topics(&agent.id).map_err(|e| format!("{L}: {e}"))?;
    let all = store.history_entries(&agent.id, None).map_err(|e| format!("{L}: {e}"))?;
    let mut shown = match topic.filter(|t| !t.is_empty()) {
        Some(t) => all.iter().filter(|e| e.topic_id == t).cloned().collect(),
        None => all.clone(),
    };
    let entries_total = shown.len();
    shown.truncate(MAX_ENTRIES_SHOWN);
    let reads = store.history_reads_of_agent(&agent.id, MAX_READS_SHOWN).map_err(|e| format!("{L}: {e}"))?;
    let undone = store.history_undone_passes(&agent.id).map_err(|e| format!("{L}: {e}"))?;
    let passes = passes(&reads)
        .into_iter()
        .map(|p| {
            let mut value = serde_json::to_value(&p).map_err(|e| format!("{L}: {e}"))?;
            value["undone"] = json!(undone.iter().any(|id| *id == p.pass_id));
            Ok(value)
        })
        .collect::<Result<Vec<_>, String>>()?;
    let on = enabled(&state.config_watcher.get_settings().extra);
    Ok(json!({
        "agent": { "id": agent.id, "name": agent.name },
        "history_on": on,
        "lessons_on": super::dream_lessons::enabled(&state.config_watcher.get_settings().extra),
        "dreams_on": settings(state).enabled,
        "route_ready": private_route_ready(state),
        "topics": topic_index(&topics, &all),
        "entries": shown,
        "entries_total": entries_total,
        "passes": passes,
    }))
}

/// Undo one pass of an agent's history as a whole (`agent:memory:history_undo_pass`): every entry version the pass wrote is
/// marked undone, so entries it changed show their earlier version again and entries it created leave the current view.
/// Nothing is deleted. The layer is the person's record, and the view's only write, so the handler is window-only.
pub(crate) fn undo_pass(state: &AppState, agent_id: &str, pass_id: &str, now_ms: i64) -> Result<usize, String> {
    const L: &str = "agent:memory:history_undo_pass";
    let agent = state.mstore.agent_def_get(agent_id).map_err(|e| format!("{L}: store: {e}"))?.ok_or_else(|| format!("{L}: no agent {agent_id}"))?;
    if agent.is_seeded != 0 {
        return Err(format!("{L}: {} is a template, not an agent with a history", agent.name));
    }
    state.id_store.history_undo_pass(agent_id, pass_id, now_ms).map_err(|e| format!("{L}: store: {e}"))
}

/// The local day each agent's pass last ended on, so an agent has one a night. Kept in memory: after a restart an agent may
/// run once more that night, and what it already read is not read again (`db_history_reads`).
static LAST_RUN_DAY: Mutex<Option<HashMap<String, i64>>> = Mutex::new(None);

/// Whether the agent already had its turn on local day `day`.
pub(crate) fn turn_taken(agent_id: &str, day: i64) -> bool {
    let guard = LAST_RUN_DAY.lock().unwrap_or_else(|e| e.into_inner());
    guard.as_ref().and_then(|days| days.get(agent_id)) == Some(&day)
}

/// Record that the agent had its turn on local day `day`. Only a pass that ended counts: a run that was held (the budget,
/// the route) or failed to read the store is tried again on a later round of the same night.
pub(crate) fn mark_turn(agent_id: &str, day: i64) {
    let mut guard = LAST_RUN_DAY.lock().unwrap_or_else(|e| e.into_inner());
    guard.get_or_insert_with(HashMap::new).insert(agent_id.to_string(), day);
}

/// One round: in the local night, when the person is away and the machine is quiet, run the history pass of the first agent
/// that has not had one today and has no memory dream open. At most one pass per round, so passes never overlap.
pub(crate) async fn tick(state: &AppState, round: &Settings, now_ms: i64) {
    let today = local_time(now_ms);
    if !NIGHT_HOURS.contains(&today.hour) || round.live.person_active || round.live.host_under_load {
        return;
    }
    if !round.enabled || !enabled(&state.config_watcher.get_settings().extra) || !private_route_ready(state) {
        return;
    }
    let agents = match state.mstore.agent_def_list() {
        Ok(a) => a,
        Err(e) => {
            tracing::warn!("dream history: the agents could not be listed: {e}");
            return;
        }
    };
    for agent in agents.iter().filter(|a| a.is_seeded == 0) {
        let open = state
            .id_store
            .dream_list(Some(memory_kind::PERSONAL), Some(&agent.id), None, 50)
            .map(|d| d.iter().any(|d| matches!(d.state.as_str(), dstate::QUEUED | dstate::RUNNING | dstate::CHECKING)))
            .unwrap_or(true);
        if open || turn_taken(&agent.id, today.day) {
            continue;
        }
        // A history pass sends the agent's session text to a model, so it keeps to the dream groups too.
        if let Some(why) = super::dream_scope::refusal(state, agent) {
            tracing::debug!(agent = %agent.id, "dream history: skipped: {why}");
            continue;
        }
        match run_history(state, &agent.id, now_ms).await {
            Ok(Run::Ended(end)) => {
                tracing::info!(agent = %agent.id, ?end, "dream history: pass ended");
                mark_turn(&agent.id, today.day);
                // Lessons come after the history pass of the same night (v2 §7.3), when the person turned them on.
                match super::dream_lessons::queue_after_history(state, &agent.id, now_ms) {
                    Ok(Some(dream)) => tracing::info!(agent = %agent.id, %dream, "dream lessons: queued"),
                    Ok(None) => {}
                    Err(e) => tracing::debug!(agent = %agent.id, "dream lessons: not queued: {e}"),
                }
                return;
            }
            // Held or failed: another agent may still have its pass this round, and this one is tried again.
            Ok(Run::Held(why)) => tracing::debug!(agent = %agent.id, "dream history: held: {why}"),
            Err(e) => tracing::warn!("{e}"),
        }
    }
}

#[cfg(test)]
#[path = "tests/dream_history_tests.rs"]
mod tests;
