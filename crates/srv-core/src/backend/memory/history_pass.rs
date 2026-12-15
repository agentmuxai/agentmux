// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! One history pass of one agent: the chunks of its ended sessions, read newest first, each through `history_runner`, under
//! a budget (SPEC_DREAMS_V2 §5.3, §7.2).
//!
//! The driver plans the chunks (`history_chunks::plan_night`), leaves out the ones a pass already read to an end, reads at
//! most `max_chunks` of the rest, and records each read in the layer's `db_history_reads` (what it produced, what it
//! used), which is both the pass's record and the mark that a chunk need not be read again. It stops when
//!
//! - the pass has spent its budget (counting only calls with a known price; a call on a person's plan has no price and is
//!   limited by tokens, through the chunk cap and `max_chunks`),
//! - the route cannot take a call (the chunk is left for another night: it is `held`, and read again later), or
//! - three chunks in a row fail (a broken route or prompt must not burn through a backlog).
//!
//! What is left over is counted, so the caller can say `held: nightly budget` and work it off the next night, newest
//! first. The record is read through a function the caller passes in (its read-only handle); this module writes only the
//! layer. The model call is a parameter too.

use std::future::Future;

use super::dream_budget::micro_usd;
use super::dream_prompt::Caps;
use super::dream_record::{RecordLine, SessionSpan};
use super::dream_runner::{CallFailed, ModelAnswer};
use super::history_chunks::{plan_night, Chunk};
use super::history_runner::{run_chunk, ChunkEnd, ChunkPass};
use crate::backend::storage::history_layer::{read_outcome, ReadRow};
use crate::backend::storage::store::Store;

/// How many chunks in a row may fail before the pass stops.
pub const MAX_FAILED_IN_A_ROW: usize = 3;

/// What a pass reads and the limits it works under.
pub struct PassPlan<'a> {
    pub agent_id: &'a str,
    pub pass_id: &'a str,
    /// The agent's sessions in the record.
    pub sessions: &'a [SessionSpan],
    pub caps: &'a Caps,
    /// The most chunks one pass reads (the call budget of the night).
    pub max_chunks: usize,
    /// The most the pass may spend, in millionths of a dollar, over calls with a known price: the pass cap or what is left
    /// of the agent's day, whichever is less (the caller works it out).
    pub budget_micro_usd: u64,
}

/// How the pass ended, for its record and for the Dreams list.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PassEnd {
    /// Chunks read to an end: entries recorded (possibly none).
    pub recorded_chunks: usize,
    pub entries: usize,
    pub topics: usize,
    pub dropped: usize,
    pub failed_chunks: usize,
    /// Chunks a pass had already read, left out.
    pub skipped_done: usize,
    /// Chunks that were left for another night: past `max_chunks`, past the budget, or after a stop.
    pub left_over: usize,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub spent_micro_usd: u64,
    /// The budget was used up.
    pub capped: bool,
    /// The route could not take a call: why.
    pub held: Option<String>,
    /// The pass stopped for another reason: why.
    pub stopped: Option<String>,
}

/// The share of the input cap a chunk of lines may take, in percent; the instructions and the topic list take the rest.
/// The prompt packer still cuts what does not fit and names it.
const CHUNK_SHARE_PCT: u64 = 75;

fn row_of(pass: &PassPlan, c: &Chunk, outcome: &str, (entries, dropped): (usize, usize), used: Option<&ModelAnswer>, note: &str, now_ms: i64) -> ReadRow {
    ReadRow {
        agent_id: pass.agent_id.into(),
        session_id: c.session_id.clone(),
        from_ms: c.from_ms,
        to_ms: c.to_ms,
        pass_id: pass.pass_id.into(),
        outcome: outcome.into(),
        entries: entries as i64,
        dropped: dropped as i64,
        input_tokens: used.map_or(0, |u| u.input_tokens as i64),
        output_tokens: used.map_or(0, |u| u.output_tokens as i64),
        cost_micro_usd: used.and_then(|u| u.cost_usd).map(|c| micro_usd(c) as i64),
        model: used.map(|u| u.model.clone()).unwrap_or_default(),
        note: note.chars().take(500).collect(),
        at_ms: now_ms,
    }
}

/// Run one pass. `lines_of(session, from_ms, to_ms)` reads the record's trusted lines of a session in a range, oldest first;
/// `call` receives a prompt and makes the model call. An `Err` is a store failure the caller should log: rows already
/// written stay under the pass's id.
pub async fn run_pass<L, C, Fut>(store: &Store, pass: &PassPlan<'_>, now_ms: i64, lines_of: L, mut call: C) -> Result<PassEnd, String>
where
    L: Fn(&str, i64, i64) -> Result<Vec<RecordLine>, String>,
    C: FnMut(String) -> Fut,
    Fut: Future<Output = Result<ModelAnswer, CallFailed>>,
{
    let cap_tokens = pass.caps.max_input_tokens * CHUNK_SHARE_PCT / 100;
    let (planned, _) = plan_night(
        pass.sessions,
        |sid| lines_of(sid, 0, i64::MAX).unwrap_or_default(),
        cap_tokens,
        pass.caps.bytes_per_token_tenths,
        usize::MAX,
    );
    let mut end = PassEnd::default();
    let mut todo: Vec<Chunk> = Vec::new();
    for c in planned {
        if store.history_chunk_done(pass.agent_id, &c.session_id, c.from_ms, c.to_ms).map_err(|e| e.to_string())? {
            end.skipped_done += 1;
        } else {
            todo.push(c);
        }
    }
    if todo.len() > pass.max_chunks {
        end.left_over = todo.len() - pass.max_chunks;
        todo.truncate(pass.max_chunks);
    }

    let mut failed_in_a_row = 0usize;
    let total = todo.len();
    for (i, c) in todo.iter().enumerate() {
        if end.spent_micro_usd >= pass.budget_micro_usd {
            end.capped = true;
            end.left_over += total - i;
            break;
        }
        let lines = match lines_of(&c.session_id, c.from_ms, c.to_ms) {
            Ok(l) => l,
            Err(why) => {
                store.history_read_put(&row_of(pass, c, read_outcome::FAILED, (0, 0), None, &format!("the record could not be read: {why}"), now_ms)).map_err(|e| e.to_string())?;
                end.failed_chunks += 1;
                failed_in_a_row += 1;
                if failed_in_a_row >= MAX_FAILED_IN_A_ROW {
                    end.stopped = Some(format!("{MAX_FAILED_IN_A_ROW} chunks in a row failed"));
                    end.left_over += total - i - 1;
                    break;
                }
                continue;
            }
        };
        let chunk_pass = ChunkPass {
            agent_id: pass.agent_id,
            pass_id: pass.pass_id,
            chunk_no: i as u32,
            session_id: &c.session_id,
            sessions: pass.sessions,
            lines: &lines,
            caps: pass.caps,
        };
        let r = run_chunk(store, &chunk_pass, now_ms, |prompt| call(prompt)).await?;
        if let Some(u) = &r.used {
            end.input_tokens += u.input_tokens;
            end.output_tokens += u.output_tokens;
            end.spent_micro_usd += u.cost_usd.map_or(0, micro_usd);
        }
        let notes = r.caps_hit.join("; ");
        match &r.end {
            ChunkEnd::Recorded { entries, topics, dropped } => {
                store.history_read_put(&row_of(pass, c, read_outcome::RECORDED, (*entries, *dropped), r.used.as_ref(), &notes, now_ms)).map_err(|e| e.to_string())?;
                end.recorded_chunks += 1;
                end.entries += entries;
                end.topics += topics;
                end.dropped += dropped;
                failed_in_a_row = 0;
            }
            ChunkEnd::Nothing => {
                store.history_read_put(&row_of(pass, c, read_outcome::NOTHING, (0, 0), None, "", now_ms)).map_err(|e| e.to_string())?;
                failed_in_a_row = 0;
            }
            ChunkEnd::Held(why) => {
                store.history_read_put(&row_of(pass, c, read_outcome::HELD, (0, 0), r.used.as_ref(), why, now_ms)).map_err(|e| e.to_string())?;
                end.held = Some(why.clone());
                end.left_over += total - i;
                break;
            }
            ChunkEnd::Failed(why) => {
                store.history_read_put(&row_of(pass, c, read_outcome::FAILED, (0, 0), r.used.as_ref(), why, now_ms)).map_err(|e| e.to_string())?;
                end.failed_chunks += 1;
                failed_in_a_row += 1;
                if failed_in_a_row >= MAX_FAILED_IN_A_ROW {
                    end.stopped = Some(format!("{MAX_FAILED_IN_A_ROW} chunks in a row failed"));
                    end.left_over += total - i - 1;
                    break;
                }
            }
        }
    }
    Ok(end)
}

#[cfg(test)]
#[path = "history_pass_tests.rs"]
mod tests;
