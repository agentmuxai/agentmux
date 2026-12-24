// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The two kinds of message the persistent controller holds before it writes
//! them to the process: the human path's queue around a spawn
//! ([`QueuedMessage`]) and the deliveries waiting for the process to take a
//! write ([`Deferred`]). Each carries where the message came from, for the
//! record written when it is delivered.

use std::sync::Arc;

use crate::backend::blockcontroller::saved_copy::SavedCopy;
use crate::backend::message_origin::RecordOrigin;

/// A single entry in `pending_send_messages`: the formatted stdin JSON
/// payload plus whether it's already been persisted to the blockfile.
/// codex P2 on PR #2360 (sixth review pass, round 7): a stale-resume
/// retry's redelivery has already been correctly persisted on its
/// original (failed) attempt — see `retry_after_resume_failure`'s own doc
/// comment — but the drain used to persist EVERY message it delivers
/// unconditionally, double-persisting a replayed retry batch into the
/// blockfile transcript.
#[derive(Clone, Debug)]
pub(super) struct QueuedMessage {
    /// Queue identity (issue #2365): assigned once from
    /// `PersistentInner::next_message_seq` at first enqueue and preserved
    /// verbatim across redelivery (`QueuedRetryEntry::seq` carries it
    /// through a stale-resume retry batch), so dedup / own-message /
    /// seed checks are exact identity — two genuinely different messages
    /// with identical text can never be conflated.
    pub(super) seq: u64,
    pub(super) json_str: String,
    pub(super) already_persisted: bool,
    /// Where the message came from, for the record written when it is
    /// delivered. `None` only for an `already_persisted` entry, whose record
    /// was written on its first attempt.
    pub(super) record: Option<RecordOrigin>,
    /// srv's copy of the message: it goes when the message is written to the process, and stays unsent if this entry
    /// is dropped first (a stop, a closed pane, a start that fails).
    pub(super) saved: Option<Arc<SavedCopy>>,
}

impl QueuedMessage {
    pub(super) fn fresh(seq: u64, json_str: String, record: RecordOrigin) -> Self {
        Self { seq, json_str, already_persisted: false, record: Some(record), saved: None }
    }

    pub(super) fn already_persisted(seq: u64, json_str: String) -> Self {
        Self { seq, json_str, already_persisted: true, record: None, saved: None }
    }

    pub(super) fn saving(mut self, saved: Option<&Arc<SavedCopy>>) -> Self {
        self.saved = saved.cloned();
        self
    }
}

impl PartialEq<str> for QueuedMessage {
    fn eq(&self, other: &str) -> bool {
        self.json_str == other
    }
}

impl PartialEq<&str> for QueuedMessage {
    fn eq(&self, other: &&str) -> bool {
        self.json_str == *other
    }
}

impl PartialEq<String> for QueuedMessage {
    fn eq(&self, other: &String) -> bool {
        self.json_str == *other
    }
}

/// A message waiting in `PersistentInner::deferred_deliveries`: the encoded
/// stream-json stdin `line` and where the message came from, which the record
/// of it carries when it is written (`message_origin`).
#[derive(Clone, Debug)]
pub(super) struct Deferred {
    pub(super) line: String,
    pub(super) record: RecordOrigin,
    /// The sender's expiry, epoch ms (issue #3894): past it, the message is
    /// dropped at write time with one log line instead of written to the
    /// process — the wait for the process to take a write outlived the time
    /// the message was worth anything. `None` keeps today's behaviour: a
    /// queued message is always written.
    pub(super) expires_at_ms: Option<i64>,
    /// The `[AgentMux]` notes the message carries, with their keys: if the
    /// message is dropped, they are held again for the next one instead of
    /// going with it (issue #3894).
    pub(super) notes: Vec<(String, String)>,
}

impl std::ops::Deref for Deferred {
    type Target = str;
    fn deref(&self) -> &str {
        &self.line
    }
}

#[cfg(test)]
impl From<String> for Deferred {
    /// A test's queued line, from the human.
    fn from(line: String) -> Self {
        Deferred {
            line,
            record: RecordOrigin::new(
                crate::backend::message_origin::MessageOrigin::user(),
            ),
            expires_at_ms: None,
            notes: Vec::new(),
        }
    }
}

#[cfg(test)]
mod saved_copy_tests {
    use super::*;
    use crate::backend::message_origin::MessageOrigin;
    use crate::backend::storage::agent_held_messages::HeldMessage;
    use crate::backend::storage::store::Store;

    #[test]
    fn an_entry_cleared_from_the_start_queue_leaves_the_copy_unsent() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        store.conn().lock().unwrap().execute("INSERT INTO db_agents (id, name, provider) VALUES ('a', 'A', 'claude')", []).unwrap();
        let kept = HeldMessage { message_id: "m-cleared".into(), text: "hi".into(), attachments: "[]".into(), resend: false, queued_at_ms: 0, block_id: String::new(), unsent: false };
        store.held_message_add("a", &kept, 1).unwrap();
        let saved = SavedCopy::of(Some(&store), None, "b", Some("m-cleared")).map(Arc::new);
        let entry = QueuedMessage::fresh(1, "{}".into(), RecordOrigin::new(MessageOrigin::user())).saving(saved.as_ref());
        let mut queue = std::collections::VecDeque::from([entry]);
        drop(saved);
        assert!(!store.held_messages("a").unwrap()[0].unsent, "still waiting to be written");

        // A stop, a closed pane or a start that fails.
        queue.clear();

        assert!(store.held_messages("a").unwrap()[0].unsent);
    }
}
