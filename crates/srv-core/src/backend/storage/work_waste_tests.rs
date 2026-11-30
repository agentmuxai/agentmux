// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::storage::work_board::WorkEvent;

fn identity() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let s = Store::open_identity_store(&dir.path().join("identity-store.db")).unwrap();
    (dir, s)
}

#[test]
fn a_round_noted_twice_is_one_round_and_each_kind_is_counted_apart() {
    let (_d, s) = identity();
    assert!(s.work_round_note("w", round::CI, "abc", 10).unwrap());
    assert!(!s.work_round_note("w", round::CI, "abc", 20).unwrap());
    assert!(s.work_round_note("w", round::CI, "def", 30).unwrap());
    assert!(s.work_round_note("w", round::OUTSIDE_REVIEW, "abc", 40).unwrap());
    let w = s.work_waste_of("w").unwrap();
    assert_eq!((w.ci_rounds, w.outside_review_rounds, w.rework_rounds), (2, 1, 0));
    assert_eq!(s.work_waste_of("other").unwrap(), TaskWaste::default());
}

#[test]
fn a_task_sent_back_is_a_round_of_rework_counted_when_it_happens() {
    let (_d, s) = identity();
    let sent = |at| WorkEvent { work_id: "w".into(), at, kind: "sent_back".into(), ..Default::default() };
    s.work_event_add(&sent(100)).unwrap();
    s.work_event_add(&sent(200)).unwrap();
    s.work_event_add(&WorkEvent { work_id: "w".into(), at: 300, kind: "claimed".into(), ..Default::default() }).unwrap();
    assert_eq!(s.work_waste_of("w").unwrap().rework_rounds, 2);
}

#[test]
fn tool_weights_and_counts_add_up_with_the_largest_kept() {
    let (_d, s) = identity();
    let growth = |tool: &str, growth| ToolGrowth { work_id: "w".into(), tool: tool.into(), growth };
    s.work_waste_apply(&WasteBatch { weights: vec![growth("Read", 500), growth("Read", 120), growth("Bash", 900)], counts: vec![WasteCount { work_id: "w".into(), name: count::REPEAT, n: 2 }] }).unwrap();
    s.work_waste_apply(&WasteBatch { weights: vec![growth("Read", 50)], counts: vec![WasteCount { work_id: "w".into(), name: count::REPEAT, n: 1 }, WasteCount { work_id: "w".into(), name: count::COMPACTION, n: 1 }] }).unwrap();
    let w = s.work_waste_of("w").unwrap();
    let tools: Vec<_> = w.tools.iter().map(|t| (t.tool.as_str(), t.calls, t.total, t.largest)).collect();
    assert_eq!(tools, vec![("Bash", 1, 900, 900), ("Read", 3, 670, 500)]);
    assert_eq!((w.repeated_reads, w.compactions), (3, 1));
}
