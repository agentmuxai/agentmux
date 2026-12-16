// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A task carries the mark of the agent that filed it (docs/specs/SPEC_SENSITIVE_JEKT_TURN_GATE_2026_11_26.md section 6): the text of a task
//! reaches the agent that starts or claims it as input, so when the agent that filed or assigned it was waiting for the person, the agent it
//! reaches waits for the same person, with the same root. A task the person starts in the Kanban carries nothing: that is the person speaking.

use super::caller::Caller;
use super::AppState;
use crate::backend::turn_gate_send;

/// The block of the agent a caller's token names, and its name.
fn agent_of(state: &AppState, uid: &str) -> Option<(String, String)> {
    let block = super::availability_view::block_of_uid(state.reactive_handler, uid)?;
    let name = state.mstore.agent_names_by_id(uid).ok().flatten().map(|row| row.slug).unwrap_or_default();
    Some((block, name))
}

/// Who filed or assigned a task: remembered once, for the tasks one request makes.
pub(super) struct TaskFiler(Option<(String, String)>);

impl TaskFiler {
    /// The agent a request's token names, if any.
    pub(super) fn of_caller(state: &AppState, caller: Option<&Caller>) -> Self {
        Self(caller.and_then(Caller::uid).and_then(|uid| agent_of(state, uid)))
    }

    /// The agent that made a Kanban move, by its token's uid when the request proved it, else by its name; none for the person.
    pub(super) fn of_actor(state: &AppState, who: &Who) -> Self {
        Self(who.agent(state))
    }

    /// The task `task_id` was filed or assigned by this agent: when it needs the person, whoever the task reaches does too.
    pub(super) fn remember(&self, task_id: &str) {
        if let Some((block, name)) = &self.0 {
            turn_gate_send::note_task(task_id, block, name, agentmux_common::time::now_ms_u64());
        }
    }

    /// [`Self::remember`] for the tasks a filing answered with: its `id` and, for a spec and its build, `build_id`.
    pub(super) fn remember_filed(&self, answer: &serde_json::Value) {
        for key in ["id", "build_id"] {
            if let Some(id) = answer.get(key).and_then(serde_json::Value::as_str) {
                self.remember(id);
            }
        }
    }
}

/// Who makes a Kanban move.
pub(super) struct Who<'a> {
    pub is_operator: bool,
    pub uid: &'a str,
    pub name: &'a str,
}

impl Who<'_> {
    fn agent(&self, state: &AppState) -> Option<(String, String)> {
        if self.is_operator {
            return None;
        }
        if !self.uid.is_empty() {
            return agent_of(state, self.uid);
        }
        state.reactive_handler.get_agent(self.name).map(|reg| (reg.block_id, self.name.to_string()))
    }
}

/// A task was started on the agent in `block_id`. The person starting it in the Kanban speaks to the agent, which lifts a mark rather than
/// carrying one; an agent starting it carries its own mark, and a task a marked agent filed carries that.
pub(super) fn started(state: &AppState, task_id: &str, who: &Who, block_id: &str) {
    if who.is_operator {
        return;
    }
    let by = who.agent(state);
    turn_gate_send::task_reached(task_id, block_id, by.as_ref().map(|(block, _)| block.as_str()), who.name, agentmux_common::time::now_ms_u64());
}

/// The agent a caller's token names claimed the task `task_id`, and its text came back as the answer.
pub(super) fn claimed(state: &AppState, caller: Option<&Caller>, task_id: &str) {
    if let Some((block, _)) = caller.and_then(Caller::uid).and_then(|uid| agent_of(state, uid)) {
        turn_gate_send::task_reached(task_id, &block, None, "", agentmux_common::time::now_ms_u64());
    }
}

#[cfg(test)]
#[path = "tests/turn_gate_tasks_tests.rs"]
mod tests;
