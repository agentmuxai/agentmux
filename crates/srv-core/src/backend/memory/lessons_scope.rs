// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Which parts of an agent's finished conversations a lessons pass reads (docs/specs/SPEC_DREAMS_V2_AUTONOMOUS_PASSES_AND_HISTORY_2026_12_09.md
//! §5.6): the message ranges that the history layer's entries stand on, newer than the last lessons pass. The pass reads
//! those messages themselves, from the record, and never the entries' own words: a quote it cites is checked against what the
//! person or the agent said, not against what a model once wrote about it. Pure, so the choice is tested without a server.

use serde::{Deserialize, Serialize};

use crate::backend::storage::history_layer::Entry;

/// The kinds of entry a lesson can come from. A question left open is not a lesson yet.
pub const KINDS: [&str; 3] = ["decision", "outcome", "fact"];

/// The most entries one pass reads from: what the pass's input cap holds, with room left for the memory's own notes.
pub const MAX_ENTRIES: usize = 30;

/// The messages of one session that an entry stands on, by the position the record numbers them (the first is 0).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Range {
    pub session_id: String,
    pub first_pos: u32,
    pub last_pos: u32,
}

/// What a lessons dream keeps in its `scope`: the ranges it reads, oldest session first.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Scope {
    pub lessons: Vec<Range>,
}

/// The ranges to read: those of the current entries of a lesson's kinds that were written after `since_ms`, the newest
/// `MAX_ENTRIES` of them, with ranges of one session that touch or overlap joined into one. `entries` are newest first,
/// as the store gives them. The result is oldest session first and, inside a session, in message order.
pub fn pick(entries: &[Entry], since_ms: i64) -> Vec<Range> {
    let chosen: Vec<&Entry> = entries
        .iter()
        .filter(|e| e.created_at_ms > since_ms && KINDS.contains(&e.kind.as_str()) && !e.session_id.is_empty() && e.first_pos >= 0 && e.last_pos >= e.first_pos)
        .take(MAX_ENTRIES)
        .collect();
    // Sessions in the order they are first met when walking from the oldest entry, so the oldest text comes first.
    let mut sessions: Vec<&str> = Vec::new();
    for e in chosen.iter().rev() {
        if !sessions.contains(&e.session_id.as_str()) {
            sessions.push(&e.session_id);
        }
    }
    let mut out = Vec::new();
    for session in sessions {
        let mut spans: Vec<(u32, u32)> = chosen
            .iter()
            .filter(|e| e.session_id == session)
            .map(|e| (u32::try_from(e.first_pos).unwrap_or(u32::MAX), u32::try_from(e.last_pos).unwrap_or(u32::MAX)))
            .collect();
        spans.sort_unstable();
        let mut joined: Vec<(u32, u32)> = Vec::new();
        for (first, last) in spans {
            match joined.last_mut() {
                Some(prev) if first <= prev.1.saturating_add(1) => prev.1 = prev.1.max(last),
                _ => joined.push((first, last)),
            }
        }
        out.extend(joined.into_iter().map(|(first_pos, last_pos)| Range { session_id: session.to_string(), first_pos, last_pos }));
    }
    out
}

/// The scope as the dream keeps it.
pub fn to_json(ranges: Vec<Range>) -> String {
    serde_json::to_string(&Scope { lessons: ranges }).unwrap_or_default()
}

/// A dream's scope read back. An error says what was wrong, for the hold reason.
pub fn from_json(scope: &str) -> Result<Scope, String> {
    serde_json::from_str(scope).map_err(|e| format!("the lessons scope could not be read: {e}"))
}

/// The name a message is cited by in the pass: its session and its position, so each one is a source of its own and a
/// quote resolves to exactly one message.
pub fn source_name(session_id: &str, pos: u32) -> String {
    format!("{session_id}#{pos}")
}

#[cfg(test)]
#[path = "lessons_scope_tests.rs"]
mod tests;
