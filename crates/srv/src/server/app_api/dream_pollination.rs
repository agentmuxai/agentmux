// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What the Pollination tab of the Mind pane shows (docs/specs/SPEC_POLLINATION_BETWEEN_AGENTS_AND_RETIRING_LOST_ONES_2026_12_14.md
//! §7): the offers between agents, newest first, each with who made it and who got it, what became of it, and the passes whose
//! operations carried it out, so the tab can open them and undo them where Dreams does. It only reads the record.

use serde_json::{json, Value};

use super::AppState;
use crate::backend::memory::global_dream;
use crate::backend::memory::pollination_global::ROUTED_PREFIX;
use crate::backend::storage::dreams::{memory_kind, op, trigger};
use crate::backend::storage::pollination_offers::Offer;

/// The most offers one answer holds.
pub(crate) const MAX_OFFERS: usize = 50;

/// An agent's name as the person knows it, or its id when it has none (an agent that was removed).
fn name_of(state: &AppState, id: &str) -> String {
    state.mstore.agent_def_get(id).ok().flatten().map(|d| d.name).filter(|n| !n.trim().is_empty()).unwrap_or_else(|| id.to_string())
}

fn row(state: &AppState, o: &Offer) -> Value {
    json!({
        "id": o.id,
        "source_agent": o.source_agent,
        "source_name": name_of(state, &o.source_agent),
        "receiver_agent": o.receiver_agent,
        "receiver_name": name_of(state, &o.receiver_agent),
        "source_note": o.source_note,
        "kind": o.kind,
        "intent": o.intent,
        "reason": o.reason,
        "text": o.text,
        "state": o.state,
        "outcome_reason": o.outcome_reason,
        "receipt": o.receipt,
        "receiver_dream_id": o.receiver_dream_id,
        "receiver_op_id": o.receiver_op_id,
        "pointer_dream_id": o.pointer_dream_id,
        "pointer_op_id": o.pointer_op_id,
        "created_at_ms": o.created_at_ms,
        "decided_at_ms": o.decided_at_ms,
        "expires_at_ms": o.expires_at_ms,
    })
}

/// The entries a lessons pass proposed for Global Memory (`memory::pollination_global`), newest first, at most `limit`: one row per
/// proposed entry with its Global dream's id and state, so the tab can say what waits for a person and what became of the rest.
/// Global dreams are paged newest-first with the `before` cursor until `limit` proposal rows are collected or the dreams run
/// out, so a newer dream that is not a proposal (a tidy pass) never pushes a waiting one out of the window.
fn proposals(state: &AppState, limit: usize) -> Result<Vec<Value>, String> {
    let mut rows = Vec::new();
    let mut before: Option<(i64, String)> = None;
    loop {
        let page = state
            .id_store
            .dream_list(
                Some(memory_kind::GLOBAL),
                None,
                before.as_ref().map(|(ms, id)| (*ms, id.as_str())),
                MAX_OFFERS,
            )
            .map_err(|e| format!("pollination: {e}"))?;
        let short_page = page.len() < MAX_OFFERS;
        let Some(last) = page.last() else { break };
        for d in page.iter().filter(|d| d.trigger_kind == trigger::LESSONS) {
            for o in state.id_store.dream_ops(&d.id).map_err(|e| format!("pollination: {e}"))?.iter() {
                if o.op != op::ADD || !o.filename.starts_with(ROUTED_PREFIX) {
                    continue;
                }
                rows.push(json!({
                    "dream_id": d.id,
                    "op_id": o.id,
                    "title": global_dream::title_of(&o.new_text).unwrap_or_default(),
                    "text": o.new_text,
                    "reason": o.reason,
                    "state": d.state,
                    "created_at_ms": d.created_at_ms,
                }));
            }
        }
        if rows.len() >= limit || short_page {
            break;
        }
        before = Some((last.created_at_ms, last.id.clone()));
    }
    rows.truncate(limit);
    Ok(rows)
}

/// The answer of `agent:memory:pollination`: `{ offers: [...], proposals: [...] }`, each the newest first, at most `limit` (and at
/// most `MAX_OFFERS`).
pub(crate) fn offers(state: &AppState, limit: Option<u32>) -> Result<Value, String> {
    let limit = limit.map_or(MAX_OFFERS, |l| (l as usize).clamp(1, MAX_OFFERS));
    let found = state.id_store.offers_recent(limit).map_err(|e| format!("pollination: {e}"))?;
    Ok(json!({ "offers": found.iter().map(|o| row(state, o)).collect::<Vec<_>>(), "proposals": proposals(state, limit)? }))
}

#[cfg(test)]
#[path = "tests/dream_pollination_tests.rs"]
mod tests;
