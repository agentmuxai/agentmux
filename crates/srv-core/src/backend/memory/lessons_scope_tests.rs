// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;

fn entry(id: &str, kind: &str, session: &str, first: i64, last: i64, at: i64) -> Entry {
    Entry {
        agent_id: "a".into(),
        id: id.into(),
        version: 1,
        kind: kind.into(),
        session_id: session.into(),
        first_pos: first,
        last_pos: last,
        created_at_ms: at,
        ..Entry::default()
    }
}

fn range(session: &str, first: u32, last: u32) -> Range {
    Range { session_id: session.into(), first_pos: first, last_pos: last }
}

#[test]
fn only_entries_newer_than_the_last_pass_and_of_a_lesson_kind_count() {
    let entries = [
        entry("e1", "decision", "s2", 4, 5, 300),
        entry("e2", "open_question", "s2", 7, 7, 290),
        entry("e3", "outcome", "s1", 0, 1, 200),
        entry("e4", "fact", "s0", 9, 9, 100),
    ];
    assert_eq!(pick(&entries, 150), vec![range("s1", 0, 1), range("s2", 4, 5)]);
    assert_eq!(pick(&entries, 300), Vec::<Range>::new());
    assert_eq!(pick(&entries, 0).len(), 3, "the open question is left out, the old fact is in");
}

#[test]
fn ranges_of_one_session_that_touch_or_overlap_are_joined() {
    let entries = [
        entry("e1", "decision", "s", 10, 12, 30),
        entry("e2", "fact", "s", 3, 5, 20),
        entry("e3", "outcome", "s", 6, 8, 10),
        entry("e4", "fact", "s", 4, 4, 5),
    ];
    // 3..5, 4..4 and 6..8 touch and make 3..8; 10..12 stands apart (9 is between).
    assert_eq!(pick(&entries, 0), vec![range("s", 3, 8), range("s", 10, 12)]);
}

#[test]
fn the_oldest_session_comes_first_and_an_entry_with_no_range_is_skipped() {
    let entries = [
        entry("e1", "fact", "new", 0, 0, 30),
        entry("e2", "fact", "old", 0, 0, 10),
        entry("e3", "fact", "", 0, 0, 40),
        entry("e4", "fact", "bad", 5, 2, 50),
    ];
    assert_eq!(pick(&entries, 0), vec![range("old", 0, 0), range("new", 0, 0)]);
}

#[test]
fn at_most_the_newest_thirty_entries_are_read() {
    let entries: Vec<Entry> = (0..40).map(|i| entry(&format!("e{i}"), "fact", &format!("s{i}"), 0, 0, 1000 - i)).collect();
    let picked = pick(&entries, 0);
    assert_eq!(picked.len(), MAX_ENTRIES);
    assert!(picked.iter().any(|r| r.session_id == "s0") && !picked.iter().any(|r| r.session_id == "s39"));
}

#[test]
fn the_scope_round_trips_and_a_bad_one_says_why() {
    let json = to_json(vec![range("s", 1, 2)]);
    assert_eq!(from_json(&json).unwrap(), Scope { lessons: vec![range("s", 1, 2)] });
    assert!(from_json("{").unwrap_err().contains("could not be read"));
    assert_eq!(source_name("s1", 7), "s1#7");
}
