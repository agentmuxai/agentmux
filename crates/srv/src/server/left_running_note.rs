// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Tells an agent that was started again which of its programs still run. A Claude CLI that resumes a conversation tells
//! the model that each background command the CLI before it had not seen end is `stopped`, also one that goes on, and the
//! agent may then start a second dev server beside the first. So the first message to each new process of the agent
//! carries a note with what does run. Nothing is said when nothing runs, and no turn is started for it.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex, Weak};

use crate::backend::blockcontroller::{get_controller, health::TurnActivityTracker, STATUS_RUNNING};
use crate::backend::reactive::{held_notes, sanitize::quote_in_system_note};
use crate::server::AppState;

const NOTE_KEY: &str = "left-running";
/// The most programs the note names, and how much of each name.
const NAMES: usize = 8;
const NAME_CHARS: usize = 80;

/// The process a message goes to.
struct Process {
    /// Whose it is: an agent has a new tracker each time it is opened. Held weakly, so that its address is not used again.
    agent: Weak<TurnActivityTracker>,
    /// Which of its processes; when none runs, the next one, which the message starts.
    nth: u64,
}

impl Process {
    fn of(agent: &Arc<TurnActivityTracker>, runs: bool) -> Self {
        Process { agent: Arc::downgrade(agent), nth: agent.spawns() + u64::from(!runs) }
    }

    /// Whether a message to it is the first it gets, after one to `last`.
    fn is_new(&self, last: Option<&Process>) -> bool {
        !last.is_some_and(|last| last.agent.ptr_eq(&self.agent) && self.nth <= last.nth)
    }
}

/// The newest process of each pane that has been given a message.
static TOLD: LazyLock<Mutex<HashMap<String, Process>>> = LazyLock::new(Default::default);

/// Runs as a message is about to be given to the agent in `block_id`. BLOCKING.
pub(super) fn before_message(state: &AppState, block_id: &str) {
    let Some(ctrl) = get_controller(block_id) else { return };
    let Some(agent) = ctrl.turn_tracker() else { return };
    let now = Process::of(&agent, ctrl.get_runtime_status().shellprocstatus == STATUS_RUNNING);
    let is_new = {
        let mut told = TOLD.lock().unwrap_or_else(|e| e.into_inner());
        let is_new = now.is_new(told.get(block_id));
        if is_new {
            told.retain(|_, process| process.agent.strong_count() > 0);
            told.insert(block_id.to_string(), now);
        }
        is_new
    };
    // One that is still held is looked up again: the message it was for did not take it.
    if !is_new && !held_notes::holds(block_id, NOTE_KEY) {
        return;
    }
    match note_for(&super::left_running::seen_running(state, block_id)) {
        Some(note) => held_notes::hold(block_id, NOTE_KEY, &note),
        None => held_notes::forget_key(block_id, NOTE_KEY),
    }
}

fn note_for(programs: &[String]) -> Option<String> {
    if programs.is_empty() {
        return None;
    }
    let named = |name: &String| format!("\"{}\"", quote_in_system_note(name).chars().take(NAME_CHARS).collect::<String>());
    let mut names: Vec<String> = programs.iter().take(NAMES).map(named).collect();
    if programs.len() > NAMES {
        names.push(format!("and {} more", programs.len() - NAMES));
    }
    Some(format!(
        "[AgentMux] Still running from before you were started again: {}. This holds even if you were told that a background \
         command of yours stopped or didn't finish. Check before you start one of them a second time.",
        names.join(", ")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_process_of_an_agent_is_told_once() {
        let mut last = None;
        let mut is_told = |agent: &Arc<TurnActivityTracker>, runs: bool| {
            let now = Process::of(agent, runs);
            let is_new = now.is_new(last.as_ref());
            if is_new {
                last = Some(now);
            }
            is_new
        };
        let opened = || Arc::new(TurnActivityTracker::new("block-told-once".into()));

        let agent = opened();
        assert!(is_told(&agent, false), "the message that starts it");
        agent.note_spawned();
        assert!(!is_told(&agent, true), "the next one");
        agent.note_spawned();
        assert!(is_told(&agent, true), "started again without a message");
        assert!(is_told(&agent, false), "stopped, and started by a message");
        agent.note_spawned();
        assert!(!is_told(&agent, true));

        // Opened again, with a process before the first message.
        let again = opened();
        again.note_spawned();
        assert!(is_told(&again, true));
        assert!(!is_told(&again, true));

        // An agent with a new process for each turn.
        let per_turn = opened();
        assert!(is_told(&per_turn, false));
        per_turn.note_turn_spawned(None, false);
        assert!(!is_told(&per_turn, false));
    }
}
