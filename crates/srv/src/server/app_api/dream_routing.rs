// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The second destination of a lesson, as a lessons pass is set up for it (docs/specs/SPEC_POLLINATION_BETWEEN_AGENTS_AND_RETIRING_LOST_ONES_2026_12_14.md
//! §3.5): whether the pass may propose an entry for Global Memory, and the titles a proposal must not repeat. What it proposes is
//! held to the rules and put in front of a person by `memory::pollination_global`.

use super::dream_run::Settings;
use super::AppState;
use crate::backend::memory::global_dream;
use crate::backend::storage::dreams::{memory_kind, op, state as dstate, Dream};

/// The most Global dreams read for the proposals waiting in them.
const WAITING_LIMIT: usize = 50;

/// Whether this pass may propose entries for Global Memory, and the titles it must not repeat (those Global Memory has and those
/// already proposed and waiting for a person). Only a lessons pass of an agent's memory with Pollination on may; one whose titles
/// cannot be read may not, so a lesson is never proposed blind.
pub(super) fn route(state: &AppState, settings: &Settings, dream: &Dream, lessons: bool) -> (bool, Vec<String>) {
    if !(settings.pollination && lessons && dream.memory_kind == memory_kind::PERSONAL && !dream.agent_id.is_empty()) {
        return (false, Vec::new());
    }
    match titles(state) {
        Ok(titles) => (true, titles),
        Err(e) => {
            tracing::debug!("dream.route: no proposals for Global Memory this pass: {e}");
            (false, Vec::new())
        }
    }
}

fn titles(state: &AppState) -> Result<Vec<String>, String> {
    let mut titles: Vec<String> =
        state.id_store.bundle_list_global().map_err(|e| format!("store: {e}"))?.into_iter().map(|b| b.name).collect();
    let waiting = state.id_store.dream_list(Some(memory_kind::GLOBAL), None, None, WAITING_LIMIT).map_err(|e| format!("store: {e}"))?;
    for d in waiting.iter().filter(|d| d.state == dstate::READY) {
        for o in state.id_store.dream_ops(&d.id).map_err(|e| format!("store: {e}"))?.iter().filter(|o| o.op == op::ADD) {
            if let Some(title) = global_dream::title_of(&o.new_text) {
                titles.push(title.to_string());
            }
        }
    }
    Ok(titles)
}

#[cfg(test)]
#[path = "tests/dream_routing_tests.rs"]
mod tests;
