// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What others sent an agent (another agent, a schedule, AgentMux itself) that still waits in its controller's queue. When the
//! agent leaves that pane (`server::agent_move_here`) the queue ends, so these are taken out first
//! (`Controller::take_waiting_others`) and carried here until the agent has them in the pane it went to: in their order, each
//! once, with the marker they came with. Nobody typed them, so they never go to the message box.
//!
//! One ended on purpose says so (`reactive::queued_copy`), so its copy on disk goes too.
//!
//! In memory, as the queue they come from is. One that finds nobody to take it stays for [`KEEP_MS`]. One the agent refuses is
//! tried again after longer and longer waits, and given up after [`MAX_TRIES`].

use std::collections::{HashMap, VecDeque};
use std::sync::{LazyLock, Mutex, MutexGuard};

use super::waiting_typed::typed_words;
use crate::backend::blockcontroller::health::TriggerKind;
use crate::backend::message_origin::{MessageOrigin, RecordOrigin};
use crate::backend::reactive::queued_copy::Undelivered;
use crate::backend::rpc_types::AttachmentRef;

/// How long a message is carried for an agent that can't take it: as long as one is held for an agent that isn't running.
pub const KEEP_MS: i64 = agentmux_common::jekt_windows::HELD_TTL_MS;

/// Tries an agent that is there refuses before a message is given up, as many as one held for it gets.
pub const MAX_TRIES: u32 = 20;
const FIRST_WAIT_MS: i64 = 30_000;
const LONGEST_WAIT_MS: i64 = 10 * 60_000;

#[derive(Clone, Debug, PartialEq)]
pub struct WaitingOther {
    /// The message as the agent would have been given it, without the notes srv appended.
    pub text: String,
    pub origin: MessageOrigin,
    /// The files sent with it that its text does not name yet. One that waited in a queue has their list in its text.
    pub files: Vec<AttachmentRef>,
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
        Some(Self { text, origin: record.origin.clone(), files: Vec::new(), notes, recorded: recorded || record.resend, expires_at_ms: None })
    }

    /// Whether another person under one of `person_ids` sent it.
    pub fn from_person_in(&self, person_ids: &[String]) -> bool {
        RecordOrigin::new(self.origin.clone()).from_other_person_in(person_ids)
    }
}

struct Carried {
    message: WaitingOther,
    since_ms: i64,
}

/// What is carried for one agent, and how its tries went since it last took one.
#[derive(Default)]
struct Queue {
    messages: VecDeque<Carried>,
    tries: u32,
    not_before_ms: i64,
    /// Why the last try was refused, and in which pane.
    refusal: Option<(String, String)>,
}

static CARRIED: LazyLock<Mutex<HashMap<String, Queue>>> = LazyLock::new(Default::default);

fn carried() -> MutexGuard<'static, HashMap<String, Queue>> {
    CARRIED.lock().unwrap_or_else(|e| e.into_inner())
}

impl Queue {
    fn take_first(&mut self, message: &WaitingOther) {
        if self.messages.front().is_some_and(|c| c.message == *message) {
            self.messages.pop_front();
        }
    }
}

/// Whether `message` stays: one that is `dropped` says so.
fn keep_unless(message: &WaitingOther, dropped: bool) -> bool {
    if dropped {
        message.origin.copy.discarded();
    }
    !dropped
}

/// Carry `messages` for `agent`, behind what is carried for it already. Not a continuation of the Supervisor: the run it was
/// decided in is over once the agent leaves its pane.
pub fn carry(agent: &str, mut messages: Vec<WaitingOther>, now_ms: i64) {
    messages.retain(|m| keep_unless(m, m.origin.kind == TriggerKind::Supervisor));
    if agent.is_empty() || messages.is_empty() {
        return;
    }
    tracing::info!(agent, messages = messages.len(), "messages from others that waited for the agent go with it");
    carried().entry(agent.to_string()).or_default().messages.extend(messages.into_iter().map(|message| Carried { message, since_ms: now_ms }));
}

/// The first message carried for `agent`. It stays until [`given`] or given up ([`failed`]), or its time has passed
/// ([`take_expired`]).
pub fn next_for(agent: &str) -> Option<WaitingOther> {
    carried().get(agent)?.messages.front().map(|c| c.message.clone())
}

/// The messages carried for `agent` whose time has passed: they are carried no more, and nothing gives them to it. One whose
/// copy on disk is over already (`QueuedCopy::is_over`) is dropped too and not returned: the hold says how it ended.
pub fn take_expired(agent: &str, now_ms: i64) -> Vec<WaitingOther> {
    let mut all = carried();
    let Some(queue) = all.get_mut(agent) else { return Vec::new() };
    queue.messages.retain(|c| !c.message.origin.copy.is_over());
    let is_over = |c: &Carried| now_ms - c.since_ms >= KEEP_MS || c.message.expires_at_ms.is_some_and(|at| at <= now_ms);
    let (over, left): (VecDeque<_>, VecDeque<_>) = std::mem::take(&mut queue.messages).into_iter().partition(is_over);
    queue.messages = left;
    if queue.messages.is_empty() {
        all.remove(agent);
    }
    over.into_iter().inspect(|c| c.message.origin.copy.undelivered(Undelivered::Expired)).map(|c| c.message).collect()
}

/// Nothing more is to be done with `message`, the one [`next_for`] gave: the agent has it, or no try would get it there. How many
/// tries had failed.
pub fn given(agent: &str, message: &WaitingOther) -> u32 {
    let mut all = carried();
    let Some(queue) = all.get_mut(agent) else { return 0 };
    let failed = std::mem::take(&mut queue.tries);
    (queue.not_before_ms, queue.refusal) = (0, None);
    queue.take_first(message);
    if queue.messages.is_empty() {
        all.remove(agent);
    }
    failed
}

/// The agent is there and refused `message`, the one [`next_for`] gave; `refusal`: in which pane, and why. It is tried again later. After [`MAX_TRIES`]
/// it is given up, which answers `true`: the one behind it is next, at once, and is given up too when it is refused as well.
pub fn failed(agent: &str, message: &WaitingOther, refusal: Option<(String, String)>, now_ms: i64) -> bool {
    let mut all = carried();
    let Some(queue) = all.get_mut(agent) else { return false };
    queue.tries += 1;
    queue.refusal = refusal;
    if queue.tries < MAX_TRIES {
        let wait = FIRST_WAIT_MS << (queue.tries - 1).min(8);
        queue.not_before_ms = now_ms + wait.min(LONGEST_WAIT_MS);
        return false;
    }
    queue.tries = MAX_TRIES - 1;
    message.origin.copy.undelivered(Undelivered::Failed);
    queue.take_first(message);
    if queue.messages.is_empty() {
        all.remove(agent);
    }
    true
}

/// Whether what is carried for `agent` may be tried again.
pub fn due(agent: &str, now_ms: i64) -> bool {
    carried().get(agent).is_some_and(|queue| queue.not_before_ms <= now_ms)
}

/// Why `agent` refused the last try, when that was in `pane`.
pub fn refusal(agent: &str, pane: &str) -> Option<String> {
    carried().get(agent)?.refusal.as_ref().filter(|(of, _)| of == pane).map(|(_, why)| why.clone())
}

/// The agents messages are carried for.
pub fn agents() -> Vec<String> {
    carried().keys().cloned().collect()
}

/// Drop what another person under one of `person_ids` sent.
pub(super) fn drop_from(person_ids: &[String]) -> usize {
    let mut all = carried();
    let count = |all: &HashMap<String, Queue>| all.values().map(|q| q.messages.len()).sum::<usize>();
    let before = count(&all);
    all.retain(|_, queue| {
        queue.messages.retain(|c| keep_unless(&c.message, c.message.from_person_in(person_ids)));
        !queue.messages.is_empty()
    });
    before - count(&all)
}

#[cfg(test)]
#[path = "waiting_others_tests.rs"]
mod tests;
