// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use std::sync::Mutex;

use serde_json::{json, Value};

use super::super::factory_gates::{gate_mark, watch};
use super::*;
use crate::backend::storage::work_factory::FactoryRecord;
use crate::backend::storage::work_queue::{ClaimFilter, WorkItem};

const NOW: i64 = 1_800_000_000_000;
const MIN: i64 = 60_000;

#[derive(Default)]
struct Recorder {
    sent: Mutex<Vec<String>>,
}

impl NoteSink for Recorder {
    fn send(&self, _agent: &str, _key: &str, text: &str, _wake: bool) -> Result<(), String> {
        self.sent.lock().unwrap().push(text.into());
        Ok(())
    }
}

impl Recorder {
    fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.sent.lock().unwrap())
    }
}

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

/// A task done at `NOW`: at the `merged` stage, where the look-check gate is.
fn add_done(s: &Store, id: &str) {
    add(s, id);
    let filter = ClaimFilter { agent_id: "pell".into(), ..Default::default() };
    let (item, _) = s.work_claim_one(id, &filter, NOW, 60 * MIN).unwrap().expect("claimed");
    s.work_queue_complete(id, &item.claimed_by, &item.claimed_by_uid, item.attempts, "done", NOW).unwrap().expect("done");
}

fn watching(s: &Store, agent: &str, minutes: i64) {
    let uid = format!("uid-{agent}");
    watch(s, (uid.as_str(), agent), &json!({ "on": ["gate_waiting_over"], "minutes": minutes }), NOW).unwrap();
}

fn pass_look_check(s: &Store, task: &str) {
    let graph = |b: &Board| -> Value { super::super::kanban_counts::graph_for_board(b) };
    gate_mark(s, &graph, ("uid-a", "agent-a"), &json!({ "task": task, "gate": "look-check", "state": "passed" }), NOW).unwrap();
}

#[test]
fn a_task_that_waits_over_the_watchs_minutes_is_told_once_and_again_when_none_does() {
    let (s, _d) = store();
    add_done(&s, "t1");
    add(&s, "other");
    pass_look_check(&s, "other");
    watching(&s, "waiting-watcher", 30);
    let (sink, mut waits) = (Recorder::default(), Waits::default());

    check(&s, &sink, &mut waits, NOW + 10 * MIN);
    assert!(sink.take().is_empty(), "ten minutes is not over thirty");

    check(&s, &sink, &mut waits, NOW + 31 * MIN);
    let sent = sink.take();
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert!(sent[0].contains("1 task(s) have waited over 30 minutes") && sent[0].contains("31 minutes"), "{}", sent[0]);

    check(&s, &sink, &mut waits, NOW + 40 * MIN);
    assert!(sink.take().is_empty(), "at most once an hour per gate");

    pass_look_check(&s, "t1");
    check(&s, &sink, &mut waits, NOW + 45 * MIN);
    let sent = sink.take();
    assert!(sent.len() == 1 && sent[0].contains("No task has waited over 30 minutes"), "{sent:?}");
    check(&s, &sink, &mut waits, NOW + 46 * MIN);
    assert!(sink.take().is_empty(), "back to normal is said once");
}

#[test]
fn a_gate_that_needs_marks_and_has_none_is_a_rule_only_and_times_nothing() {
    let (s, _d) = store();
    add_done(&s, "t1");
    watching(&s, "untracked-watcher", 1);
    let (sink, mut waits) = (Recorder::default(), Waits::default());
    check(&s, &sink, &mut waits, NOW + 120 * MIN);
    assert!(sink.take().is_empty());
    assert!(waits.since.is_empty());
}

#[test]
fn a_gate_counted_from_the_start_names_the_first_task_that_waits_at_it() {
    let (s, _d) = store();
    add_done(&s, "t1");
    let board = s.work_board_resolve(None, NOW).unwrap().id;
    let graph = crate::backend::factory::builtin::get("software-tried").unwrap().graph_json();
    let record = json!({ "graph": graph.clone() });
    s.factory_record_put(&FactoryRecord { board_id: board, template: "software-tried".into(), template_version: 1, record, rev: 1, created_by: "agent-a".into(), created_at: NOW, updated_at: NOW }).unwrap();
    // One already found broken waits for the person's answer: it is not named for another try.
    add_done(&s, "t2");
    let marked = |_: &Board| -> Value { graph.clone() };
    gate_mark(&s, &marked, ("uid-a", "agent-a"), &json!({ "task": "t2", "gate": "tried", "state": "failed" }), NOW).unwrap();
    // One released before anyone tried it is still to be tried.
    add_done(&s, "t3");
    assert!(s.work_pr_merged("t3", NOW, NOW).unwrap() && s.work_pr_released("t3", "v1", NOW, NOW).unwrap());
    // One reopened after its release is in Review, not at this gate.
    add_done(&s, "t4");
    assert!(s.work_pr_merged("t4", NOW, NOW).unwrap() && s.work_pr_released("t4", "v1", NOW, NOW).unwrap());
    assert!(s.work_reopen("t4", NOW).unwrap().is_some());
    watching(&s, "tester", 5);
    let (sink, mut waits) = (Recorder::default(), Waits::default());

    check(&s, &sink, &mut waits, NOW + 6 * MIN);

    // Nothing has passed the gate on this board, and the look check beside it stays a rule only.
    let sent = sink.take();
    assert!(sent.len() == 1 && sent[0].contains("\"Tried\"") && sent[0].contains("2 task(s)"), "{sent:?}");
    assert!(sent[0].contains("#1") && sent[0].contains("#3") && !sent[0].contains("#2") && !sent[0].contains("#4"), "{sent:?}");
    // The board's count of the gate holds it too.
    let released = s.work_board_get("t3").unwrap().unwrap();
    let counts = super::super::factory_gates::marked_gate_entries(&super::super::factory_gates::rules_of(&graph), &[], &[(&released, "released")], NOW);
    assert_eq!(counts[0]["waiting"], 1, "{counts:?}");
}

/// Release `id` until its attempts are spent, as a holder that is stopped again and again does.
fn fail(s: &Store, id: &str) {
    let filter = ClaimFilter { agent_id: "pell".into(), ..Default::default() };
    for _ in 0..3 {
        let (item, _) = s.work_claim_one(id, &filter, NOW, 60 * MIN).unwrap().expect("claimed");
        s.work_queue_release(id, &item.claimed_by, &item.claimed_by_uid, item.attempts, "agent stopped", NOW).unwrap().expect("released");
    }
}

#[test]
fn a_failed_task_is_told_to_its_watcher_once() {
    let (s, _d) = store();
    add(&s, "t1");
    add(&s, "t2");
    watch(&s, ("uid-failed-watcher", "failed-watcher"), &json!({ "on": ["task_failed"] }), NOW).unwrap();
    let (sink, mut waits) = (Recorder::default(), Waits::default());

    check(&s, &sink, &mut waits, NOW + MIN);
    assert!(sink.take().is_empty(), "nothing has failed");

    fail(&s, "t1");
    check(&s, &sink, &mut waits, NOW + 2 * MIN);
    let sent = sink.take();
    assert!(sent.len() == 1 && sent[0].contains("1 task(s)") && sent[0].contains("Tasks retry"), "{sent:?}");
    check(&s, &sink, &mut waits, NOW + 120 * MIN);
    assert!(sink.take().is_empty(), "said once, however long it stays failed");

    fail(&s, "t2");
    check(&s, &sink, &mut waits, NOW + 121 * MIN);
    let sent = sink.take();
    assert!(sent.len() == 1 && sent[0].contains("1 task(s)"), "only the new one: {sent:?}");
}

#[test]
fn a_task_retried_and_failed_again_within_the_hour_is_told_again() {
    let (s, _d) = store();
    add(&s, "t1");
    watch(&s, ("uid-retry-watcher", "retry-watcher"), &json!({ "on": ["task_failed"] }), NOW).unwrap();
    let (sink, mut waits) = (Recorder::default(), Waits::default());
    fail(&s, "t1");
    check(&s, &sink, &mut waits, NOW + MIN);
    assert_eq!(sink.take().len(), 1);

    s.work_retry("t1", NOW + 2 * MIN).unwrap().expect("retried");
    check(&s, &sink, &mut waits, NOW + 2 * MIN);
    assert!(sink.take().is_empty(), "open again: nothing to say");
    fail(&s, "t1");
    check(&s, &sink, &mut waits, NOW + 3 * MIN);
    assert_eq!(sink.take().len(), 1);
}

/// A pass that can't read a board's tasks keeps what its watchers were told, so the next one does not tell it all again.
#[test]
fn a_failed_read_does_not_make_a_failed_task_be_told_again() {
    let (s, _d) = store();
    add(&s, "t1");
    watch(&s, ("uid-failed-watcher", "failed-watcher"), &json!({ "on": ["task_failed"] }), NOW).unwrap();
    let (sink, mut waits) = (Recorder::default(), Waits::default());
    fail(&s, "t1");
    check(&s, &sink, &mut waits, NOW + MIN);
    assert_eq!(sink.take().len(), 1);

    let boards = s.work_boards_list(false, NOW + 2 * MIN).unwrap();
    let mut failed = HashSet::new();
    for board in &boards {
        check_failed(&s, &sink, board, None, &[], &mut waits, &mut failed, NOW + 2 * MIN);
    }
    assert_eq!(failed, waits.told_failed, "nothing told is dropped");
    check(&s, &sink, &mut waits, NOW + 3 * MIN);
    assert!(sink.take().is_empty());
}
