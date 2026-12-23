// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `agent.held-messages`: the messages a pane holds while its agent works, kept for the agent
//! (`storage/agent_held_messages.rs`) so a reload, an update or a restart doesn't lose them. The window's alone:
//! a kept message is later sent as the person's own words. A message is delivered once: `agentinput` claims its id
//! here ([`claim`]), so the same id sent again by a reloaded page does nothing.

use std::collections::VecDeque;
use std::sync::Mutex;

use super::*;
use crate::backend::storage::agent_held_messages::HeldMessage;

/// The ids `agentinput` has claimed, newest last. A page reloads within moments of its send, so a short memory is enough.
static TAKEN: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());
const TAKEN_MAX: usize = 1024;

fn taken() -> std::sync::MutexGuard<'static, VecDeque<String>> {
    TAKEN.lock().unwrap_or_else(|e| e.into_inner())
}

/// A message id being delivered. Dropped without [`Claim::delivered`] (the send failed), the id is free again.
pub(crate) struct Claim(Option<String>);

/// Claim `message_id`; `None` when it has been claimed already.
pub(crate) fn claim(message_id: &str) -> Option<Claim> {
    let mut ids = taken();
    if ids.iter().any(|id| id == message_id) {
        return None;
    }
    ids.push_back(message_id.to_string());
    while ids.len() > TAKEN_MAX {
        ids.pop_front();
    }
    Some(Claim(Some(message_id.to_string())))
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
            taken().retain(|t| *t != id);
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
    if let Some(add) = cmd.add.filter(|a| !taken().contains(&a.message_id)) {
        let message = HeldMessage {
            attachments: serde_json::to_string(&add.attachments).map_err(|e| format!("agent.held-messages: {e}"))?,
            message_id: add.message_id,
            text: add.text,
            resend: add.resend,
        };
        s.mstore.held_message_add(&cmd.agent_id, &message, agentmux_common::time::now_ms()).map_err(failed)?;
    }
    if let Some(id) = &cmd.remove {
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
        claim("held-test-once").unwrap().delivered(&store, "no-such-block");
        assert!(claim("held-test-once").is_none());
    }

    #[test]
    fn a_send_that_failed_can_be_tried_again() {
        drop(claim("held-test-retry").unwrap());
        assert!(claim("held-test-retry").is_some());
    }
}
