// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! One chunk of a history dream, from the lines it reads to the entries recorded in the layer (SPEC_DREAMS_V2 §5.3, §5.4).
//!
//! The caller reads the chunk's trusted lines through the record's read-only handle and passes them in; this module builds
//! the prompt (`history_prompt`), makes the one model call through a function the caller supplies, checks the answer
//! (`history_answer`) and writes the kept topics and entries to the layer under the pass's id, so the pass can be undone
//! as a whole (`Store::history_undo_pass`). It holds no handle to the record and writes nothing to it.
//!
//! The model call is a parameter, so the runner has no account, no CLI and no spend of its own; a test passes a fake. What
//! the call used is returned, so the caller records the spend and keeps the pass's budget (a later step).
//!
//! How a chunk ends: `Recorded` (the answer was the schema; entries, possibly none, are in the layer), `Nothing` (no text to
//! read), `Held` (the route could not take the call; try again), `Failed` (the prompt could not be built, the call failed,
//! or the answer was not the schema).

use std::future::Future;

use super::dream_prompt::Caps;
use super::dream_record::{RecordLine, SessionSpan};
use super::dream_runner::{CallFailed, ModelAnswer};
use super::history_answer::{self, folded};
use super::history_prompt::{self, Input, Refused};
use crate::backend::storage::history_layer::{Entry, Topic};
use crate::backend::storage::store::Store;

/// What one chunk reads.
pub struct ChunkPass<'a> {
    pub agent_id: &'a str,
    /// The pass's id: the layer rows this chunk writes carry it, and it seeds the prompt's block marker. The chunks of one
    /// pass share it, so undoing the pass undoes them all.
    pub pass_id: &'a str,
    /// Which chunk of the pass this is: it keeps the ids of the rows this chunk writes apart from another chunk's.
    pub chunk_no: u32,
    pub session_id: &'a str,
    /// The record's sessions of the agent: the link check needs the session to have ended.
    pub sessions: &'a [SessionSpan],
    /// The chunk's trusted lines, oldest first.
    pub lines: &'a [RecordLine],
    pub caps: &'a Caps,
}

/// Where the chunk is when `run_chunk` returns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChunkEnd {
    /// The entries and topics the answer kept are in the layer.
    Recorded { entries: usize, topics: usize, dropped: usize },
    /// There was no text to read: nothing was sent.
    Nothing,
    /// The route could not take the call (signed out, at its limit): nothing was recorded, and a later trigger tries again.
    Held(String),
    Failed(String),
}

/// What `run_chunk` returns: how the chunk ended, what the call used (even when the answer was refused: the spend
/// happened), and what the prompt left out or the check dropped, one line each, for the pass's record.
#[derive(Debug, Clone)]
pub struct ChunkResult {
    pub end: ChunkEnd,
    pub used: Option<ModelAnswer>,
    pub caps_hit: Vec<String>,
}

fn result(end: ChunkEnd, used: Option<ModelAnswer>, caps_hit: Vec<String>) -> Result<ChunkResult, String> {
    Ok(ChunkResult { end, used, caps_hit })
}

/// Run one chunk. `call` receives the prompt and makes the model call; it is not called when there is nothing to read. An
/// `Err` is a store failure the caller should log; rows already written stay under the pass's id and can be undone.
pub async fn run_chunk<F, Fut>(store: &Store, pass: &ChunkPass<'_>, now_ms: i64, call: F) -> Result<ChunkResult, String>
where
    F: FnOnce(String) -> Fut,
    Fut: Future<Output = Result<ModelAnswer, CallFailed>>,
{
    let topics = store.history_topics(pass.agent_id).map_err(|e| e.to_string())?;
    let known = store.history_entries(pass.agent_id, None).map_err(|e| e.to_string())?;
    let known_texts: Vec<String> = known.iter().map(|e| e.text.clone()).collect();

    let built = match history_prompt::build(&Input { dream_id: pass.pass_id, lines: pass.lines, topics: &topics }, pass.caps) {
        Ok(b) => b,
        Err(Refused::Nothing) => return result(ChunkEnd::Nothing, None, Vec::new()),
        Err(e) => return result(ChunkEnd::Failed(format!("the prompt was not built: {e:?}")), None, Vec::new()),
    };
    let mut caps_hit = built.caps_hit.clone();

    let answer = match call(built.prompt.clone()).await {
        Ok(a) => a,
        Err(e) => {
            let end = if e.skip {
                ChunkEnd::Held(format!("skipped: {}", e.reason))
            } else {
                ChunkEnd::Failed(format!("the model call failed: {}", e.reason))
            };
            return result(end, e.spent, caps_hit);
        }
    };

    let ctx = history_answer::Context {
        session_id: pass.session_id,
        sessions: pass.sessions,
        carried: &built.carried,
        known_topics: &topics,
        known_texts: &known_texts,
    };
    let outcome = match history_answer::validate(&answer.text, &ctx) {
        Ok(o) => o,
        Err(why) => return result(ChunkEnd::Failed(format!("the answer was refused: {why}")), Some(answer), caps_hit),
    };
    caps_hit.extend(outcome.dropped.iter().map(|d| format!("entry {} dropped: {}", d.index, d.why)));
    if !outcome.note.trim().is_empty() {
        caps_hit.push(format!("the model also said: {}", outcome.note.chars().take(300).collect::<String>()));
    }

    // A topic's id: an existing one keeps its own; a new one is made from the pass and chunk, so it is the same on no
    // other pass and never collides.
    let mut by_name: Vec<(String, String)> = topics.iter().map(|t| (folded(&t.name), t.id.clone())).collect();
    for (n, t) in outcome.topics.iter().enumerate() {
        let id = format!("{}-c{}-t{n}", pass.pass_id, pass.chunk_no);
        store
            .history_topic_put(&Topic { agent_id: pass.agent_id.into(), id: id.clone(), name: t.name.clone(), description: t.description.clone(), last_seen_ms: now_ms })
            .map_err(|e| e.to_string())?;
        by_name.push((folded(&t.name), id));
    }
    let mut touched: Vec<String> = Vec::new();
    let mut written = 0usize;
    for (n, e) in outcome.entries.iter().enumerate() {
        let Some(topic_id) = by_name.iter().find(|(name, _)| *name == folded(&e.topic)).map(|(_, id)| id.clone()) else {
            caps_hit.push(format!("entry {n} dropped: topic has no id"));
            continue;
        };
        store
            .history_entry_put(&Entry {
                agent_id: pass.agent_id.into(),
                id: format!("{}-c{}-e{n}", pass.pass_id, pass.chunk_no),
                topic_id: topic_id.clone(),
                kind: e.kind.clone(),
                text: e.text.clone(),
                session_id: pass.session_id.into(),
                first_pos: i64::from(e.first_pos),
                last_pos: i64::from(e.last_pos),
                quote: e.quote.clone(),
                pass_id: pass.pass_id.into(),
                created_at_ms: now_ms,
                ..Default::default()
            })
            .map_err(|e| e.to_string())?;
        written += 1;
        if !touched.contains(&topic_id) {
            touched.push(topic_id);
        }
    }
    // A topic an entry was filed under came up now. (A new topic was written with the time already.)
    for t in topics.iter().filter(|t| touched.contains(&t.id)) {
        store.history_topic_put(&Topic { last_seen_ms: now_ms, ..t.clone() }).map_err(|e| e.to_string())?;
    }
    result(ChunkEnd::Recorded { entries: written, topics: outcome.topics.len(), dropped: outcome.dropped.len() }, Some(answer), caps_hit)
}

#[cfg(test)]
#[path = "history_runner_tests.rs"]
mod tests;
