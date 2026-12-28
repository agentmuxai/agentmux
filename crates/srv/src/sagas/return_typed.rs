// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Shutting an agent down, or closing its pane, tab or window on it, closes its block: the controller's queue and the pane's held messages go with it. What the
//! person typed that nothing had run goes to the agent's message box first, its unsent draft, which a pane opened on the
//! agent shows, with the files sent with it. What the pane holds in its own memory it writes there itself (`shutdown/return-unsent.ts`).
//!
//! An agent that leaves its pane for another one (`server::agent_move_here`) ends its queue there too, while the message box
//! it goes to is open: that box is told the words as well ([`hand_over`]).

use std::collections::VecDeque;
use std::sync::{Arc, LazyLock, Mutex};

use crate::backend::attachments::prompt;
use crate::backend::eventbus::EventBus;
use crate::backend::mps::Broker;
use crate::backend::mps_events::{AgentWordsReturned, ReturnedMessage, WordsReturnedEvent};
use crate::backend::obj::{meta_get_string, Block};
use crate::backend::rpc_types::AttachmentRef;
use crate::backend::storage::agent_input_history::INPUT_HISTORY_MAX_TEXT;
use crate::backend::storage::store::Store;
use crate::server::held_input::{self, Typed};
use crate::server::AppState;

/// What became of the waiting messages.
#[derive(Debug, Default)]
pub(crate) struct Returned {
    /// Messages now in the draft.
    pub saved: usize,
    /// Messages that could not be put there.
    pub unsaved: usize,
    /// Some had files that are not with the draft.
    pub files: bool,
    /// When the last of them was put in the draft, in Unix ms.
    pub saved_at: Option<i64>,
}

/// Put what waits for the agent on `block_id` into its draft, and its files with it.
pub(crate) fn return_waiting_typed(state: &AppState, block_id: &str) -> Returned {
    let Some(block) = state.mstore.get::<Block>(block_id).ok().flatten() else { return Returned::default() };
    let queued = crate::backend::blockcontroller::get_controller(block_id).map(|c| c.take_waiting_typed()).unwrap_or_default();
    let held = held_input::held_typed(&block.meta);
    let held_any = !held.is_empty();
    let messages = gather(queued, held);
    let agent_id = meta_get_string(&block.meta, "agentId", "");
    let returned = save(&state.mstore, &agent_id, &messages);
    // Once: what reached the draft is no longer held, so a second Shut down doesn't add it again.
    if held_any && returned.unsaved == 0 {
        held_input::forget_held(&state.mstore, &state.event_bus, block_id);
    }
    returned
}

/// What the person typed that waits in the queue of `block_id`'s agent, taken out of it. For [`hand_over`]; taken before the
/// agent is stopped, as a stop empties Claude's queue.
pub(crate) fn take_queued(block_id: &str) -> Vec<Typed> {
    let queued = crate::backend::blockcontroller::get_controller(block_id).map(|c| c.take_waiting_typed()).unwrap_or_default();
    gather(queued, Vec::new())
}

/// Held messages that went with their agent, by the pane that held them and their id there: that pane may be sending one just then,
/// or before it knows.
static WENT: LazyLock<Mutex<VecDeque<(String, String)>>> = LazyLock::new(Default::default);
const WENT_KEPT: usize = 100;

fn note_went(from: &str, id: String) {
    let mut went = WENT.lock().unwrap_or_else(|e| e.into_inner());
    if went.len() == WENT_KEPT {
        went.pop_front();
    }
    went.push_back((from.to_string(), id));
}

/// Whether the message `from` held as `id`, whose send comes only now, is in a message box already. Asked once.
pub(crate) fn went_before_it_came(from: &str, id: &str) -> bool {
    let mut went = WENT.lock().unwrap_or_else(|e| e.into_inner());
    let at = went.iter().position(|(pane, held)| pane == from && held == id);
    at.is_some_and(|at| went.remove(at).is_some())
}

/// The agent of pane `from` is in pane `to` now, or still in `from` when the two are one: `queued`, and what `from` held for
/// it if it left, goes into the agent's draft and into the message box of `to`, which may be open and then reads no draft.
/// A held message the draft can't take stays held in `from`: it is stored there, and the box may be closed. One that `from` was
/// sending just then can be in `queued` as well: the two are one message, which goes as the others there do.
pub(crate) fn hand_over(mstore: &Arc<Store>, event_bus: &Arc<EventBus>, broker: &Broker, agent_id: &str, from: &str, to: &str, mut queued: Vec<Typed>) {
    // Sent while the held ones were taken along.
    queued.retain(|q| !q.held_id.as_deref().is_some_and(|id| went_before_it_came(from, id)));
    let held = mstore.get::<Block>(from).ok().flatten().map(|block| held_input::held_typed(&block.meta)).unwrap_or_default();
    let (sent, held): (Vec<_>, Vec<_>) = held.into_iter().partition(|h| h.held_id.is_some() && queued.iter().any(|q| q.held_id == h.held_id));
    let held = if from == to { Vec::new() } else { held };
    let sent: Vec<_> = held_input::take_held(mstore, event_bus, from, sent, |_| true).into_iter().map(|m| m.held_id).collect();
    let mut returned = save(mstore, agent_id, &queued);
    let mut messages = queued;
    let from_queue = messages.len();
    if !held.is_empty() {
        let went = held_input::take_held(mstore, event_bus, from, held, |message| {
            let one = save(mstore, agent_id, std::slice::from_ref(message));
            // A message of files only is there with its files.
            let there = one.unsaved == 0 && !(message.text.is_empty() && one.files);
            if there {
                returned.saved += one.saved;
                returned.files |= one.files;
                returned.saved_at = one.saved_at.or(returned.saved_at);
            }
            there
        });
        went.iter().filter_map(|m| m.held_id.clone()).for_each(|id| note_went(from, id));
        messages.extend(went);
    }
    if messages.is_empty() {
        return;
    }
    // A file that was gone before is in neither.
    let gone = messages.iter().any(|m| m.lost_files);
    tracing::info!(from, to, messages = messages.len(), in_draft = returned.saved, "messages that waited for the agent are in its message box");
    let event = WordsReturnedEvent {
        from_block: from.to_string(),
        to_block: to.to_string(),
        agent_id: agent_id.to_string(),
        in_draft: returned.unsaved == 0 && (!returned.files || gone),
        draft_saved_at: returned.saved_at,
        messages: messages.into_iter().enumerate().map(|(i, m)| ReturnedMessage { held: i >= from_queue || sent.contains(&m.held_id), text: m.text, files: m.files }).collect(),
    };
    let mut scopes = vec![format!("block:{from}")];
    if from != to {
        scopes.push(format!("block:{to}"));
    }
    broker.publish_event::<AgentWordsReturned>(&event, scopes, 0);
}

/// The order typed: what srv queued was sent before what the pane holds for an outage. Of a queued message the list of
/// files srv added to it is read back into the files.
fn gather(queued: Vec<String>, held: Vec<Typed>) -> Vec<Typed> {
    let queued = queued.into_iter().map(|words| match prompt::split(&words) {
        Some(sent) => Typed { text: sent.text.to_string(), files: sent.files, lost_files: sent.gone > 0, held_id: None },
        None => Typed { text: words, ..Default::default() },
    });
    queued.chain(held).collect()
}

/// `draft` with the words of each message added behind it, and the messages that are in it. srv keeps no draft over its
/// limit, so one that doesn't fit is left out.
fn add_to(mut draft: String, messages: &[Typed]) -> (String, Vec<&Typed>) {
    let mut added = Vec::new();
    for message in messages.iter().filter(|m| !m.text.is_empty()) {
        let text = &message.text;
        let joined = if draft.trim().is_empty() { text.clone() } else { format!("{}\n\n{text}", draft.trim_end()) };
        if joined.len() <= INPUT_HISTORY_MAX_TEXT {
            draft = joined;
            added.push(message);
        }
    }
    (draft, added)
}

fn save(mstore: &Store, agent_id: &str, messages: &[Typed]) -> Returned {
    let typed = messages.iter().filter(|m| !m.text.is_empty()).count();
    let now_ms = agentmux_common::time::now_ms();
    let saved = if agent_id.is_empty() || typed == 0 { Vec::new() } else { save_words(mstore, agent_id, messages, now_ms) };
    // Words that are not in the draft keep their files out too: they would arrive without them.
    let (with_draft, left): (Vec<_>, Vec<_>) =
        messages.iter().partition(|m| m.text.is_empty() || saved.iter().any(|s| std::ptr::eq(*s, *m)));
    let files: Vec<_> = with_draft.iter().flat_map(|m| m.files.iter().cloned()).collect();
    let lost = messages.iter().any(|m| m.lost_files) || left.iter().any(|m| !m.files.is_empty());
    Returned { saved: saved.len(), unsaved: typed - saved.len(), files: !save_files(mstore, agent_id, &files) || lost, saved_at: (!saved.is_empty()).then_some(now_ms) }
}

/// The messages whose words are now in the agent's draft.
fn save_words<'a>(mstore: &Store, agent_id: &str, messages: &'a [Typed], now_ms: i64) -> Vec<&'a Typed> {
    // A draft that can't be read is not written over.
    let Ok(draft) = mstore.input_draft_get(agent_id) else { return Vec::new() };
    let (draft, added) = add_to(draft.unwrap_or_default(), messages);
    match mstore.input_draft_set(agent_id, &draft, now_ms) {
        Ok(true) => added,
        other => {
            tracing::warn!(agent_id, waiting = messages.len(), result = ?other, "couldn't keep the waiting messages");
            Vec::new()
        }
    }
}

/// Whether every one of `files` is kept with the agent's draft.
fn save_files(mstore: &Store, agent_id: &str, files: &[AttachmentRef]) -> bool {
    if files.is_empty() {
        return true;
    }
    let kept = mstore.input_draft_files_add(agent_id, files);
    if !matches!(kept, Ok(Some(_))) {
        tracing::warn!(agent_id, files = files.len(), result = ?kept, "couldn't keep the files of the waiting messages");
    }
    matches!(kept, Ok(Some(_)))
}

#[cfg(test)]
#[path = "return_typed_tests.rs"]
mod tests;
