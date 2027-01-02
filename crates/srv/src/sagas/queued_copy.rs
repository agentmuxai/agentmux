// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A copy of the messages a window holds as "Queued" (`agentqueuedcopy`). A quit or a restart closes the windows without
//! asking their pages, so what is left here goes into the agent's message box then (`return_typed`). Every other close is
//! the page's own to handle, and taking the copy there too would put the words in the box twice.

use std::collections::{HashMap, VecDeque};
use std::sync::{LazyLock, Mutex};

use crate::server::held_input::Typed;

/// How many ids of messages that went are remembered, for a copy that arrives after its message.
const GONE_KEPT: usize = 200;

/// One message the window holds.
struct Held {
    id: String,
    /// The agent it was typed to: the pane may show another by the time it is taken.
    agent: Option<String>,
    message: Typed,
}

#[derive(Default)]
struct Copies {
    /// By the pane that holds them, oldest first.
    held: HashMap<String, Vec<Held>>,
    gone: VecDeque<(String, String)>,
}

static COPIES: LazyLock<Mutex<Copies>> = LazyLock::new(Default::default);

fn copies() -> std::sync::MutexGuard<'static, Copies> {
    COPIES.lock().unwrap_or_else(|e| e.into_inner())
}

/// The window of pane `block_id` holds `message` as `message_id`, typed to `agent`.
pub(crate) fn keep(block_id: &str, message_id: &str, agent: Option<String>, message: Typed) {
    let mut copies = copies();
    if copies.gone.iter().any(|(block, id)| block == block_id && id == message_id) {
        return;
    }
    let held = copies.held.entry(block_id.to_string()).or_default();
    if held.iter().all(|h| h.id != message_id) {
        held.push(Held { id: message_id.to_string(), agent, message });
    }
}

/// It left the window's queue: it was sent to the agent, taken back, or put in a message box.
pub(crate) fn forget(block_id: &str, message_id: &str) {
    let mut copies = copies();
    if let Some(held) = copies.held.get_mut(block_id) {
        held.retain(|h| h.id != message_id);
        if held.is_empty() {
            copies.held.remove(block_id);
        }
    }
    if copies.gone.len() == GONE_KEPT {
        copies.gone.pop_front();
    }
    copies.gone.push_back((block_id.to_string(), message_id.to_string()));
}

/// The panes whose window holds something as queued.
pub(crate) fn blocks() -> Vec<String> {
    copies().held.keys().cloned().collect()
}

/// What the window of `block_id` still held, oldest first, each with its agent; it is held here no more.
pub(crate) fn take(block_id: &str) -> Vec<(Option<String>, Typed)> {
    copies().held.remove(block_id).unwrap_or_default().into_iter().map(|h| (h.agent, h.message)).collect()
}
