// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Tells an agent that was started again which of its programs still run. A Claude CLI that resumes a conversation tells
//! the model that each background command the CLI before it had not seen end is `stopped`, also one that goes on, and the
//! agent may then start a second dev server beside the first. So the first message to each new process of the agent
//! carries a note with what does run. Nothing is said when nothing runs, and no turn is started for it.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

use crate::backend::blockcontroller::{get_controller, STATUS_RUNNING};
use crate::backend::reactive::{held_notes, sanitize::quote_in_system_note};
use crate::server::AppState;

const NOTE_KEY: &str = "left-running";
/// The most programs the note names, and how much of each name.
const NAMES: usize = 8;
const NAME_CHARS: usize = 80;

/// The process an agent's message goes to, told apart by when it was spawned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Process {
    Runs(i64),
    /// None runs: the message starts the one after this (`None`: the pane has had none, or has a new one for each turn).
    After(Option<i64>),
}

/// The process each pane's last message went to.
static TOLD: LazyLock<Mutex<HashMap<String, Process>>> = LazyLock::new(Default::default);

/// Whether a message to `now` is the first one that process gets, after one to `last`.
fn is_first(last: Option<Process>, now: Process) -> bool {
    match (last, now) {
        // The last message started it.
        (Some(Process::After(_)), Process::Runs(_)) => false,
        _ => last != Some(now),
    }
}

/// Runs as a message is about to be given to the agent in `block_id`. BLOCKING.
pub(super) fn before_message(state: &AppState, block_id: &str) {
    let status = get_controller(block_id).map(|c| c.get_runtime_status());
    let spawned = status.as_ref().and_then(|s| s.spawn_ts_ms);
    let now = match spawned {
        Some(at) if status.is_some_and(|s| s.shellprocstatus == STATUS_RUNNING) => Process::Runs(at),
        _ => Process::After(spawned),
    };
    let last = TOLD.lock().unwrap_or_else(|e| e.into_inner()).insert(block_id.to_string(), now);
    // One that is still held is looked up again: the message it was for did not take it.
    if !is_first(last, now) && !held_notes::holds(block_id, NOTE_KEY) {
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
    use super::{is_first, Process::*};

    #[test]
    fn each_process_of_an_agent_is_told_once() {
        // Resumed before the message, and the next message.
        assert!(is_first(None, Runs(1)));
        assert!(!is_first(Some(Runs(1)), Runs(1)));
        // Stopped, then a message that starts it, and the next message.
        assert!(is_first(Some(Runs(1)), After(Some(1))));
        assert!(!is_first(Some(After(Some(1))), Runs(2)));
        // Stopped once more.
        assert!(is_first(Some(Runs(2)), After(Some(2))));
        // An agent with a new process for each turn.
        assert!(!is_first(Some(After(None)), After(None)));
    }
}
