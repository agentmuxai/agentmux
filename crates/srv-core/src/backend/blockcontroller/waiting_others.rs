// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What others sent an agent (another agent, a schedule, AgentMux itself) that still waits in its controller's queue. When the
//! agent leaves that pane (`server::agent_move_here`) the queue ends, so these are taken out first
//! (`Controller::take_waiting_others`) and carried here until the agent has them in the pane it went to: in their order, each
//! once, with the marker they came with. Nobody typed them, so they never go to the message box.
//!
//! In memory, as the queue they come from is. One that finds nobody to take it stays for [`KEEP_MS`].

use std::collections::{HashMap, VecDeque};
use std::sync::{LazyLock, Mutex, MutexGuard};

use super::waiting_typed::typed_words;
use crate::backend::message_origin::{MessageOrigin, RecordOrigin};

/// How long a message is carried for an agent that can't take it: as long as one is held for an agent that isn't running.
pub const KEEP_MS: i64 = agentmux_common::jekt_windows::HELD_TTL_MS;

#[derive(Clone, Debug, PartialEq)]
pub struct WaitingOther {
    /// The message as the agent would have been given it, without the notes srv appended.
    pub text: String,
    pub origin: MessageOrigin,
    /// srv's notes that went with it, with their keys: held again for the agent's next message.
    pub notes: Vec<(String, String)>,
    /// The transcript has it already: it was written there when it was queued.
    pub recorded: bool,
    /// The sender's expiry.
    pub expires_at_ms: Option<i64>,
}

impl WaitingOther {
    /// `message` as it waits in a queue, unless the person typed it. `None` too without a `record`: whose it is can't be told.
    pub(crate) fn of(message: &str, record: Option<&RecordOrigin>, recorded: bool) -> Option<Self> {
        let record = record.filter(|r| typed_words(message, &r.notes, Some(&r.origin)).is_none())?;
        let appended = format!("\n\n{}", record.notes.join("\n"));
        let text = message.strip_suffix(&appended).filter(|_| !record.notes.is_empty()).unwrap_or(message).to_string();
        // A queue that keeps no keys: a note is its own.
        let notes = record.notes.iter().map(|note| (note.clone(), note.clone())).collect();
        Some(Self { text, origin: record.origin.clone(), notes, recorded: recorded || record.resend, expires_at_ms: None })
    }

    fn from_person_in(&self, person_ids: &[String]) -> bool {
        RecordOrigin::new(self.origin.clone()).from_other_person_in(person_ids)
    }
}

struct Carried {
    message: WaitingOther,
    since_ms: i64,
}

static CARRIED: LazyLock<Mutex<HashMap<String, VecDeque<Carried>>>> = LazyLock::new(Default::default);

fn carried() -> MutexGuard<'static, HashMap<String, VecDeque<Carried>>> {
    CARRIED.lock().unwrap_or_else(|e| e.into_inner())
}

/// Carry `messages` for `agent`, behind what is carried for it already.
pub fn carry(agent: &str, messages: Vec<WaitingOther>, now_ms: i64) {
    if agent.is_empty() || messages.is_empty() {
        return;
    }
    tracing::info!(agent, messages = messages.len(), "messages from others that waited for the agent go with it");
    carried().entry(agent.to_string()).or_default().extend(messages.into_iter().map(|message| Carried { message, since_ms: now_ms }));
}

/// The first message carried for `agent`. It stays until [`given`]; one whose time has passed is dropped.
pub fn next_for(agent: &str, now_ms: i64) -> Option<WaitingOther> {
    let mut all = carried();
    let queue = all.get_mut(agent)?;
    queue.retain(|c| {
        let over = now_ms - c.since_ms >= KEEP_MS || c.message.expires_at_ms.is_some_and(|at| at <= now_ms);
        if over {
            tracing::warn!(agent, msg_id = ?c.message.origin.msg_id, "a message that went with the agent was not delivered in its time; dropped");
        }
        !over
    });
    let first = queue.front().map(|c| c.message.clone());
    if first.is_none() {
        all.remove(agent);
    }
    first
}

/// The agent has `message`, the one [`next_for`] gave.
pub fn given(agent: &str, message: &WaitingOther) {
    let mut all = carried();
    let Some(queue) = all.get_mut(agent) else { return };
    if queue.front().is_some_and(|c| c.message == *message) {
        queue.pop_front();
    }
    if queue.is_empty() {
        all.remove(agent);
    }
}

/// The agents messages are carried for.
pub fn agents() -> Vec<String> {
    carried().keys().cloned().collect()
}

/// Drop what another person under one of `person_ids` sent.
pub(super) fn drop_from(person_ids: &[String]) -> usize {
    let mut all = carried();
    let count = |all: &HashMap<String, VecDeque<Carried>>| all.values().map(VecDeque::len).sum::<usize>();
    let before = count(&all);
    all.retain(|_, queue| {
        queue.retain(|c| !c.message.from_person_in(person_ids));
        !queue.is_empty()
    });
    before - count(&all)
}

#[cfg(test)]
#[path = "waiting_others_tests.rs"]
mod tests;
