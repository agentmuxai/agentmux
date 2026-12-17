// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What the Pollination tab of the Mind pane shows (docs/specs/SPEC_POLLINATION_BETWEEN_AGENTS_AND_RETIRING_LOST_ONES_2026_12_14.md
//! §7): the offers between agents, newest first, each with who made it and who got it, what became of it, and the passes whose
//! operations carried it out, so the tab can open them and undo them where Dreams does. It only reads the record.

use serde_json::{json, Value};

use super::AppState;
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

/// The answer of `agent:memory:pollination`: `{ offers: [...] }`, the newest first, at most `limit` (and at most `MAX_OFFERS`).
pub(crate) fn offers(state: &AppState, limit: Option<u32>) -> Result<Value, String> {
    let limit = limit.map_or(MAX_OFFERS, |l| (l as usize).clamp(1, MAX_OFFERS));
    let found = state.id_store.offers_recent(limit).map_err(|e| format!("pollination: {e}"))?;
    Ok(json!({ "offers": found.iter().map(|o| row(state, o)).collect::<Vec<_>>() }))
}

#[cfg(test)]
#[path = "tests/dream_pollination_tests.rs"]
mod tests;
