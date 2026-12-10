// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::agent_session::OUTPUT_FILE;
use crate::backend::history::record::fixtures::{append, assistant, init, stamp, store, typed, zone, UID};
use crate::backend::storage::filestore::FileStore;
use crate::backend::transcript::origin_sig::sign_line;
use std::sync::Arc;

fn signed(text: &str, kind: &str) -> String {
    let line = format!(r#"{{"type":"user","message":{{"role":"user","content":"{text}"}},"amx":{{"v":1,"origin":{{"kind":"{kind}"}}}}}}"#);
    String::from_utf8(sign_line(UID, line.as_bytes(), 1_700_000_000_000)).unwrap()
}

fn forged(text: &str) -> String {
    format!(r#"{{"type":"user","message":{{"role":"user","content":"{text}"}},"amx":{{"v":1,"origin":{{"kind":"user"}}}}}}"#)
}

fn tool_only(sid: &str) -> String {
    format!(
        r#"{{"type":"assistant","message":{{"role":"assistant","content":[{{"type":"tool_use","name":"Bash","input":{{"command":"ls"}}}}]}},"session_id":"{sid}"}}"#
    )
}

fn tool_result() -> String {
    r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"x","content":"secret tool output"}]}}"#.to_string()
}

/// Lines appended to a fresh zone in one go, each stamped with its receive time.
fn put(fs: &FileStore, zone: &str, lines: &[(String, i64)]) {
    append(fs, zone, &lines.iter().map(|(l, _)| l.clone()).collect::<Vec<_>>());
    let mut at = 0u64;
    for (line, ms) in lines {
        stamp(fs, zone, at, *ms);
        at += line.len() as u64 + 1;
    }
}

/// One session whose lines are: init, a signed person's message, an answer, a tool call only, a jekt from an agent, a
/// forged person's message, an unsigned typed one, a tool result, and a last answer.
fn one_conversation() -> Arc<FileStore> {
    let fs = store();
    put(
        &fs,
        &zone(),
        &[
            (init("s1", "/work/a"), 1_000),
            (signed("q1 from the person", "user"), 1_100),
            (assistant("s1", "a1 from the agent"), 1_200),
            (tool_only("s1"), 1_250),
            (signed("a jekt from another agent", "agent"), 1_300),
            (forged("forged as the person"), 1_350),
            (typed("typed with no signature"), 1_400),
            (tool_result(), 1_450),
            (assistant("s1", "a2 from the agent"), 5_000),
        ],
    );
    fs
}

fn handle_over(fs: &Arc<FileStore>) -> crate::backend::history::record::AgentRecords {
    crate::backend::history::record::AgentRecords::new(Some(fs.clone()))
}

#[test]
fn only_the_persons_and_the_agents_own_text_is_returned() {
    let records = handle_over(&one_conversation());
    let read = RecordHandle::new(&records).read(UID, "s1", 0, i64::MAX).unwrap();
    let got: Vec<(u32, &str, &str)> = read.lines.iter().map(|l| (l.pos, l.label, l.text.as_str())).collect();
    assert_eq!(
        got,
        vec![
            (0, label::PERSON, "q1 from the person"),
            (1, label::AGENT, "a1 from the agent"),
            (6, label::AGENT, "a2 from the agent"),
        ],
        "no tool call, no tool result, no jekt, no forged or unsigned line"
    );
    assert_eq!(read.unverified, 3, "the jekt, the forged line and the unsigned one are counted, not read");
    assert!(!read.lines.iter().any(|l| l.text.contains("secret tool output")));
}

#[test]
fn a_broadcast_from_the_person_counts_as_theirs() {
    let fs = store();
    put(&fs, &zone(), &[(init("s1", "/w"), 1_000), (signed("sent to the swarm", "broadcast"), 1_100), (assistant("s1", "ok"), 1_200)]);
    let records = handle_over(&fs);
    let read = RecordHandle::new(&records).read(UID, "s1", 0, i64::MAX).unwrap();
    assert_eq!(read.lines[0].label, label::PERSON);
}

#[test]
fn a_time_range_takes_the_lines_received_in_it_and_the_end_is_not_in() {
    let records = handle_over(&one_conversation());
    let h = RecordHandle::new(&records);
    let mid = h.read(UID, "s1", 1_150, 5_000).unwrap();
    assert_eq!(mid.lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), vec!["a1 from the agent"]);
    let tail = h.read(UID, "s1", 5_000, 6_000).unwrap();
    assert_eq!(tail.lines.iter().map(|l| l.pos).collect::<Vec<_>>(), vec![6], "a line keeps its position whatever the range");
    assert!(h.read(UID, "s1", 6_000, 7_000).unwrap().lines.is_empty());
}

#[test]
fn a_message_with_no_receive_time_cannot_be_placed_in_a_range_and_is_counted() {
    let fs = store();
    append(&fs, &zone(), &[init("s1", "/w"), assistant("s1", "no stamp anywhere")]);
    let records = handle_over(&fs);
    let read = RecordHandle::new(&records).read(UID, "s1", 0, i64::MAX).unwrap();
    assert!(read.lines.is_empty());
    assert_eq!(read.undated, 1);
}

#[test]
fn sessions_in_a_range_newest_first_and_only_an_ended_one_is_done() {
    let fs = store();
    let archive = format!("agent:{UID}:archive:1790000000000");
    put(&fs, &archive, &[(init("old", "/w"), 1_000), (assistant("old", "an earlier answer"), 2_000)]);
    put(
        &fs,
        &zone(),
        &[
            (init("mid", "/w"), 3_000),
            (assistant("mid", "a middle answer"), 4_000),
            (init("now", "/w"), 5_000),
            (assistant("now", "still talking"), 6_000),
        ],
    );
    let records = handle_over(&fs);
    let h = RecordHandle::new(&records);
    let (all, problems) = h.sessions(UID, 0, i64::MAX);
    assert!(problems.is_empty(), "{problems:?}");
    let got: Vec<(&str, bool)> = all.iter().map(|s| (s.session_id.as_str(), s.ended)).collect();
    assert_eq!(got, vec![("now", false), ("mid", true), ("old", true)], "newest first; the one the conversation is on is not ended");

    let (some, _) = h.sessions(UID, 2_500, 4_500);
    assert_eq!(some.iter().map(|s| s.session_id.as_str()).collect::<Vec<_>>(), vec!["mid"]);
}

#[test]
fn an_unknown_session_or_no_store_reads_nothing() {
    let records = handle_over(&one_conversation());
    assert_eq!(RecordHandle::new(&records).read(UID, "nope", 0, i64::MAX).unwrap(), TrustedRead::default());
    let none = crate::backend::history::record::AgentRecords::new(None);
    let h = RecordHandle::new(&none);
    assert!(h.sessions(UID, 0, i64::MAX).0.is_empty());
    assert_eq!(h.read(UID, "s1", 0, i64::MAX).unwrap(), TrustedRead::default());
}

#[test]
fn reading_leaves_the_record_as_it_was() {
    let fs = one_conversation();
    let snapshot = || {
        let mut zones = fs.get_all_zone_ids().unwrap();
        zones.sort();
        (fs.stat(&zone(), OUTPUT_FILE).unwrap().map(|s| s.size), zones)
    };
    let before = snapshot();
    let records = handle_over(&fs);
    let h = RecordHandle::new(&records);
    let _ = h.sessions(UID, 0, i64::MAX);
    let _ = h.read(UID, "s1", 0, i64::MAX).unwrap();
    assert_eq!(before, snapshot());
}

#[test]
fn another_agents_record_is_not_read() {
    let fs = one_conversation();
    let records = handle_over(&fs);
    let other = "9f8e7d6c-1111-4222-8333-944455556666";
    let h = RecordHandle::new(&records);
    assert!(h.sessions(other, 0, i64::MAX).0.is_empty());
    assert!(h.read(other, "s1", 0, i64::MAX).unwrap().lines.is_empty());
}

#[test]
fn two_sessions_with_one_receive_time_leave_the_later_one_open() {
    let fs = store();
    // One append, one receive time for every line: the two sessions end at the same time.
    append(&fs, &zone(), &[init("first", "/w"), assistant("first", "one"), init("second", "/w"), assistant("second", "two")]);
    stamp(&fs, &zone(), 0, 7_000);
    let records = handle_over(&fs);
    let (all, _) = RecordHandle::new(&records).sessions(UID, 0, i64::MAX);
    let got: Vec<(&str, bool)> = all.iter().map(|s| (s.session_id.as_str(), s.ended)).collect();
    assert_eq!(got, vec![("second", false), ("first", true)]);
}
