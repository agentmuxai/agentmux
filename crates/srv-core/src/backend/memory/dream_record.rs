// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A read-only handle to an agent's condensed record, for a pass that reads what was said (SPEC_DREAMS_V2 §5.3, §5.5).
//!
//! The record is the history store's lossless form of every conversation (`history::record`). A pass that reads it, the
//! history dream and a skills pass, gets this handle and nothing more: it lists an agent's sessions in a time range and
//! reads the trusted text of one session in a time range. It has no write and no delete: the handle holds only the record's
//! reader, which has none, so a pass cannot change the record whatever the model answers (a test reads and compares the
//! store before and after).
//!
//! **Trusted text only.** The person's messages and the agent's own text, under the labels v1 uses (`label::PERSON`,
//! `label::AGENT`). Tool calls and results are not returned at all. A user line counts as the person's only when AgentMux
//! signed its origin as the person (typed in the pane, or a Swarm broadcast): a jekt from another agent, a service, a
//! schedule or a task is another's text, and a line whose origin cannot be proved is left out and counted (`unverified`),
//! never guessed to be the person's.
//!
//! **A source position** is the index of a message among the session's messages in the record's order. It is stable while
//! the record only grows, and a quote is cited by session id and position.
//!
//! **A session still running is not read.** A session is `ended` once its conversation was archived, or a later session
//! started in the same conversation. The caller reads only ended sessions.

use super::dream_proposal::label;
use crate::backend::blockcontroller::health::TriggerKind;
use crate::backend::history::record::{AgentRecords, RecordSession};

/// One session of an agent, as the record holds it.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionSpan {
    pub session_id: String,
    /// Receive times of its first and last lines (unix ms); 0 = unknown.
    pub first_ms: i64,
    pub last_ms: i64,
    /// Its conversation was archived, or a later session started after it: nothing more will be added.
    pub ended: bool,
    pub cwd: Option<String>,
}

/// One message of trusted text.
#[derive(Debug, Clone, PartialEq)]
pub struct RecordLine {
    /// The message's index among the session's messages (see the module doc).
    pub pos: u32,
    /// When it was received (unix ms).
    pub ms: i64,
    /// `label::PERSON` or `label::AGENT`.
    pub label: &'static str,
    pub text: String,
}

/// What a read of one session in a time range returned.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TrustedRead {
    pub lines: Vec<RecordLine>,
    /// User lines left out because AgentMux did not sign them as the person's (jekts, unsigned lines).
    pub unverified: u32,
    /// Messages in the session whose receive time is unknown: they cannot be placed in a time range, so they are left out.
    pub undated: u32,
    /// Record lines that could not be read.
    pub skipped: u32,
}

/// The read-only handle. Made by `HistoryService::record_handle`.
pub struct RecordHandle<'a> {
    records: &'a AgentRecords,
}

impl<'a> RecordHandle<'a> {
    pub(crate) fn new(records: &'a AgentRecords) -> Self {
        Self { records }
    }

    /// Agent `uid`'s sessions that have text in `[from_ms, to_ms)`, newest last activity first, with what could not be read.
    /// A session the record only knows from the segment log (no text) is not listed.
    pub fn sessions(&self, uid: &str, from_ms: i64, to_ms: i64) -> (Vec<SessionSpan>, Vec<String>) {
        let (all, problems) = self.records.sessions_of(uid);
        let open = open_session(&all);
        let spans = all
            .iter()
            .filter(|s| !s.ranges.is_empty() && overlaps(s, from_ms, to_ms))
            .map(|s| SessionSpan {
                session_id: s.session_id.clone(),
                first_ms: s.first_ms,
                last_ms: s.last_ms,
                ended: !in_current_zone(s) || open.as_deref() != Some(s.session_id.as_str()),
                cwd: s.cwd.clone(),
            })
            .collect();
        (spans, problems)
    }

    /// The trusted text of `session_id` received in `[from_ms, to_ms)`, oldest first. An unknown session reads nothing.
    pub fn read(&self, uid: &str, session_id: &str, from_ms: i64, to_ms: i64) -> Result<TrustedRead, String> {
        let (all, _) = self.records.sessions_of(uid);
        let Some(session) = all.iter().find(|s| s.session_id == session_id) else {
            return Ok(TrustedRead::default());
        };
        let (messages, skipped) = self.records.read(session).map_err(|e| e.to_string())?;
        let mut out = TrustedRead { skipped, ..TrustedRead::default() };
        for (pos, m) in messages.into_iter().enumerate() {
            let who = match m.role.as_str() {
                "assistant" => label::AGENT,
                "user" if matches!(m.origin, Some(TriggerKind::User | TriggerKind::Broadcast)) => label::PERSON,
                "user" => {
                    out.unverified += 1;
                    continue;
                }
                _ => continue,
            };
            if m.content.trim().is_empty() {
                continue;
            }
            if m.timestamp <= 0 {
                out.undated += 1;
                continue;
            }
            if m.timestamp < from_ms || m.timestamp >= to_ms {
                continue;
            }
            out.lines.push(RecordLine { pos: pos as u32, ms: m.timestamp, label: who, text: m.content });
        }
        Ok(out)
    }
}

fn overlaps(s: &RecordSession, from_ms: i64, to_ms: i64) -> bool {
    s.last_ms >= from_ms && (s.first_ms == 0 || s.first_ms < to_ms)
}

fn in_current_zone(s: &RecordSession) -> bool {
    s.ranges.iter().any(|(zone, _, _)| zone.ends_with(":current"))
}

/// The session the current conversation is running now: the last one with a line in it. The others in it have ended.
/// `sessions_of` lists newest last activity first, and the later session first when two share a time (one receive time
/// can stamp several lines), so the first one in the current zone is the one running.
fn open_session(all: &[RecordSession]) -> Option<String> {
    all.iter().find(|s| in_current_zone(s)).map(|s| s.session_id.clone())
}

#[cfg(test)]
#[path = "dream_record_tests.rs"]
mod tests;
