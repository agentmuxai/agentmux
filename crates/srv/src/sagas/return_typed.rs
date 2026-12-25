// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Shutting an agent down, or closing its pane, tab or window on it, closes its block: the controller's queue and the pane's held messages go with it. What the
//! person typed that nothing had run goes to the agent's message box first, its unsent draft, which a pane opened on the
//! agent shows. What the pane holds in its own memory it writes there itself (`shutdown/return-unsent.ts`).

use crate::backend::attachments::prompt::{BLOCK_CLOSE, BLOCK_OPEN};
use crate::backend::obj::{meta_get_string, Block};
use crate::backend::storage::agent_input_history::INPUT_HISTORY_MAX_TEXT;
use crate::server::{held_input, AppState};

/// What became of the waiting messages.
#[derive(Debug, Default)]
pub(crate) struct Returned {
    /// Messages now in the draft.
    pub saved: usize,
    /// Messages that could not be put there.
    pub unsaved: usize,
    /// Some had files, which the draft does not carry.
    pub files: bool,
}

/// Put what waits for the agent on `block_id` into its draft.
pub(crate) fn return_waiting_typed(state: &AppState, block_id: &str) -> Returned {
    let Some(block) = state.mstore.get::<Block>(block_id).ok().flatten() else { return Returned::default() };
    let queued = crate::backend::blockcontroller::get_controller(block_id).map(|c| c.take_waiting_typed()).unwrap_or_default();
    let held = held_input::held_typed(&block.meta);
    let held_any = !held.is_empty();
    let (texts, files) = gather(queued, held);
    let agent_id = meta_get_string(&block.meta, "agentId", "");
    let saved = save(state, &agent_id, &texts);
    // Once: what reached the draft is no longer held, so a second Shut down doesn't add it again.
    if held_any && saved == texts.len() {
        held_input::forget_held(state, block_id);
    }
    Returned { saved, unsaved: texts.len() - saved, files }
}

/// The order typed: what srv queued was sent before what the pane holds for an outage. Each without the list of files
/// srv added to it; true when any message had files.
fn gather(queued: Vec<String>, held: Vec<(String, bool)>) -> (Vec<String>, bool) {
    let mut files = false;
    let queued = queued.into_iter().map(|words| match words.rfind(BLOCK_OPEN).filter(|_| words.trim_end().ends_with(BLOCK_CLOSE)) {
        Some(at) => (words[..at].trim_end().to_string(), true),
        None => (words, false),
    });
    let texts = queued.chain(held).filter_map(|(text, had_files)| {
        files |= had_files;
        (!text.is_empty()).then_some(text)
    });
    (texts.collect(), files)
}

/// `draft` with each message added behind it. srv keeps no draft over its limit, so one that doesn't fit is left out.
fn add_to(mut draft: String, texts: &[String]) -> (String, usize) {
    let mut added = 0;
    for text in texts {
        let joined = if draft.trim().is_empty() { text.clone() } else { format!("{}\n\n{text}", draft.trim_end()) };
        if joined.len() <= INPUT_HISTORY_MAX_TEXT {
            draft = joined;
            added += 1;
        }
    }
    (draft, added)
}

/// How many of `texts` are now in the agent's draft.
fn save(state: &AppState, agent_id: &str, texts: &[String]) -> usize {
    if agent_id.is_empty() || texts.is_empty() {
        return 0;
    }
    // A draft that can't be read is not written over.
    let Ok(draft) = state.mstore.input_draft_get(agent_id) else { return 0 };
    let (draft, added) = add_to(draft.unwrap_or_default(), texts);
    match state.mstore.input_draft_set(agent_id, &draft, agentmux_common::time::now_ms()) {
        Ok(true) => added,
        other => {
            tracing::warn!(agent_id, waiting = texts.len(), result = ?other, "shutdown: couldn't keep the waiting messages");
            0
        }
    }
}

#[cfg(test)]
#[path = "return_typed_tests.rs"]
mod tests;
