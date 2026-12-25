// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Shutting an agent down closes its block: the controller's queue and the pane's held messages go with it. What the
//! person typed that nothing had run goes to the agent's message box first, its unsent draft, which a pane opened on the
//! agent shows. What the pane holds in its own memory it writes there itself (`shutdown/return-unsent.ts`).

use crate::backend::obj::{meta_get_string, Block};
use crate::backend::storage::agent_input_history::INPUT_HISTORY_MAX_TEXT;
use crate::server::AppState;

/// Put what waits for the agent on `block_id` into its draft. Returns how many messages went there.
pub(crate) fn return_waiting_typed(state: &AppState, block_id: &str) -> usize {
    let Some(block) = state.mstore.get::<Block>(block_id).ok().flatten() else { return 0 };
    let agent_id = meta_get_string(&block.meta, "agentId", "");
    if agent_id.is_empty() {
        return 0;
    }
    let mut waiting = crate::server::held_input::held_texts(&block.meta);
    if let Some(ctrl) = crate::backend::blockcontroller::get_controller(block_id) {
        waiting.extend(ctrl.take_waiting_typed());
    }
    append_to_draft(state, block_id, &agent_id, waiting)
}

fn append_to_draft(state: &AppState, block_id: &str, agent_id: &str, waiting: Vec<String>) -> usize {
    if waiting.is_empty() {
        return 0;
    }
    let mut text = state.mstore.input_draft_get(agent_id).ok().flatten().unwrap_or_default();
    let mut added = 0;
    for words in &waiting {
        let joined = if text.trim().is_empty() { words.clone() } else { format!("{}\n\n{words}", text.trim_end()) };
        // A draft over the limit is not kept at all, so one message that doesn't fit is left out.
        if joined.len() <= INPUT_HISTORY_MAX_TEXT {
            text = joined;
            added += 1;
        }
    }
    match state.mstore.input_draft_set(agent_id, &text, agentmux_common::time::now_ms()) {
        Ok(true) => {
            tracing::info!(block_id, agent_id, added, waiting = waiting.len(), "shutdown: waiting messages are in the message box");
            added
        }
        Ok(false) => 0,
        Err(e) => {
            tracing::warn!(block_id, agent_id, error = %e, "shutdown: couldn't keep the waiting messages");
            0
        }
    }
}
