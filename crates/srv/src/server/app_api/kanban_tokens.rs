// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The card's `tokens.not_measured` (docs/specs/SPEC_TOKEN_ANALYSIS_PER_KANBAN_TASK_2026_11_22.md section 4.8): the
//! agents that held a task whose provider reports no usage srv reads, so a figure that leaves them out is not taken
//! for the whole. It needs the agent definitions, which the board's own store does not have, so the Kanban answer
//! adds it.

use std::collections::HashMap;

use crate::backend::storage::store::Store;
use crate::backend::storage::work_board::BoardTask;
use crate::backend::storage::work_tokens::is_measured;

/// Name, for each task whose tally is on the card, the agents that held it and whose tokens are not counted: by
/// display name, once each, in the order they took it. A holder whose definition is gone is not named (nothing says
/// what it ran on).
pub(super) fn mark_not_measured(work: &Store, defs: &Store, tasks: &mut [BoardTask]) {
    let ids: Vec<String> = tasks.iter().filter(|t| t.card.tokens.is_some()).map(|t| t.item.id.clone()).collect();
    let Ok(holders) = work.work_holders(&ids) else { return };
    if holders.is_empty() {
        return;
    }
    let by_slug: HashMap<String, (String, bool)> = defs
        .agent_def_list()
        .unwrap_or_default()
        .into_iter()
        .map(|d| (d.slug.to_lowercase(), (if d.name.trim().is_empty() { d.slug.clone() } else { d.name.clone() }, is_measured(&d.provider, &d.agent_type))))
        .collect();
    for t in tasks {
        let Some(tokens) = t.card.tokens.as_mut() else { continue };
        let mut names: Vec<String> = Vec::new();
        for holder in holders.get(&t.item.id).into_iter().flatten() {
            if let Some((name, false)) = by_slug.get(&holder.to_lowercase()) {
                if !names.contains(name) {
                    names.push(name.clone());
                }
            }
        }
        tokens.not_measured = (!names.is_empty()).then_some(names);
    }
}
