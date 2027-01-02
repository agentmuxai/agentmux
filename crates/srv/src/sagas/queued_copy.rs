// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A copy of the messages a window holds as "Queued" (`agentqueuedcopy`). A quit or a restart closes the windows without
//! asking their pages, so what is left here goes into the agent's message box then (`return_typed`). Every other close is
//! the page's own to handle, and taking the copy there too would put the words in the box twice.

use std::collections::{HashMap, VecDeque};
use std::sync::{LazyLock, Mutex};

use crate::server::held_input::Typed;

/// How many ids each of the two lists below remembers.
const IDS_KEPT: usize = 200;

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
    /// Out of a window's queue, for a copy that arrives after its message.
    gone: VecDeque<(String, String)>,
    /// Taken for a message box, for a send that arrives after that.
    boxed: VecDeque<(String, String)>,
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
    copies().forget(block_id, message_id);
}

/// The window sends `message_id` now, so its copy goes. `false`: a quit has put it in a message box, and nothing is to start
/// for it. The window of that quit still sends it, as the quit ends its agent's turn.
pub(crate) fn sending(block_id: &str, message_id: &str) -> bool {
    let mut copies = copies();
    copies.forget(block_id, message_id);
    !copies.boxed.iter().any(|(block, id)| block == block_id && id == message_id)
}

impl Copies {
    fn forget(&mut self, block_id: &str, message_id: &str) {
        if let Some(held) = self.held.get_mut(block_id) {
            held.retain(|h| h.id != message_id);
            if held.is_empty() {
                self.held.remove(block_id);
            }
        }
        remember(&mut self.gone, block_id, message_id);
    }
}

fn remember(ids: &mut VecDeque<(String, String)>, block_id: &str, message_id: &str) {
    if ids.len() == IDS_KEPT {
        ids.pop_front();
    }
    ids.push_back((block_id.to_string(), message_id.to_string()));
}

/// The panes whose window holds something as queued.
pub(crate) fn blocks() -> Vec<String> {
    copies().held.keys().cloned().collect()
}

/// What the window of `block_id` still held, oldest first, each with its agent; it is held here no more.
pub(crate) fn take(block_id: &str) -> Vec<(Option<String>, Typed)> {
    let mut copies = copies();
    let taken = copies.held.remove(block_id).unwrap_or_default();
    taken.iter().for_each(|h| remember(&mut copies.boxed, block_id, &h.id));
    taken.into_iter().map(|h| (h.agent, h.message)).collect()
}
