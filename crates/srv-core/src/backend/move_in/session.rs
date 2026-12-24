// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! One session as every parser hands it back: the canonical light form Move in hashes, numbers and
//! imports (§7.2 of the spec). The raw records stay the source of truth; this is the derived shape the
//! inventory counts and the dedupe compares, so a source-format change does not change a session's
//! identity.

use serde::Serialize;
use sha2::{Digest, Sha256};

/// Who wrote a message. `Tool` is a result the harness recorded (a command's output, a file it read),
/// which is kept for the record and never read by a model pass (§10.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    User,
    Assistant,
    System,
    Tool,
}

impl Role {
    pub fn name(self) -> &'static str {
        match self {
            Role::User => "user",
            Role::Assistant => "assistant",
            Role::System => "system",
            Role::Tool => "tool",
        }
    }
}

/// One message of a session, text only. A tool call keeps its name (never its arguments here: the raw
/// file has them, and this shape exists to count and hash).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Message {
    pub role: Role,
    pub text: String,
    /// The tool a `Tool` message came from, when the source names one.
    pub tool: Option<String>,
    /// When the source stamps it, in Unix milliseconds.
    pub at_ms: Option<i64>,
}

/// A parsed session: what the inventory reports and the plan records. `bytes` is the size on disk, as
/// the person sees it; `messages` is what could be read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    /// The tool's id (`claude_code`, `codex`, ...).
    pub tool: String,
    /// The id the tool itself gave the session, when it has one.
    pub session_id: String,
    /// The file or folder the session was read from.
    pub path: String,
    /// The folder the work happened in, when the source records one.
    pub cwd: Option<String>,
    pub started_ms: Option<i64>,
    pub ended_ms: Option<i64>,
    pub messages: Vec<Message>,
    pub bytes: u64,
    /// Messages past [`MAX_SESSION_MESSAGES`] that the parser dropped rather than kept. Non-zero means this
    /// session was read only partly: its hash and counts cover the kept prefix only, and the inventory lists
    /// it as not fully read instead of a silent full parse (#50069).
    #[serde(default)]
    pub dropped_messages: usize,
}

/// The most messages one session may contribute to its hash and its counts. A runaway session (a loop
/// that wrote a million lines) is still one session; this keeps a dry run's memory bounded, and the
/// count says when it was reached.
pub const MAX_SESSION_MESSAGES: usize = 200_000;

impl Session {
    /// The session's content hash: SHA-256 over its canonical messages in order, each field
    /// length-delimited so no two different message lists hash the same bytes. Versions of one session
    /// (a rewrite, a compaction) hash differently; a growing session's tail is handled by the importer,
    /// not by this hash (§7.2).
    pub fn content_hash(&self) -> String {
        let mut h = Sha256::new();
        h.update(b"move-in/session/1\n");
        // The form Claude Code's lines are stored in changed (tool results, summaries and notes are no longer the
        // person's lines): a session read before that is a different version of it and is imported again.
        if self.tool == "claude_code" {
            h.update(b"form/2\n");
        }
        for m in &self.messages {
            h.update(m.role.name().as_bytes());
            h.update([0]);
            let tool = m.tool.as_deref().unwrap_or("");
            h.update((tool.len() as u64).to_le_bytes());
            h.update(tool.as_bytes());
            h.update((m.text.len() as u64).to_le_bytes());
            h.update(m.text.as_bytes());
        }
        // How much was dropped past the cap is part of what was read: two sessions sharing a kept prefix but
        // differing beyond it must not hash alike and dedupe into one (#50069). Only mixed in when non-zero,
        // so every under-cap session keeps the hash it had before the cap was counted.
        if self.dropped_messages > 0 {
            h.update((self.dropped_messages as u64).to_le_bytes());
        }
        format!("{:x}", h.finalize())
    }

    /// The first eight hex digits of [`content_hash`](Self::content_hash): the path segment that keeps
    /// two versions of one session apart in an append-only zone (§7.2).
    pub fn short_hash(&self) -> String {
        self.content_hash().chars().take(8).collect()
    }

    /// The dates the inventory shows: from the messages' own stamps, or the session's range.
    pub fn date_range(&self) -> (Option<i64>, Option<i64>) {
        let first = self.messages.iter().find_map(|m| m.at_ms);
        let last = self.messages.iter().rev().find_map(|m| m.at_ms);
        (first.or(self.started_ms), last.or(self.ended_ms))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(messages: Vec<Message>) -> Session {
        Session {
            tool: "claude_code".into(),
            session_id: "s1".into(),
            path: "/h/s1.jsonl".into(),
            cwd: None,
            started_ms: None,
            ended_ms: None,
            messages,
            bytes: 10,
            dropped_messages: 0,
        }
    }

    fn m(role: Role, text: &str, tool: Option<&str>) -> Message {
        Message { role, text: text.into(), tool: tool.map(str::to_string), at_ms: None }
    }

    #[test]
    fn a_hash_is_the_same_for_the_same_messages_and_changes_with_any_of_them() {
        let a = session(vec![m(Role::User, "hi", None), m(Role::Assistant, "hello", None)]);
        let b = a.clone();
        assert_eq!(a.content_hash(), b.content_hash());
        assert_eq!(a.short_hash().len(), 8);
        assert!(a.content_hash().starts_with(&a.short_hash()));

        let mut c = a.clone();
        c.messages[1].text = "hello!".into();
        assert_ne!(a.content_hash(), c.content_hash());
        let mut d = a.clone();
        d.messages.push(m(Role::User, "more", None));
        assert_ne!(a.content_hash(), d.content_hash());
        // Nothing dropped: the hash is exactly what it was before dropped messages were counted (#50069).
        let mut e = a.clone();
        e.dropped_messages = 3;
        assert_ne!(a.content_hash(), e.content_hash(), "only an over-cap session's hash changes");
        let mut e = a.clone();
        e.messages[0].role = Role::System;
        assert_ne!(a.content_hash(), e.content_hash());
    }

    #[test]
    fn a_boundary_cannot_be_moved_between_fields() {
        // The same characters split differently must not collide: each field is length-delimited.
        let a = session(vec![m(Role::User, "ab", Some("c"))]);
        let b = session(vec![m(Role::User, "a", Some("bc"))]);
        assert_ne!(a.content_hash(), b.content_hash());
        let c = session(vec![m(Role::User, "ab", None), m(Role::Assistant, "", None)]);
        let d = session(vec![m(Role::User, "ab", None)]);
        assert_ne!(c.content_hash(), d.content_hash(), "a trailing empty message is still a message");
    }

    #[test]
    fn the_date_range_prefers_the_messages_own_stamps() {
        let mut s = session(vec![m(Role::User, "a", None), m(Role::Assistant, "b", None)]);
        s.started_ms = Some(5);
        s.ended_ms = Some(9);
        assert_eq!(s.date_range(), (Some(5), Some(9)));
        s.messages[0].at_ms = Some(10);
        s.messages[1].at_ms = Some(20);
        assert_eq!(s.date_range(), (Some(10), Some(20)));
    }
}
