// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Cutting what a history dream reads into chunks (SPEC_DREAMS_V2 §5.3): "a session larger than the input cap is read in
//! chunks by time range, each producing partial entries that a final step joins. Chunks are bounded by the nightly budget
//! (§7); a backlog is worked off over nights, newest sessions first."
//!
//! Pure over the lines the record handle returned (`dream_record`): it decides where a session is cut, and nothing else. A
//! chunk is a time range `[from_ms, to_ms)` of one session, which is exactly what `RecordHandle::read` takes, so reading a
//! chunk returns the lines counted here and the chunks of a session together hold every line once.
//!
//! **Cuts fall between receive times, never inside one.** The record stamps several lines with one time, and a time range
//! cannot tell them apart, so lines that share a time stay together. A group of lines that alone is over the cap is a chunk
//! of its own, marked `oversize`; the prompt packer cuts what does not fit, the chunker does not drop text.

use super::dream_prompt::tokens_at;
use super::dream_record::{RecordLine, SessionSpan};

/// What a line costs beyond its text: its label, its position and the line break in the prompt, in tokens.
pub const LINE_OVERHEAD_TOKENS: u64 = 6;

/// One time range of one session, read by one call of the model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chunk {
    pub session_id: String,
    /// The range to give `RecordHandle::read`: from here, up to but not including `to_ms`.
    pub from_ms: i64,
    pub to_ms: i64,
    /// How many lines it holds.
    pub lines: usize,
    /// The first and last message position among them.
    pub first_pos: u32,
    pub last_pos: u32,
    /// An estimate of its size in the prompt, at the route's rate.
    pub est_tokens: u64,
    /// One time's lines alone are over the cap.
    pub oversize: bool,
}

fn line_tokens(l: &RecordLine, rate_tenths: u64) -> u64 {
    tokens_at(&l.text, rate_tenths) + LINE_OVERHEAD_TOKENS
}

/// Cut one session's lines (oldest first, as `RecordHandle::read` returns them) into chunks of at most `cap_tokens`, at
/// `rate_tenths` bytes per token (tenths). No lines, no chunks.
pub fn chunk_session(session_id: &str, lines: &[RecordLine], cap_tokens: u64, rate_tenths: u64) -> Vec<Chunk> {
    let mut chunks: Vec<Chunk> = Vec::new();
    // The lines of one receive time, in a run.
    let mut groups: Vec<&[RecordLine]> = Vec::new();
    let mut start = 0;
    for i in 1..=lines.len() {
        if i == lines.len() || lines[i].ms != lines[start].ms {
            groups.push(&lines[start..i]);
            start = i;
        }
    }
    let mut open: Option<(usize, usize, u64)> = None; // first group, last group (inclusive), tokens
    let flush = |chunks: &mut Vec<Chunk>, groups: &[&[RecordLine]], first: usize, last: usize, tokens: u64| {
        let run = &groups[first..=last];
        let all = run.iter().flat_map(|g| g.iter());
        chunks.push(Chunk {
            session_id: session_id.to_string(),
            from_ms: run[0][0].ms,
            to_ms: 0, // set below, once the next chunk's start is known
            lines: run.iter().map(|g| g.len()).sum(),
            first_pos: all.clone().map(|l| l.pos).min().unwrap_or(0),
            last_pos: all.map(|l| l.pos).max().unwrap_or(0),
            est_tokens: tokens,
            oversize: tokens > cap_tokens,
        });
    };
    for (i, g) in groups.iter().enumerate() {
        let size: u64 = g.iter().map(|l| line_tokens(l, rate_tenths)).sum();
        match open.take() {
            Some((first, last, tokens)) if tokens + size <= cap_tokens => open = Some((first, last + 1, tokens + size)),
            Some((first, last, tokens)) => {
                flush(&mut chunks, &groups, first, last, tokens);
                open = Some((i, i, size));
            }
            None => open = Some((i, i, size)),
        }
    }
    if let Some((first, last, tokens)) = open {
        flush(&mut chunks, &groups, first, last, tokens);
    }
    // Each chunk ends where the next begins; the last one just past its last line.
    for i in 0..chunks.len() {
        chunks[i].to_ms = chunks.get(i + 1).map_or_else(|| lines[lines.len() - 1].ms + 1, |next| next.from_ms);
    }
    chunks
}

/// The sessions a history dream may read, newest first: only those that have ended, with the one that ended last first, so a
/// backlog is worked off from the newest night back.
pub fn read_order(sessions: &[SessionSpan]) -> Vec<&SessionSpan> {
    let mut ended: Vec<&SessionSpan> = sessions.iter().filter(|s| s.ended).collect();
    ended.sort_by(|a, b| b.last_ms.cmp(&a.last_ms).then_with(|| a.session_id.cmp(&b.session_id)));
    ended
}

/// The chunks of a night: the sessions in [`read_order`], each cut, taken in that order until the budget of `max_chunks` calls
/// is used. `lines_of` returns a session's trusted lines (the record handle's read). Returns the chunks to read, and how many
/// were left for another night.
pub fn plan_night(
    sessions: &[SessionSpan],
    lines_of: impl Fn(&str) -> Vec<RecordLine>,
    cap_tokens: u64,
    rate_tenths: u64,
    max_chunks: usize,
) -> (Vec<Chunk>, usize) {
    let mut planned = Vec::new();
    let mut left = 0;
    for s in read_order(sessions) {
        // A session is read oldest chunk first, so the partial entries join in the order things were said.
        for c in chunk_session(&s.session_id, &lines_of(&s.session_id), cap_tokens, rate_tenths) {
            if planned.len() < max_chunks {
                planned.push(c);
            } else {
                left += 1;
            }
        }
    }
    (planned, left)
}

#[cfg(test)]
#[path = "history_chunks_tests.rs"]
mod tests;
