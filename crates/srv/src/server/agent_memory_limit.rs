// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! An agent whose processes reach their memory limit, told so.
//!
//! The limit (`agent:jobmemorylimitgb`, see `process_tracker::memory_limit`) ends or refuses memory to a
//! process inside the agent's own tree. What the agent sees is "memory allocation of 36864 bytes failed" or
//! a process that died with no message; the reason used to be only in srv's log, and it cost an agent hours.
//! When the process tracker reports that an agent's tree reached the limit (once an hour per agent, and
//! again only when the peak has grown), this sends the agent an `[AgentMux]` note that says so, names the
//! setting, and says a change applies at its next start, and puts the same fact as a line in its pane for
//! the person.

use std::sync::Arc;

use crate::backend::obj::{self, Block};
use crate::backend::prompt_events::NoticeView;
use crate::backend::mps_events::AgentNotice;
use crate::backend::process_tracker::memory_limit::SETTING_AGENT_JOB_MEMORY_LIMIT_GB;

const GB: f64 = 1024.0 * 1024.0 * 1024.0;

fn gb(bytes: u64) -> String {
    format!("{:.1}", bytes as f64 / GB)
}

/// The note the agent gets.
fn note_text(peak: u64, limit: u64) -> String {
    format!(
        "[AgentMux] The processes you started reached this agent's memory limit ({} GB; peak {} GB), so a build or test was refused memory or ended. \
         An error like \"memory allocation failed\", or a process that dies with no message, is this, not a bug in the code. \
         The limit is the `{SETTING_AGENT_JOB_MEMORY_LIMIT_GB}` setting (a number of GB; 0 turns it off). A change takes effect when you next start, not in this session, \
         so until then run fewer jobs at once (for cargo, `-j 2`) or ask the person to raise it.",
        gb(limit),
        gb(peak)
    )
}

/// The line in the agent's pane.
fn headline(agent: &str, peak: u64, limit: u64) -> String {
    format!(
        "{agent}'s processes reached their memory limit ({} of {} GB): builds and tests may fail with out-of-memory errors. Raise `{SETTING_AGENT_JOB_MEMORY_LIMIT_GB}` in Settings; it applies when the agent next starts.",
        gb(peak),
        gb(limit)
    )
}

/// The agent on `block_id`: its slug, or `None` when the stores don't know it.
fn agent_slug(state: &super::AppState, block_id: &str) -> Option<String> {
    let block = state.mstore.get::<Block>(block_id).ok().flatten()?;
    let def_id = obj::meta_get_string(&block.meta, "agentId", "");
    state.mstore.agent_def_get(&def_id).ok().flatten().map(|d| d.slug)
}

fn tell(state: &super::AppState, block_id: &str, peak: u64, limit: u64) {
    let slug = agent_slug(state, block_id).unwrap_or_else(|| "The agent".to_string());
    let now = agentmux_common::time::now_ms();
    let view = NoticeView {
        id: uuid::Uuid::new_v4().to_string(),
        kind: "memorylimit",
        block_id: block_id.to_string(),
        agent: slug.clone(),
        headline: headline(&slug, peak, limit),
        body: String::new(),
        quote: String::new(),
        always_label: String::new(),
        deadline_ms: 0,
        opened_ms: now,
        status: "line",
        outcome: String::new(),
    };
    state.broker.publish_event::<AgentNotice>(&view, vec![], 32);
    let Some(target) = super::agent_cancelled::note_target(state, block_id) else { return };
    match state.reactive_handler.deliver_system_note(&target, &note_text(peak, limit)) {
        Ok(()) => tracing::info!(block_id, agent = %slug, "memory limit: told the agent"),
        Err(e) => tracing::warn!(block_id, "memory limit: could not tell the agent: {e}"),
    }
}

/// Start telling agents. Called once, from `agent_lifecycle::install`. The tracker's hook runs on its poll
/// task, so it only hands the hit to a task of its own.
pub(crate) fn install(state: &super::AppState) {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<(String, u64, u64)>();
    state.process_tracker.set_memory_limit_hook(Arc::new(move |block_id: &str, peak: u64, limit: u64| {
        let _ = tx.send((block_id.to_string(), peak, limit));
    }));
    let state = state.clone();
    tokio::spawn(async move {
        while let Some((block_id, peak, limit)) = rx.recv().await {
            let state = state.clone();
            let _ = tokio::task::spawn_blocking(move || tell(&state, &block_id, peak, limit)).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const G: u64 = 1024 * 1024 * 1024;

    #[test]
    fn the_note_names_the_limit_the_setting_and_when_a_change_applies() {
        let note = note_text(11 * G, 11 * G);
        assert!(note.starts_with("[AgentMux] "), "{note}");
        assert!(note.contains("11.0 GB"), "{note}");
        assert!(note.contains("`agent:jobmemorylimitgb`"), "{note}");
        assert!(note.contains("next start"), "{note}");
    }

    #[test]
    fn the_pane_line_names_the_agent_the_numbers_and_the_setting() {
        let line = headline("Posa", 17 * G + G / 2, 18 * G);
        assert!(line.starts_with("Posa's processes"), "{line}");
        assert!(line.contains("17.5 of 18.0 GB"), "{line}");
        assert!(line.contains("agent:jobmemorylimitgb"), "{line}");
    }
}
