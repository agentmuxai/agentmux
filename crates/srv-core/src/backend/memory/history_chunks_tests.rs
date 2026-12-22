// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::memory::dream_prompt::BYTES_PER_TOKEN_TENTHS;
use crate::backend::memory::dream_proposal::label;

/// A line of `bytes` characters, which costs `bytes / 2.2` tokens at the measured rate, plus the overhead.
fn line(pos: u32, ms: i64, bytes: usize) -> RecordLine {
    RecordLine { pos, ms, label: label::PERSON, text: "x".repeat(bytes) }
}

fn cost(bytes: usize) -> u64 {
    tokens_at(&"x".repeat(bytes), BYTES_PER_TOKEN_TENTHS) + LINE_OVERHEAD_TOKENS
}

fn span(id: &str, last_ms: i64, ended: bool) -> SessionSpan {
    SessionSpan { session_id: id.into(), first_ms: 1, last_ms, ended, cwd: None }
}

#[test]
fn a_session_under_the_cap_is_one_chunk_that_reads_all_of_it() {
    let lines = vec![line(0, 100, 220), line(1, 200, 220), line(4, 300, 220)];
    let chunks = chunk_session("s1", &lines, 10_000, BYTES_PER_TOKEN_TENTHS);
    assert_eq!(chunks.len(), 1);
    let c = &chunks[0];
    assert_eq!((c.from_ms, c.to_ms, c.lines, c.first_pos, c.last_pos, c.oversize), (100, 301, 3, 0, 4, false));
    assert_eq!(c.est_tokens, 3 * cost(220));
    assert_eq!(c.session_id, "s1");
}

#[test]
fn no_lines_make_no_chunks() {
    assert!(chunk_session("s1", &[], 1_000, BYTES_PER_TOKEN_TENTHS).is_empty());
}

#[test]
fn a_larger_session_is_cut_in_time_order_and_the_chunks_hold_every_line_once() {
    let lines: Vec<RecordLine> = (0..10).map(|i| line(i, 100 + i64::from(i) * 10, 220)).collect();
    let cap = 3 * cost(220) + 1; // three lines fit
    let chunks = chunk_session("s1", &lines, cap, BYTES_PER_TOKEN_TENTHS);
    assert_eq!(chunks.iter().map(|c| c.lines).collect::<Vec<_>>(), [3, 3, 3, 1]);
    assert!(chunks.iter().all(|c| c.est_tokens <= cap && !c.oversize));
    // Each chunk's range ends where the next begins, so reading each range returns its lines and no other.
    for pair in chunks.windows(2) {
        assert_eq!(pair[0].to_ms, pair[1].from_ms);
    }
    assert_eq!((chunks[0].from_ms, chunks[3].to_ms), (100, 191));
    for c in &chunks {
        let read: Vec<u32> = lines.iter().filter(|l| l.ms >= c.from_ms && l.ms < c.to_ms).map(|l| l.pos).collect();
        assert_eq!((read.len(), read.first().copied(), read.last().copied()), (c.lines, Some(c.first_pos), Some(c.last_pos)));
    }
}

#[test]
fn lines_with_one_receive_time_are_never_split() {
    // Two pairs share a time; the cap fits three lines, so a cut after the third would split the second pair.
    let lines = vec![line(0, 100, 220), line(1, 100, 220), line(2, 200, 220), line(3, 200, 220), line(4, 300, 220)];
    let chunks = chunk_session("s1", &lines, 3 * cost(220) + 1, BYTES_PER_TOKEN_TENTHS);
    assert_eq!(chunks.iter().map(|c| c.lines).collect::<Vec<_>>(), [2, 3]);
    assert_eq!((chunks[0].from_ms, chunks[0].to_ms, chunks[1].from_ms), (100, 200, 200));
}

#[test]
fn a_time_whose_lines_alone_pass_the_cap_is_a_chunk_of_its_own_marked_oversize() {
    let lines = vec![line(0, 100, 220), line(1, 200, 2_200), line(2, 200, 2_200), line(3, 300, 220)];
    let chunks = chunk_session("s1", &lines, 3 * cost(220), BYTES_PER_TOKEN_TENTHS);
    assert_eq!(chunks.iter().map(|c| (c.lines, c.oversize)).collect::<Vec<_>>(), [(1, false), (2, true), (1, false)]);
    assert_eq!(chunks.iter().map(|c| c.lines).sum::<usize>(), 4, "nothing is dropped");
}

#[test]
fn a_higher_rate_means_fewer_tokens_so_fewer_chunks() {
    let lines: Vec<RecordLine> = (0..8).map(|i| line(i, 100 + i64::from(i), 440)).collect();
    let cap = 1_000;
    let safe = chunk_session("s", &lines, cap, 22).len();
    let measured = chunk_session("s", &lines, cap, 45).len();
    assert!(measured < safe, "{measured} < {safe}");
}

#[test]
fn only_ended_sessions_are_read_the_newest_first() {
    let sessions = [span("old", 100, true), span("running", 900, false), span("new", 500, true), span("same-b", 100, true)];
    let order: Vec<&str> = read_order(&sessions).iter().map(|s| s.session_id.as_str()).collect();
    assert_eq!(order, ["new", "old", "same-b"], "a running session is not read; equal times go by id");
}

#[test]
fn a_night_takes_the_newest_chunks_up_to_the_budget_and_counts_what_is_left() {
    let sessions = [span("a", 100, true), span("b", 500, true)];
    let lines_of = |id: &str| -> Vec<RecordLine> { (0..4).map(|i| line(i, 100 + i64::from(i), 220)).map(|l| RecordLine { text: format!("{id}{}", l.text), ..l }).collect() };
    let cap = 2 * cost(222) + 1; // two lines to a chunk: two chunks a session
    let (planned, left) = plan_night(&sessions, lines_of, cap, BYTES_PER_TOKEN_TENTHS, 3);
    assert_eq!(planned.iter().map(|c| c.session_id.as_str()).collect::<Vec<_>>(), ["b", "b", "a"]);
    assert!(planned[0].from_ms < planned[1].from_ms, "a session's chunks in the order things were said");
    assert_eq!(left, 1);
    let (all, none_left) = plan_night(&sessions, lines_of, cap, BYTES_PER_TOKEN_TENTHS, 100);
    assert_eq!((all.len(), none_left), (4, 0));
}
