// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The lessons pass (docs/specs/SPEC_DREAMS_V2_AUTONOMOUS_PASSES_AND_HISTORY_2026_12_09.md §5.6): a memory dream of one agent
//! whose evidence is a few messages of its finished conversations, the ones the history layer's entries stand on. It goes
//! through the same proposer, the same hard rules and the same second check as any dream; what is different is only what it
//! reads and what it may do (it adds a note or rewrites one, and neither merges nor removes).
//!
//! **Off until the person turns it on** (`dreams:lessons`, default off; history dreaming and Dreams must be on as well), because
//! it is the one place conversation text becomes a proposal for the memory notes. The text is read from the record by position,
//! scrubbed of secrets, and goes only to the private cloud route: a lessons dream is held, with the reason, when the memory
//! dreams run any other way. It is queued after the agent's history pass has ended, and only when that pass left entries
//! newer than the last lessons pass that read anything.

use std::collections::HashMap;

use agentmux_common::redact::redact_secrets;

use super::dream_run::{queue_dream_scoped, settings, Via};
use super::AppState;
use crate::backend::memory::dream_proposal::Source;
use crate::backend::memory::lessons_scope::{from_json, pick, source_name, to_json};
use crate::backend::storage::dreams::{memory_kind, state as dstate, trigger, Dream};

pub(crate) const SETTING_LESSONS: &str = "dreams:lessons";

/// The most operations a lessons pass may propose: a few lessons a night, not a rewrite of the notes.
pub(crate) const MAX_OPS: usize = 8;

/// Why a lessons dream is held when the memory dreams do not run on the private cloud route.
pub(crate) const HELD_ROUTE: &str = "lessons read conversations, so they run only on the private cloud route (set Dreams to use it)";

/// Whether the person turned lessons on.
pub(crate) fn enabled(extra: &HashMap<String, serde_json::Value>) -> bool {
    extra.get(SETTING_LESSONS).and_then(|v| v.as_bool()).unwrap_or(false)
}

/// When the agent's last lessons dream that read anything was queued: what a held or failed one found is still waiting.
fn last_read_ms(state: &AppState, agent_id: &str) -> Result<i64, String> {
    let dreams = state.id_store.dream_list(Some(memory_kind::PERSONAL), Some(agent_id), None, 200).map_err(|e| format!("dream.lessons: store: {e}"))?;
    Ok(dreams
        .iter()
        .filter(|d| d.trigger_kind == trigger::LESSONS && !matches!(d.state.as_str(), dstate::HELD | dstate::FAILED))
        .map(|d| d.created_at_ms)
        .max()
        .unwrap_or(0))
}

/// Queue the agent's lessons dream, if the person turned lessons on, the memory dreams run on the private route and the history
/// layer has entries of a lesson's kinds that no lessons pass has read. `Ok(None)`: nothing to queue.
pub(crate) fn queue_after_history(state: &AppState, agent_id: &str, now_ms: i64) -> Result<Option<String>, String> {
    let extra = state.config_watcher.get_settings().extra;
    let round = settings(state);
    if !round.enabled || !super::dream_history::enabled(&extra) || !enabled(&extra) || round.via != Via::Bedrock {
        return Ok(None);
    }
    let since = last_read_ms(state, agent_id)?;
    let entries = state.id_store.history_entries(agent_id, None).map_err(|e| format!("dream.lessons: store: {e}"))?;
    let ranges = pick(&entries, since);
    if ranges.is_empty() {
        return Ok(None);
    }
    queue_dream_scoped(state, agent_id, trigger::LESSONS, &to_json(ranges), now_ms).map(Some)
}

/// What a lessons dream reads: the messages of its ranges, each one a source of its own, named by its session and position,
/// labelled by who said it, and scrubbed of secrets. `Err` is the reason to hold the dream.
pub(crate) fn read_sources(state: &AppState, dream: &Dream) -> Result<Vec<Source>, String> {
    let scope = from_json(&dream.scope)?;
    let handle = state.history_service.record_handle();
    let mut lines_of: HashMap<String, Vec<crate::backend::memory::dream_record::RecordLine>> = HashMap::new();
    let mut out = Vec::new();
    for range in &scope.lessons {
        if !lines_of.contains_key(&range.session_id) {
            let read = handle.read(&dream.agent_id, &range.session_id, 0, i64::MAX).map_err(|e| format!("the record could not be read: {e}"))?;
            lines_of.insert(range.session_id.clone(), read.lines);
        }
        for line in lines_of[&range.session_id].iter().filter(|l| l.pos >= range.first_pos && l.pos <= range.last_pos) {
            let text = redact_secrets(line.text.trim());
            if text.is_empty() {
                continue;
            }
            out.push(Source { label: line.label, name: source_name(&range.session_id, line.pos), text });
        }
    }
    if out.is_empty() {
        return Err("none of the messages the history entries stand on could be read any more".to_string());
    }
    Ok(out)
}

#[cfg(test)]
#[path = "tests/dream_lessons_tests.rs"]
mod tests;
