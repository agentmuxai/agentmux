// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What the History view shows of an agent's layer (SPEC_DREAMS_V2 §5.7), worked out from the store's rows: the topic index
//! with how many current entries each holds, and the passes that wrote them. Pure, so the view's answer is tested without a
//! server.

use serde::Serialize;

use crate::backend::storage::history_layer::{read_outcome, Entry, ReadRow, Topic};

/// One topic of the index, with what it holds now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TopicSummary {
    pub id: String,
    pub name: String,
    pub description: String,
    pub last_seen_ms: i64,
    /// The current entries filed under it (an undone pass's are not counted).
    pub entries: usize,
}

/// One pass, from the chunks it read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PassSummary {
    pub pass_id: String,
    /// When its last chunk was read.
    pub at_ms: i64,
    pub chunks: usize,
    /// Chunks read to an end (entries recorded, or no text).
    pub done: usize,
    pub failed: usize,
    pub held: usize,
    pub entries: i64,
    pub dropped: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    /// Micro-dollars over the calls with a known price; `None` when none had one (a person's plan). The view never shows it as
    /// a dollar figure.
    pub cost_micro_usd: Option<i64>,
    /// The sessions it read, once each.
    pub sessions: Vec<String>,
}

/// The topic index: the one that came up last first, each with its current entry count. `topics` and `entries` are what the
/// store returned for the agent.
pub fn topic_index(topics: &[Topic], entries: &[Entry]) -> Vec<TopicSummary> {
    let mut out: Vec<TopicSummary> = topics
        .iter()
        .map(|t| TopicSummary {
            id: t.id.clone(),
            name: t.name.clone(),
            description: t.description.clone(),
            last_seen_ms: t.last_seen_ms,
            entries: entries.iter().filter(|e| e.topic_id == t.id).count(),
        })
        .collect();
    out.sort_by(|a, b| b.last_seen_ms.cmp(&a.last_seen_ms).then_with(|| a.id.cmp(&b.id)));
    out
}

/// The passes in `reads`, the one read last first.
pub fn passes(reads: &[ReadRow]) -> Vec<PassSummary> {
    let mut out: Vec<PassSummary> = Vec::new();
    for r in reads {
        let at = match out.iter().position(|p| p.pass_id == r.pass_id) {
            Some(i) => i,
            None => {
                out.push(PassSummary {
                    pass_id: r.pass_id.clone(),
                    at_ms: r.at_ms,
                    chunks: 0,
                    done: 0,
                    failed: 0,
                    held: 0,
                    entries: 0,
                    dropped: 0,
                    input_tokens: 0,
                    output_tokens: 0,
                    cost_micro_usd: None,
                    sessions: Vec::new(),
                });
                out.len() - 1
            }
        };
        let p = &mut out[at];
        p.at_ms = p.at_ms.max(r.at_ms);
        p.chunks += 1;
        match r.outcome.as_str() {
            read_outcome::RECORDED | read_outcome::NOTHING => p.done += 1,
            read_outcome::HELD => p.held += 1,
            _ => p.failed += 1,
        }
        p.entries += r.entries;
        p.dropped += r.dropped;
        p.input_tokens += r.input_tokens;
        p.output_tokens += r.output_tokens;
        if let Some(c) = r.cost_micro_usd {
            p.cost_micro_usd = Some(p.cost_micro_usd.unwrap_or(0) + c);
        }
        if !p.sessions.contains(&r.session_id) {
            p.sessions.push(r.session_id.clone());
        }
    }
    out.sort_by(|a, b| b.at_ms.cmp(&a.at_ms).then_with(|| a.pass_id.cmp(&b.pass_id)));
    out
}

#[cfg(test)]
#[path = "history_view_tests.rs"]
mod tests;
