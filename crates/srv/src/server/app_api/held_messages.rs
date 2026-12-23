// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `agent.held-messages`: the messages a pane holds while its agent works, kept for the agent
//! (`storage/agent_held_messages.rs`) so a reload, an update or a restart doesn't lose them. The window's alone:
//! a kept message is later sent as the person's own words. A message is delivered once: `agentinput` claims its id
//! here ([`claim`]), so the same id sent again by a reloaded page does nothing. A message taken back ([`taken_back`])
//! is refused, so another page still holding it (the web beside the desktop) does not send it after all.

use std::collections::VecDeque;
use std::sync::Mutex;

use super::*;
use crate::backend::storage::agent_held_messages::HeldMessage;

/// The ids `agentinput` has claimed or the person took back (`true`), newest last. A page reloads within moments of its
/// send, so a short memory is enough.
static TAKEN: Mutex<VecDeque<(String, bool)>> = Mutex::new(VecDeque::new());
const TAKEN_MAX: usize = 1024;

/// What `agentinput` answers for a message that was taken back; the pane drops its row on it.
pub(crate) const TAKEN_BACK: &str = "message taken back: not sent";

fn taken() -> std::sync::MutexGuard<'static, VecDeque<(String, bool)>> {
    TAKEN.lock().unwrap_or_else(|e| e.into_inner())
}

/// A message id being delivered. Dropped without [`Claim::delivered`] (the send failed), the id is free again.
pub(crate) struct Claim(Option<String>);

/// What [`claim`] found.
pub(crate) enum Claimed {
    /// The id is this caller's to deliver.
    New(Claim),
    /// It is already on its way to the agent, or there.
    Already,
    /// The person took the message back.
    TakenBack,
}

impl Claimed {
    #[cfg(test)]
    pub(crate) fn new_claim(self) -> Option<Claim> {
        match self {
            Claimed::New(claim) => Some(claim),
            _ => None,
        }
    }
}

fn remember(ids: &mut VecDeque<(String, bool)>, message_id: &str, taken_back: bool) {
    ids.push_back((message_id.to_string(), taken_back));
    while ids.len() > TAKEN_MAX {
        ids.pop_front();
    }
}

pub(crate) fn claim(message_id: &str) -> Claimed {
    let mut ids = taken();
    match ids.iter().find(|(id, _)| id == message_id) {
        Some((_, true)) => Claimed::TakenBack,
        Some((_, false)) => Claimed::Already,
        None => {
            remember(&mut ids, message_id, false);
            Claimed::New(Claim(Some(message_id.to_string())))
        }
    }
}

/// The message left a queue unsent (ArrowUp, a refusal): a later send of its id does nothing. A retry has a new id.
pub(crate) fn taken_back(message_id: &str) {
    let mut ids = taken();
    match ids.iter_mut().find(|(id, _)| id == message_id) {
        Some(entry) => entry.1 = true,
        None => remember(&mut ids, message_id, true),
    }
}

impl Claim {
    /// srv has the message. One still waiting behind `block_id`'s running turn is only in memory there, so its row
    /// stays until the controller delivers it or it is taken back; any other is not kept any longer.
    pub(crate) fn delivered(mut self, mstore: &Store, block_id: &str) {
        let Some(id) = self.0.take() else { return };
        if blockcontroller::queued_ahead(block_id, &id).is_some() {
            return;
        }
        if let Err(e) = mstore.held_message_remove(&id) {
            tracing::warn!(error = %e, "held messages: couldn't forget a delivered one");
        }
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        if let Some(id) = self.0.take() {
            // Taken back meanwhile stays taken back.
            taken().retain(|(t, back)| *back || *t != id);
        }
    }
}

pub fn register(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let s = state.clone();
    engine.register_typed(COMMAND_AGENT_HELD_MESSAGES, move |cmd: CommandHeldMessagesData, ctx| {
        let s = s.clone();
        async move {
            ctx.operator_only("only the person's own messages wait in their composer")?;
            held_messages(&s, cmd)
        }
    });
}

/// `agent.held-messages`: keep `add`, forget `remove`, and answer with what is kept for the agent.
pub(crate) fn held_messages(s: &AppState, cmd: CommandHeldMessagesData) -> Result<HeldMessagesResult, String> {
    let failed = |e: crate::backend::storage::error::StoreError| format!("agent.held-messages: {e}");
    // A message already claimed by `agentinput` is on its way: keeping it now would send it again after a reload.
    if let Some(add) = cmd.add.filter(|a| !taken().iter().any(|(id, _)| *id == a.message_id)) {
        let message = HeldMessage {
            attachments: serde_json::to_string(&add.attachments).map_err(|e| format!("agent.held-messages: {e}"))?,
            message_id: add.message_id,
            text: add.text,
            resend: add.resend,
        };
        s.mstore.held_message_add(&cmd.agent_id, &message, agentmux_common::time::now_ms()).map_err(failed)?;
    }
    if let Some(id) = &cmd.remove {
        taken_back(id);
        s.mstore.held_message_remove(id).map_err(failed)?;
    }
    let messages = s
        .mstore
        .held_messages(&cmd.agent_id)
        .map_err(failed)?
        .into_iter()
        .map(|m| HeldMessageEntry {
            attachments: serde_json::from_str(&m.attachments).unwrap_or_default(),
            waiting_ahead: cmd
                .blockid
                .as_deref()
                .and_then(|block| blockcontroller::queued_ahead(block, &m.message_id))
                .map(|ahead| ahead as u32),
            message_id: m.message_id,
            text: m.text,
            resend: m.resend,
        })
        .collect();
    Ok(HeldMessagesResult { messages })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_id_is_delivered_once() {
        let store = Store::open_in_memory().unwrap();
        claim("held-test-once").new_claim().unwrap().delivered(&store, "no-such-block");
        assert!(matches!(claim("held-test-once"), Claimed::Already));
    }

    #[test]
    fn a_send_that_failed_can_be_tried_again() {
        drop(claim("held-test-retry").new_claim().unwrap());
        assert!(claim("held-test-retry").new_claim().is_some());
    }

    #[test]
    fn a_message_taken_back_is_refused_whether_or_not_it_was_claimed() {
        taken_back("held-test-back");
        assert!(matches!(claim("held-test-back"), Claimed::TakenBack));
        let claimed = claim("held-test-back-later").new_claim().unwrap();
        taken_back("held-test-back-later");
        drop(claimed);
        assert!(matches!(claim("held-test-back-later"), Claimed::TakenBack));
    }
}
