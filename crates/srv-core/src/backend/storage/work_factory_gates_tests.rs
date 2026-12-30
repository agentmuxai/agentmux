// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::storage::work_queue::WorkItem;

fn store() -> (Store, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let s = Store::open_identity_store(&dir.path().join("identity-store.db")).unwrap();
    (s, dir)
}

fn add(s: &Store, id: &str) {
    s.work_queue_enqueue(&WorkItem {
        id: id.into(),
        title: format!("task {id}"),
        payload: "do it".into(),
        kind: "build".into(),
        target_agent: String::new(),
        target_group: String::new(),
        priority: 0,
        state: String::new(),
        claimed_by: String::new(),
        target_agent_uid: String::new(),
        claimed_by_uid: String::new(),
        claim_expires: None,
        attempts: 0,
        max_attempts: 3,
        created_by: "tester".into(),
        created_by_uid: String::new(),
        created_at: 1,
        updated_at: 1,
        not_before: None,
        result: String::new(),
    })
    .unwrap();
    s.work_card_ensure(id, 1).unwrap();
}

fn rule(who: GateWho, resets: GateResets) -> GateRule {
    GateRule { id: "look-check".into(), after: "merged".into(), who, resets_on: resets, needs_marks: true, window_secs: DEFAULT_QUOTE_WINDOW_SECS, by: Vec::new(), from_start: false }
}

fn new_mark(work: &str, state: &str) -> NewMark {
    NewMark { board: "b1".into(), gate: "look-check".into(), work_id: work.into(), state: state.into(), by: "agent-a".into(), head_key: "h1".into(), ..Default::default() }
}

// ---- what a mark is worth ----

fn mark(state: &str, head: &str, at_ms: i64, quote: Option<(&str, i64)>) -> GateMark {
    GateMark {
        board: "b".into(),
        gate: "g".into(),
        work_id: "w".into(),
        state: state.into(),
        by: "a".into(),
        at: at_ms,
        note: String::new(),
        evidence: String::new(),
        head_key: head.into(),
        quote_person: quote.map(|_| "person".to_string()).unwrap_or_default(),
        quote_text: quote.map(|(t, _)| t.to_string()).unwrap_or_default(),
        quote_at: quote.map(|(_, at)| at),
    }
}

#[test]
fn an_agent_gate_counts_a_passed_mark_and_not_a_failed_one() {
    let r = rule(GateWho::Agent, GateResets::Never);
    assert_eq!(effective(&mark("passed", "h", 5_000, None), &r, "h"), Effect::Passed);
    assert_eq!(effective(&mark("failed", "h", 5_000, None), &r, "h"), Effect::Failed);
}

#[test]
fn a_new_head_undoes_a_mark_of_a_gate_that_resets_and_not_one_that_does_not() {
    let resets = rule(GateWho::Agent, GateResets::NewHead);
    let keeps = rule(GateWho::Agent, GateResets::Never);
    let m = mark("passed", "old", 5_000, None);
    assert_eq!(effective(&m, &resets, "old"), Effect::Passed);
    assert_eq!(effective(&m, &resets, "new"), Effect::Reset);
    assert_eq!(effective(&m, &keeps, "new"), Effect::Passed);
    // A failed mark stays failed on a new head: it is a fact an agent recorded, and `gate_clear` is how it goes.
    assert_eq!(effective(&mark("failed", "old", 5_000, None), &resets, "new"), Effect::Failed);
}

#[test]
fn a_person_gate_without_a_quote_is_not_counted() {
    let r = rule(GateWho::Person, GateResets::Never);
    assert_eq!(effective(&mark("passed", "", 5_000, None), &r, ""), Effect::PassedUnattested);
    assert!(!effective(&mark("passed", "", 5_000, None), &r, "").counts());
}

#[test]
fn a_person_gate_counts_a_quote_made_within_its_window() {
    let r = rule(GateWho::Person, GateResets::Never);
    // The mark was made at second 100_000; the person typed at 100_000 - 3_600.
    let m = mark("passed", "", 100_000_000, Some(("go ahead", 100_000 - 3_600)));
    assert_eq!(effective(&m, &r, ""), Effect::Passed);
    assert!(effective(&m, &r, "").counts());
}

#[test]
fn a_person_gate_does_not_count_a_quote_older_than_its_window_when_the_mark_was_made() {
    let r = rule(GateWho::Person, GateResets::Never);
    let m = mark("passed", "", 200_000_000, Some(("go ahead", 200_000 - DEFAULT_QUOTE_WINDOW_SECS - 1)));
    assert_eq!(effective(&m, &r, ""), Effect::PassedStale);
    let edge = mark("passed", "", 200_000_000, Some(("go ahead", 200_000 - DEFAULT_QUOTE_WINDOW_SECS)));
    assert_eq!(effective(&edge, &r, ""), Effect::Passed, "exactly the window is still fresh");
}

// ---- the table ----

#[test]
fn a_mark_is_recorded_replaced_and_cleared_with_its_history() {
    let (s, _d) = store();
    add(&s, "t1");
    let m = s.factory_gate_mark(&new_mark("t1", "passed"), 1_000).unwrap();
    assert_eq!((m.state.as_str(), m.by.as_str(), m.at), ("passed", "agent-a", 1_000));

    let mut failed = new_mark("t1", "failed");
    failed.by = "agent-b".into();
    failed.note = "the dark theme clips the icon".into();
    s.factory_gate_mark(&failed, 2_000).unwrap();
    let all = s.factory_gate_marks(Some("b1"), Some("look-check")).unwrap();
    assert_eq!(all.len(), 1, "one current row per board, gate and task");
    assert_eq!((all[0].state.as_str(), all[0].by.as_str()), ("failed", "agent-b"));

    assert!(s.factory_gate_clear("b1", "look-check", "t1", "agent-c", 3_000).unwrap());
    assert!(!s.factory_gate_clear("b1", "look-check", "t1", "agent-c", 3_001).unwrap(), "nothing left to clear");
    assert!(s.factory_gate_marks(Some("b1"), None).unwrap().is_empty());

    let history = s.factory_gate_history("b1", "look-check", 10).unwrap();
    let events: Vec<(&str, &str)> = history.iter().map(|e| (e.event.as_str(), e.by.as_str())).collect();
    assert_eq!(events, vec![("cleared", "agent-c"), ("failed", "agent-b"), ("passed", "agent-a")], "newest first, who did each");
}

#[test]
fn marks_are_per_board_and_per_gate() {
    let (s, _d) = store();
    add(&s, "t1");
    s.factory_gate_mark(&new_mark("t1", "passed"), 1).unwrap();
    let mut other_gate = new_mark("t1", "passed");
    other_gate.gate = "operator-word".into();
    s.factory_gate_mark(&other_gate, 2).unwrap();
    let mut other_board = new_mark("t1", "failed");
    other_board.board = "b2".into();
    s.factory_gate_mark(&other_board, 3).unwrap();

    assert_eq!(s.factory_gate_marks(Some("b1"), None).unwrap().len(), 2);
    assert_eq!(s.factory_gate_marks(Some("b1"), Some("look-check")).unwrap().len(), 1);
    assert_eq!(s.factory_gate_marks(None, None).unwrap().len(), 3, "every board");
    assert_eq!(s.factory_gate_mark_get("b2", "look-check", "t1").unwrap().unwrap().state, "failed");
    assert_eq!(s.factory_gate_mark_get("b2", "operator-word", "t1").unwrap(), None);
}

#[test]
fn a_note_and_a_quote_are_cut_to_their_limits_and_a_quote_needs_words() {
    let (s, _d) = store();
    add(&s, "t1");
    let mut m = new_mark("t1", "passed");
    m.note = "n".repeat(MAX_NOTE_CHARS + 50);
    m.quote_person = "person".into();
    m.quote_text = "q".repeat(MAX_QUOTE_CHARS + 50);
    m.quote_at = Some(77);
    let stored = s.factory_gate_mark(&m, 5).unwrap();
    assert_eq!(stored.note.chars().count(), MAX_NOTE_CHARS);
    assert_eq!(stored.quote_text.chars().count(), MAX_QUOTE_CHARS);
    assert_eq!(stored.quote_at, Some(77));

    let mut no_words = new_mark("t1", "passed");
    no_words.quote_at = Some(77);
    let stored = s.factory_gate_mark(&no_words, 6).unwrap();
    assert_eq!(stored.quote_at, None, "a time with no words is no quote");
}

#[test]
fn sending_a_task_back_undoes_its_marks_on_every_board_and_says_so() {
    let (s, _d) = store();
    add(&s, "t1");
    add(&s, "t2");
    s.factory_gate_mark(&new_mark("t1", "passed"), 1).unwrap();
    let mut other = new_mark("t1", "passed");
    other.gate = "operator-word".into();
    s.factory_gate_mark(&other, 2).unwrap();
    s.factory_gate_mark(&new_mark("t2", "passed"), 3).unwrap();

    assert_eq!(s.factory_gate_reset_task("t1", 10).unwrap(), 2);
    assert_eq!(s.factory_gate_reset_task("t1", 11).unwrap(), 0);
    let left = s.factory_gate_marks(None, None).unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].work_id, "t2");
    let history = s.factory_gate_history("b1", "look-check", 10).unwrap();
    assert_eq!(history[0].event, "reset");
}

#[test]
fn marks_of_tasks_no_longer_queued_are_pruned() {
    let (s, _d) = store();
    add(&s, "t1");
    s.factory_gate_mark(&new_mark("t1", "passed"), 1).unwrap();
    s.factory_gate_mark(&new_mark("gone", "passed"), 2).unwrap();
    assert_eq!(s.factory_gates_prune().unwrap(), 1);
    assert_eq!(s.factory_gate_marks(None, None).unwrap().len(), 1);
}

// ---- watches ----

fn watch(agent: &str, on: &[&str]) -> FactoryWatch {
    FactoryWatch { board: "b1".into(), agent: agent.into(), agent_uid: format!("uid-{agent}"), on: on.iter().map(|s| s.to_string()).collect(), minutes: None, wake: false, created_at: 9 }
}

#[test]
fn a_watch_is_set_replaced_listed_and_removed() {
    let (s, _d) = store();
    s.factory_watch_set(&watch("a", &["gate_failed"])).unwrap();
    s.factory_watch_set(&watch("b", &["over_limit", "age_limit"])).unwrap();
    let mut again = watch("a", &["gate_failed", "gate_waiting_over"]);
    again.minutes = Some(30);
    again.wake = true;
    s.factory_watch_set(&again).unwrap();

    let watches = s.factory_watches("b1").unwrap();
    assert_eq!(watches.len(), 2, "one watch per agent and board");
    assert_eq!(watches[0], FactoryWatch { created_at: 9, ..again.clone() });
    assert_eq!(watches[1].on, vec!["over_limit", "age_limit"]);
    assert!(s.factory_watches("other").unwrap().is_empty());

    assert!(s.factory_watch_remove("b1", "a").unwrap());
    assert!(!s.factory_watch_remove("b1", "a").unwrap());
    assert!(s.factory_watch_remove("b1", "b").unwrap());
    assert!(s.factory_watches("b1").unwrap().is_empty());
}

#[test]
fn two_long_messages_that_start_alike_are_two_quotes() {
    let (s, _d) = store();
    add(&s, "w1");
    add(&s, "w2");
    let long = |end: &str| format!("{}{end}", "a".repeat(MAX_QUOTE_CHARS));
    let said = |work: &str, text: String| NewMark { quote_person: "p".into(), quote_text: text, quote_at: Some(10), ..new_mark(work, mark_state::PASSED) };
    assert!(s.factory_quote_use(&said("w1", long("yes")), 1000).unwrap().is_none());
    assert!(s.factory_quote_use(&said("w2", long("no")), 1000).unwrap().is_none(), "another message");
    let first = s.factory_quote_use(&said("w2", long("yes")), 1000).unwrap().expect("the same message");
    assert_eq!(first.work_id, "w1");
}

#[test]
fn a_long_quote_recorded_before_the_digest_is_still_used() {
    let (s, _d) = store();
    add(&s, "w1");
    add(&s, "w2");
    let text = format!("{}yes", "a".repeat(MAX_QUOTE_CHARS));
    // The row as versions before this change wrote it: the first words alone, no digest.
    s.conn()
        .lock()
        .unwrap()
        .execute(
            "INSERT INTO db_factory_quote_uses (quote_person, quote_at, quote_text, board, gate, work_id, at, head_key)
             VALUES ('p', 10, ?1, 'b1', 'approve', 'w1', 500, '')",
            params!["a".repeat(MAX_QUOTE_CHARS)],
        )
        .unwrap();
    let again = NewMark { quote_person: "p".into(), quote_text: text, quote_at: Some(10), ..new_mark("w2", mark_state::PASSED) };
    let first = s.factory_quote_use(&again, 1000).unwrap().expect("the same message");
    assert_eq!(first.work_id, "w1");
}
