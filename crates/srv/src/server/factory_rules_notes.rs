// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Tells a running agent when its factory rules change (`docs/specs/SPEC_FACTORY_RULES_2026_12_24.md` section 4): a new
//! seat, someone new answering to it, or a new lead. A seat has several writers (the app, the `Agents` tool, another
//! AgentMux on this computer, a spawn), so this compares what each agent would be told now with what it was last,
//! on [`super::startup_refresh`]'s checks. The note waits for the agent's next message and starts no turn.
//!
//! It also adds the rules' reminder to the answer of a message sent past the sender's lead (section 5).

use std::collections::{BTreeMap, HashSet};
use std::sync::{LazyLock, Mutex};

use crate::backend::global_recipient::Recipient;
use crate::backend::obj::{self, Block};
use crate::server::AppState;

/// The held note's key when the rules themselves changed, and when only the line naming the seat did: a later note of
/// the same kind replaces the earlier one, and a line never replaces the whole text.
const RULES_KEY: &str = "factory-rules-changed";
const SEAT_KEY: &str = "factory-seat-changed";

/// Who has been reminded about writing to whom: once is enough.
static REMINDED: LazyLock<Mutex<HashSet<(String, String)>>> = LazyLock::new(Default::default);

/// How long after a message writing back to its sender counts as answering it.
const HEARD_FOR_MS: u64 = 24 * 60 * 60 * 1000;

/// Who has written to whom lately, from the deliveries srv has on record.
fn heard(state: &AppState) -> Vec<(String, String)> {
    let since = (agentmux_common::time::now_ms() as u64).saturating_sub(HEARD_FOR_MS);
    let log = state.reactive_handler.get_audit_log(usize::MAX);
    log.into_iter().filter(|e| e.success && e.timestamp >= since).filter_map(|e| Some((e.source_agent?, e.target_agent))).collect()
}

/// Adds `reminder` to `answer` when the message an agent just sent, and srv took, went past the agent's lead.
/// `answers` is whether the message names the one it answers.
pub(super) fn on_send(state: &AppState, sender_uid: &str, recipient: &str, answers: bool, answer: &mut serde_json::Value) {
    let took = ["success", "held"].iter().any(|key| answer.get(key).and_then(serde_json::Value::as_bool) == Some(true));
    if sender_uid.is_empty() || !took {
        return;
    }
    let heard = heard(state);
    let sent = crate::backend::factory_reminders::Sent { from: sender_uid, to: recipient, answers, heard: &heard };
    let Some(line) = crate::backend::factory_reminders::on_message(&state.mstore, &sent) else { return };
    let pair = (sender_uid.to_string(), recipient.to_ascii_lowercase());
    if REMINDED.lock().unwrap_or_else(|e| e.into_inner()).insert(pair) {
        answer["reminder"] = serde_json::json!(line);
    }
}

/// What each running agent was told at the last check, `""` for no rules.
#[derive(Debug, Clone, Default)]
pub(super) struct Watch {
    seen: BTreeMap<String, String>,
}

/// One agent's change: the key its note waits under, and the note.
#[derive(Debug, PartialEq, Eq)]
struct Change {
    agent: String,
    key: &'static str,
    note: String,
}

impl Watch {
    /// Sends each running agent whose rules changed its note. `true` when any did.
    pub(super) fn check(&mut self, state: &AppState, panes: &[String]) -> bool {
        let running: Vec<(String, String)> = panes
            .iter()
            .filter(|block_id| crate::backend::blockcontroller::get_controller(block_id).is_some())
            .filter_map(|block_id| {
                let block = state.mstore.get::<Block>(block_id).ok().flatten()?;
                let agent = obj::meta_get_string(&block.meta, "agentId", "");
                (!agent.is_empty()).then(|| (agent, block_id.clone()))
            })
            .collect();
        let agents: Vec<(&str, bool)> = running
            .iter()
            .map(|(agent, _)| (agent.as_str(), !Recipient::for_agent_id(&state.mstore, agent).is_limited()))
            .collect();
        let Some(now) = crate::backend::factory_rules::blocks_for(&state.mstore, &agents) else { return false };
        let changes = self.changes(now);
        for change in &changes {
            for (_, block_id) in running.iter().filter(|(agent, _)| *agent == change.agent) {
                crate::backend::blockcontroller::system_note_into_turn_or_hold(block_id, change.key, &change.note);
            }
        }
        !changes.is_empty()
    }

    /// The notes `now` calls for. An agent seen for the first time is not told: it was launched with what it has.
    fn changes(&mut self, now: BTreeMap<String, String>) -> Vec<Change> {
        let changes = now
            .iter()
            .filter_map(|(agent, after)| {
                let before = self.seen.get(agent).filter(|before| *before != after)?;
                let (key, note) = note_for(before, after);
                Some(Change { agent: agent.clone(), key, note })
            })
            .collect();
        self.seen = now;
        changes
    }
}

fn note_for(before: &str, after: &str) -> (&'static str, String) {
    if after.is_empty() {
        return (RULES_KEY, "[AgentMux] No agent here has a seat now, so the factory rules you were given no longer apply.".to_string());
    }
    // The seat line is the last paragraph.
    let parts = |block: &str| block.rsplit_once("\n\n").map(|(rules, line)| (rules.to_string(), line.to_string()));
    match (parts(before), parts(after)) {
        (Some((old, _)), Some((new, line))) if old == new => (SEAT_KEY, format!("[AgentMux] Your seat changed. {line}")),
        _ => (RULES_KEY, format!("[AgentMux] Your factory rules changed. They are now:\n\n{after}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now(agents: &[(&str, &str)]) -> BTreeMap<String, String> {
        agents.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
    }

    #[test]
    fn an_agent_is_told_only_of_a_change_to_what_it_was_told() {
        let mut watch = Watch::default();
        assert!(watch.changes(now(&[("a", "")])).is_empty(), "first sight");
        assert!(watch.changes(now(&[("a", ""), ("b", "rules\n\nline")])).is_empty(), "b is new here, a has not changed");

        let got = watch.changes(now(&[("a", "rules\n\nline"), ("b", "rules\n\nline")]));
        assert_eq!(got.len(), 1);
        assert_eq!((got[0].agent.as_str(), got[0].key), ("a", RULES_KEY));
        assert!(got[0].note.ends_with("They are now:\n\nrules\n\nline"), "{}", got[0].note);
    }

    #[test]
    fn someone_new_answering_to_an_agent_is_one_line() {
        let (key, note) = note_for("rules\n\nNo one answers to you.", "rules\n\n**Ren** answers to you.");
        assert_eq!((key, note.as_str()), (SEAT_KEY, "[AgentMux] Your seat changed. **Ren** answers to you."));
    }

    #[test]
    fn the_rules_going_away_is_said() {
        let (key, note) = note_for("rules\n\nline", "");
        assert_eq!(key, RULES_KEY);
        assert!(note.contains("no longer apply"), "{note}");
    }
}
