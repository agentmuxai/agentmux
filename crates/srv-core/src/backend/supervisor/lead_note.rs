// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What the Supervisor tells an agent's lead: that it could not judge it (a run of turns that ended with no verdict means
//! the agent stopped as usual, and nobody was told; the count is per agent and in memory, the note goes out once per run),
//! and that reminders of one of its initiatives have stopped.

use std::collections::HashMap;

use crate::backend::obj::{self, Block};
use crate::backend::storage::store::Store;

/// Turns in a row with no verdict, per pane, before the lead is told.
pub const TELL_AFTER: u32 = 2;

/// The agent that hears of it when the agent has no lead of its own.
const FALLBACK_AGENT: &str = "agenty";

/// Runs of judgements that gave no verdict, per pane.
#[derive(Debug, Default)]
pub struct Streaks {
    by_pane: HashMap<String, u32>,
}

impl Streaks {
    /// Count a judgement of `pane`: a verdict ends its run, none extends it. True exactly once per run, at the judgement that
    /// makes it [`TELL_AFTER`] long.
    pub fn note(&mut self, pane: &str, gave_verdict: bool) -> bool {
        if gave_verdict {
            self.by_pane.remove(pane);
            return false;
        }
        let count = self.by_pane.entry(pane.to_string()).or_insert(0);
        *count += 1;
        *count == TELL_AFTER
    }
}

/// What the lead is told: who, how many turns, and why the last one was not judged.
pub fn note_text(agent: &str, why: &str) -> String {
    let why = why.split_whitespace().collect::<Vec<_>>().join(" ");
    let why = if why.is_empty() { "no reason was given".to_string() } else { why };
    format!(
        "The Supervisor could not judge {agent}'s last {TELL_AFTER} turns, so it stopped as usual and nothing continued it. The last reason: {why} \
         (Supervisor decisions with agent {agent} lists the rest.)"
    )
}

/// Tell the lead of `block`'s agent, or AgentY when it has none. Best effort: a failure is a log line.
pub fn tell(mstore: &Store, block: &Block, why: &str) {
    use crate::backend::quiet_watch;
    let def_id = obj::meta_get_string(&block.meta, "agentId", "");
    let name = mstore.agent_def_get(&def_id).ok().flatten().map(|d| d.name).filter(|n| !n.is_empty()).unwrap_or_else(|| def_id.clone());
    let mut panes = quiet_watch::watcher_panes(mstore, &def_id, &[]);
    if panes.is_empty() {
        panes = fallback_panes(mstore, &def_id);
    }
    if panes.is_empty() {
        tracing::info!(target: "supervisor", agent = %name, "supervisor: no lead is open to tell that its turns were not judged");
        return;
    }
    deliver(panes, &name, &note_text(&name, why));
}

/// Tell the lead of `block`'s agent that reminders of one of its initiatives have stopped. Nobody when it has no lead open:
/// its chip and the initiatives panel say it.
pub fn tell_reminders_stopped(mstore: &Store, block: &Block, initiative: &str) {
    let def_id = obj::meta_get_string(&block.meta, "agentId", "");
    let name = mstore.agent_def_get(&def_id).ok().flatten().map(|d| d.name).filter(|n| !n.is_empty()).unwrap_or_else(|| def_id.clone());
    deliver(crate::backend::quiet_watch::watcher_panes(mstore, &def_id, &[]), &name, &stopped_text(&name, initiative));
}

fn stopped_text(agent: &str, initiative: &str) -> String {
    let initiative = super::initiative::plain(initiative);
    format!("Reminders of {agent}'s initiative \"{initiative}\" have stopped: the last two led to no work. Changing or resuming it starts them again.")
}

fn deliver(panes: Vec<String>, agent: &str, text: &str) {
    let text = format!("[AgentMux] {}", crate::backend::reactive::sanitize::quote_in_system_note(text));
    for pane in panes {
        let Some(target) = crate::backend::worker_notes::note_target(&pane) else { continue };
        if let Err(e) = crate::backend::reactive::get_global_handler().deliver_system_note(&target, &text) {
            tracing::warn!(target: "supervisor", agent = %agent, error = %e, "supervisor: could not send the lead a note");
        }
    }
}

/// The open pane of the fallback agent, when `def_id` is not that agent itself.
fn fallback_panes(mstore: &Store, def_id: &str) -> Vec<String> {
    let Some(fallback) = mstore.agent_def_list().ok().and_then(|defs| defs.into_iter().find(|d| d.slug.eq_ignore_ascii_case(FALLBACK_AGENT))) else {
        return Vec::new();
    };
    if fallback.id == def_id {
        return Vec::new();
    }
    crate::backend::worker_notes::live_panes_of(mstore, &fallback.id).into_iter().take(1).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lead_is_told_once_at_the_second_turn_in_a_row_and_again_after_a_verdict() {
        let mut streaks = Streaks::default();
        assert!(!streaks.note("p", false), "the first");
        assert!(streaks.note("p", false), "the second: tell");
        assert!(!streaks.note("p", false), "the third: already told");
        assert!(!streaks.note("p", true), "a verdict ends the run");
        assert!(!streaks.note("p", false));
        assert!(streaks.note("p", false), "a new run tells again");
    }

    #[test]
    fn each_pane_has_its_own_run() {
        let mut streaks = Streaks::default();
        assert!(!streaks.note("a", false));
        assert!(!streaks.note("b", false));
        assert!(streaks.note("a", false));
        assert!(!streaks.note("b", true));
    }

    #[test]
    fn the_note_names_the_agent_and_the_reason() {
        let text = note_text("Loap", "the judge's call failed:   ambient CLI exited with status exit code: 1");
        assert!(text.starts_with("The Supervisor could not judge Loap's last 2 turns"), "{text}");
        assert!(text.contains("the judge's call failed: ambient CLI exited with status exit code: 1"), "{text}");
        assert!(note_text("Loap", "").contains("no reason was given"));
    }
}
