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
use crate::backend::blockcontroller::Controller;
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
#[derive(Clone, Debug, Default)]
pub(crate) struct Returned {
    /// Messages now in the draft.
    pub saved: usize,
    /// Messages that could not be put there.
    pub unsaved: usize,
    /// Some had files that are not with the draft.
    pub files: bool,
    /// When the last of them was put in the draft, in Unix ms.
    pub saved_at: Option<i64>,
    /// Their words, as they stand at the end of the draft.
    words: String,
}

/// The same, and what became of each message.
struct Saved {
    returned: Returned,
    /// Which messages have their words in the draft, or have none.
    words: Vec<bool>,
    /// The files of those messages are with the draft.
    files: bool,
}

/// Put what waits for the agent on `block_id` into its draft, and its files with it.
pub(crate) fn return_waiting_typed(state: &AppState, block_id: &str) -> Returned {
    let Some(block) = state.mstore.get::<Block>(block_id).ok().flatten() else { return Returned::default() };
    let queued = crate::backend::blockcontroller::get_controller(block_id).map(|c| c.take_waiting_typed()).unwrap_or_default();
    let held = held_input::held_typed(&block.meta);
    let held_any = !held.is_empty();
    // Only in a quit, whose closes ask no page. In any other close the page puts its own queue away.
    let quitting = crate::server::service::session_closed::quit_under_way(&state.mstore);
    let agent_id = meta_get_string(&block.meta, "agentId", "");
    let copied = if quitting { take_copied(&state.mstore, block_id, &agent_id) } else { Vec::new() };
    let messages = gather(queued, copied, held);
    let returned = save(&state.mstore, &agent_id, &messages, "").returned;
    // Once: what reached the draft is no longer held, so a second Shut down doesn't add it again.
    if held_any && returned.unsaved == 0 {
        held_input::forget_held(&state.mstore, &state.event_bus, block_id);
    }
    returned
}

/// Runs app exit's `teardown` of the panes `ids`. A quit can end the app without closing any window (macOS Dock Quit), so
/// what waits for their agents goes into their drafts here: the queues before the teardown takes the controllers, and after it
/// what each process was given and never began with. Nothing is taken unless a quit is under way, as a srv that restarts under
/// a page that stays leaves the page to send. What is held for an outage stays on its block, for the next start to send.
pub(crate) async fn across_app_exit(state: &AppState, ids: &[String], teardown: impl std::future::Future<Output = ()>) {
    let waited: Vec<_> = ids.iter().filter_map(|id| Some((id, return_queued_at_quit(state, id)?))).collect();
    teardown.await;
    // Together, under one limit: one after another, many hung processes would outlast the launcher's backstop.
    let left = waited.into_iter().map(|(id, (ctrl, waited))| return_left_by_process(state, id, ctrl, waited));
    // A teardown that hit its cap can leave a process running: don't wait on it.
    if tokio::time::timeout(LEFT_WAIT, futures_util::future::join_all(left)).await.is_err() {
        tracing::warn!("app exit: didn't learn what some agent's process never began with");
    }
    // And for a pane with no controller, whose window never closed.
    super::queued_copy::blocks().iter().for_each(|id| drop(return_queued_at_quit(state, id)));
}

const LEFT_WAIT: std::time::Duration = std::time::Duration::from_millis(500);

/// The controller and what was saved of its queue and the window's; `None` with no quit under way.
fn return_queued_at_quit(state: &AppState, block_id: &str) -> Option<(Option<Arc<dyn Controller>>, Returned)> {
    if !crate::server::service::session_closed::quit_under_way(&state.mstore) {
        return None;
    }
    let block = state.mstore.get::<Block>(block_id).ok().flatten()?;
    let ctrl = crate::backend::blockcontroller::get_controller(block_id);
    let queued = ctrl.as_ref().map(|c| c.take_waiting_typed()).unwrap_or_default();
    let agent_id = meta_get_string(&block.meta, "agentId", "");
    let messages = gather(queued, take_copied(&state.mstore, block_id, &agent_id), Vec::new());
    Some((ctrl, save(&state.mstore, &agent_id, &messages, "").returned))
}

/// Takes the window's queued copy of `block_id`. What was typed to another agent than the one the pane has now (`shown`) goes
/// into that agent's draft here; the rest is the answer.
fn take_copied(mstore: &Store, block_id: &str, shown: &str) -> Vec<Typed> {
    let mut own = Vec::new();
    for (agent, message) in super::queued_copy::take(block_id) {
        match agent.filter(|agent| !agent.is_empty() && agent != shown) {
            Some(other) => drop(save(mstore, &other, &[message], "")),
            None => own.push(message),
        }
    }
    own
}

/// `ctrl` was on `block_id` and its process is gone: what that was given and never began with goes into the agent's draft too. It
/// was typed before what `waited` and is there already, so it goes in front of that. What became of all of them.
pub(crate) async fn return_left_by_process(state: &AppState, block_id: &str, ctrl: Option<Arc<dyn Controller>>, waited: Returned) -> Returned {
    let words = match ctrl {
        Some(ctrl) => ctrl.take_typed_left_by_process().await,
        None => Vec::new(),
    };
    if words.is_empty() {
        return waited;
    }
    let block = state.mstore.get::<Block>(block_id).ok().flatten();
    let agent_id = block.map(|block| meta_get_string(&block.meta, "agentId", "")).unwrap_or_default();
    let first = save(&state.mstore, &agent_id, &gather(words, Vec::new(), Vec::new()), &waited.words).returned;
    Returned {
        saved: first.saved + waited.saved,
        unsaved: first.unsaved + waited.unsaved,
        files: first.files || waited.files,
        saved_at: first.saved_at.or(waited.saved_at),
        words: waited.words,
    }
}

/// What the person typed that waits in the queue of `block_id`'s agent, taken out of it. For [`hand_over`]; taken before the
/// agent is stopped, as a stop empties Claude's queue.
pub(crate) fn take_queued(block_id: &str) -> Vec<Typed> {
    let queued = crate::backend::blockcontroller::get_controller(block_id).map(|c| c.take_waiting_typed()).unwrap_or_default();
    gather(queued, Vec::new(), Vec::new())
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
/// A held message the draft can't take stays held in `from`: it is stored there, and the box may be closed. That is so as well
/// for one `from` was sending just then, which is in `queued` and still held: the two are one message. Which of `queued` stayed, by their ids there.
pub(crate) fn hand_over(mstore: &Arc<Store>, event_bus: &Arc<EventBus>, broker: &Broker, agent_id: &str, from: &str, to: &str, mut queued: Vec<Typed>) -> Vec<String> {
    // Sent while the held ones were taken along.
    queued.retain(|q| !q.held_id.as_deref().is_some_and(|id| went_before_it_came(from, id)));
    let mut held = mstore.get::<Block>(from).ok().flatten().map(|block| held_input::held_typed(&block.meta)).unwrap_or_default();
    let sent = queued.len();
    // Each with what `from` holds of it.
    let mut waiting: Vec<(Typed, Option<Typed>)> = queued
        .into_iter()
        .map(|q| {
            let at = held.iter().position(|h| h.held_id.is_some() && h.held_id == q.held_id);
            (q, at.map(|at| held.remove(at)))
        })
        .collect();
    if from != to {
        waiting.extend(held.into_iter().map(|h| (h.clone(), Some(h))));
    }
    // All in one write: a box that opens in between would read some of them there, and be told all of them.
    let (messages, rows): (Vec<Typed>, Vec<Option<Typed>>) = waiting.into_iter().unzip();
    let saved = save(mstore, agent_id, &messages, "");
    let (mut told, mut went, mut stayed, mut in_draft) = (Vec::new(), Vec::new(), Vec::new(), true);
    for (at, (message, row)) in messages.into_iter().zip(rows).enumerate() {
        // A message of files only is there with its files.
        let there = saved.words[at] && !(message.text.is_empty() && (!saved.files || message.lost_files));
        if row.is_some() && !there {
            stayed.extend(row.and_then(|row| row.held_id).filter(|_| at < sent));
            continue;
        }
        in_draft &= saved.words[at];
        told.push((message, row.is_some()));
        if let Some(row) = row {
            if let Some(id) = row.held_id.clone().filter(|_| at >= sent) {
                note_went(from, id);
            }
            went.push(row);
        }
    }
    held_input::take_held(mstore, event_bus, from, went, |_| true);
    if told.is_empty() {
        return stayed;
    }
    // A file that was gone before is in neither.
    let gone = told.iter().any(|(m, _)| m.lost_files);
    tracing::info!(from, to, messages = told.len(), in_draft = saved.returned.saved, "messages that waited for the agent are in its message box");
    let event = WordsReturnedEvent {
        from_block: from.to_string(),
        to_block: to.to_string(),
        agent_id: agent_id.to_string(),
        in_draft: in_draft && (saved.files || gone),
        draft_saved_at: saved.returned.saved_at,
        still_held: Vec::new(),
        messages: told.into_iter().map(|(m, held)| ReturnedMessage { held, text: m.text, files: m.files }).collect(),
    };
    let mut scopes = vec![format!("block:{from}")];
    if from != to {
        scopes.push(format!("block:{to}"));
    }
    broker.publish_event::<AgentWordsReturned>(&event, scopes, 0);
    stayed
}

/// Tell the window of pane `from`, whose sends of these held messages srv had taken, that they stay held there after all. Untold, it
/// would show them as on their way and then say that they may have gone.
pub(crate) fn tell_still_held(broker: &Broker, agent_id: &str, from: &str, to: &str, still_held: Vec<String>) {
    if still_held.is_empty() {
        return;
    }
    tracing::info!(from, to, messages = still_held.len(), "held messages had no room in the agent's draft: they stay held");
    let event = WordsReturnedEvent { from_block: from.to_string(), to_block: to.to_string(), agent_id: agent_id.to_string(), messages: Vec::new(), in_draft: true, draft_saved_at: None, still_held };
    broker.publish_event::<AgentWordsReturned>(&event, vec![format!("block:{from}")], 0);
}

/// In the order typed: what srv queued, what the window still holds as queued, what is held for an outage. The list of
/// files srv added to a message of its queue is read back into the files.
fn gather(queued: Vec<String>, copied: Vec<Typed>, held: Vec<Typed>) -> Vec<Typed> {
    let queued = queued.into_iter().map(|words| match prompt::split(&words) {
        Some(sent) => Typed { text: sent.text.to_string(), files: sent.files, lost_files: sent.gone > 0, held_id: None },
        None => Typed { text: words, ..Default::default() },
    });
    queued.chain(copied).chain(held).collect()
}

fn joined(draft: &str, text: &str) -> String {
    if draft.trim().is_empty() { text.to_string() } else { format!("{}\n\n{text}", draft.trim_end()) }
}

/// `draft` with the words of each message added behind it, but in front of `last` when it ends with that, and the messages
/// that are in it. srv keeps no draft over its limit, so one that doesn't fit is left out.
fn add_to<'a>(draft: &str, messages: &'a [Typed], last: &str) -> (String, Vec<&'a Typed>) {
    let front = draft.strip_suffix(last).filter(|_| !last.is_empty());
    let room = if front.is_some() { INPUT_HISTORY_MAX_TEXT.saturating_sub(last.len() + 2) } else { INPUT_HISTORY_MAX_TEXT };
    let mut draft = front.unwrap_or(draft).to_string();
    let mut added = Vec::new();
    for message in messages.iter().filter(|m| !m.text.is_empty()) {
        let with = joined(&draft, &message.text);
        if with.len() <= room {
            draft = with;
            added.push(message);
        }
    }
    (if front.is_some() { joined(&draft, last) } else { draft }, added)
}

/// `last`: words at the end of the draft that these go in front of.
fn save(mstore: &Store, agent_id: &str, messages: &[Typed], last: &str) -> Saved {
    let typed = messages.iter().filter(|m| !m.text.is_empty()).count();
    let now_ms = agentmux_common::time::now_ms();
    let (saved, in_draft) = if agent_id.is_empty() || typed == 0 { Default::default() } else { save_words(mstore, agent_id, messages, last, now_ms) };
    let words: Vec<bool> = messages.iter().map(|m| m.text.is_empty() || saved.iter().any(|s| std::ptr::eq(*s, m))).collect();
    // Words that are not in the draft keep their files out too: they would arrive without them.
    let with_draft: Vec<_> = messages.iter().zip(&words).filter(|(_, there)| **there).flat_map(|(m, _)| m.files.iter().cloned()).collect();
    let files = save_files(mstore, agent_id, &with_draft);
    let lost = messages.iter().zip(&words).any(|(m, there)| m.lost_files || (!there && !m.files.is_empty()));
    let returned = Returned { saved: saved.len(), unsaved: typed - saved.len(), files: !files || lost, saved_at: (!saved.is_empty()).then_some(now_ms), words: in_draft };
    Saved { returned, words, files }
}

/// The messages whose words are now in the agent's draft, and what was added behind what it held.
fn save_words<'a>(mstore: &Store, agent_id: &str, messages: &'a [Typed], last: &str, now_ms: i64) -> (Vec<&'a Typed>, String) {
    // A draft that can't be read is not written over.
    let Ok(held) = mstore.input_draft_get(agent_id) else { return Default::default() };
    let held = held.unwrap_or_default();
    let (draft, added) = add_to(&held, messages, last);
    match mstore.input_draft_set(agent_id, &draft, now_ms) {
        Ok(true) => (added, draft.strip_prefix(held.trim_end()).unwrap_or_default().trim_start_matches('\n').to_string()),
        other => {
            tracing::warn!(agent_id, waiting = messages.len(), result = ?other, "couldn't keep the waiting messages");
            Default::default()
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
