// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::storage::work_board::{NewCard, WorkEvent};
use crate::backend::storage::work_queue::{ClaimFilter, WorkItem};

fn store() -> (Store, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let s = Store::open_identity_store(&dir.path().join("identity-store.db")).unwrap();
    (s, dir)
}

/// A task filed at `at`, on the default board.
fn file(s: &Store, id: &str, kind: &str, at: i64) {
    let item = WorkItem {
        id: id.into(),
        title: format!("task {id}"),
        payload: "do it".into(),
        kind: kind.into(),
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
        created_at: at,
        updated_at: at,
        not_before: None,
        result: String::new(),
    };
    s.work_queue_enqueue(&item).unwrap();
    s.work_card_create(id, &NewCard::default(), at).unwrap();
}

fn event(s: &Store, id: &str, at: i64, kind: &str, to: &str, actor: &str) {
    let ev = WorkEvent {
        work_id: id.into(),
        at,
        actor: actor.into(),
        actor_kind: "agent".into(),
        kind: kind.into(),
        to_state: to.into(),
        ..Default::default()
    };
    s.work_event_add(&ev).unwrap();
}

fn claim(s: &Store, at: i64) {
    let f = ClaimFilter { kind: None, agent_id: "Pip".into(), agent_uid: "uid-pip".into(), groups: vec![] };
    s.work_queue_claim(&f, at, 60_000).unwrap().unwrap();
}

/// (at, step, waiting, ended, who) of each row.
fn rows(s: &Store, id: &str) -> Vec<(i64, String, bool, bool, String)> {
    let mut all = s.work_steps_of(&[id.to_string()]).unwrap();
    all.remove(id).unwrap_or_default().into_iter().map(|r| (r.at, r.step, r.waiting, r.ended, r.who)).collect()
}

fn row(at: i64, step: &str, waiting: bool, ended: bool, who: &str) -> (i64, String, bool, bool, String) {
    (at, step.to_string(), waiting, ended, who.to_string())
}

#[test]
fn each_change_of_step_adds_one_row_and_a_look_without_a_change_adds_none() {
    let (s, _d) = store();
    file(&s, "t", "", 1000);
    let ids = vec!["t".to_string()];

    assert_eq!(s.work_steps_record(&ids, 1500).unwrap(), 1);
    assert_eq!(s.work_steps_record(&ids, 1600).unwrap(), 0, "nothing changed");

    claim(&s, 2000);
    s.work_steps_record(&ids, 2500).unwrap();
    s.work_ask("t", "Pip", "uid-pip", 1, 3000).unwrap();
    s.work_steps_record(&ids, 3500).unwrap();
    s.work_answered("t", 4000, 60_000).unwrap();
    s.work_steps_record(&ids, 4500).unwrap();
    s.work_queue_complete("t", "Pip", "uid-pip", 1, "done", 5000).unwrap();
    s.work_steps_record(&ids, 5500).unwrap();

    assert_eq!(
        rows(&s, "t"),
        [
            row(1000, "backlog", false, false, ""),
            row(2000, "progress", false, false, "Pip"),
            row(3000, "needs", true, false, "Pip"),
            row(4000, "progress", false, false, "Pip"),
            row(5000, "merged", false, true, ""),
        ]
    );
}

#[test]
fn a_task_from_before_the_table_is_rebuilt_from_its_history() {
    let (s, _d) = store();
    file(&s, "t", "spec", 1000);
    claim(&s, 2000);
    event(&s, "t", 1000, "created", "open", "tester");
    event(&s, "t", 2000, "claimed", "claimed", "Pip");
    event(&s, "t", 3000, "asked", "blocked", "Pip");
    event(&s, "t", 4000, "answered", "claimed", "operator");

    // Long after it was filed.
    s.work_steps_record(&["t".to_string()], 9_000_000).unwrap();

    assert_eq!(
        rows(&s, "t"),
        [
            row(1000, "backlog", false, false, ""),
            row(2000, "research", false, false, "Pip"),
            row(3000, "needs", true, false, "Pip"),
            row(4000, "research", false, false, "Pip"),
        ]
    );
    let saved = s.work_steps_of(&["t".to_string()]).unwrap();
    assert!(saved["t"].iter().all(|r| r.rebuilt), "{saved:?}");
}

#[test]
fn a_step_entered_and_left_between_two_looks_is_saved_from_the_history() {
    let (s, _d) = store();
    file(&s, "t", "", 1000);
    let ids = vec!["t".to_string()];
    s.work_steps_record(&ids, 1500).unwrap();

    claim(&s, 2000);
    event(&s, "t", 2000, "claimed", "claimed", "Pip");
    s.work_ask("t", "Pip", "uid-pip", 1, 3000).unwrap();
    event(&s, "t", 3000, "asked", "blocked", "Pip");
    s.work_steps_record(&ids, 3500).unwrap();

    assert_eq!(
        rows(&s, "t"),
        [
            row(1000, "backlog", false, false, ""),
            row(2000, "progress", false, false, "Pip"),
            row(3000, "needs", true, false, "Pip"),
        ]
    );
    assert!(s.work_steps_of(&ids).unwrap()["t"].iter().all(|r| !r.rebuilt));
}

#[test]
fn a_task_taken_back_and_started_on_another_agent_is_replayed_as_that_agents() {
    let (s, _d) = store();
    file(&s, "t", "", 1000);
    let ids = vec!["t".to_string()];
    s.work_steps_record(&ids, 1500).unwrap();

    event(&s, "t", 2000, "claimed", "claimed", "Pip");
    event(&s, "t", 3000, "taken_back", "open", "operator");
    let started = WorkEvent { work_id: "t".into(), at: 4000, actor: "operator".into(), actor_kind: "operator".into(), kind: "started".into(), to_state: "claimed".into(), body: "on Bo".into(), ..Default::default() };
    s.work_event_add(&started).unwrap();
    s.work_steps_record(&ids, 4500).unwrap();

    let who: Vec<String> = s.work_steps_of(&ids).unwrap()["t"].iter().filter(|r| r.step == "progress").map(|r| r.who.clone()).collect();
    assert_eq!(who, ["Pip", "Bo"]);
}

#[test]
fn an_ended_task_with_no_history_left_keeps_only_its_end() {
    let (s, _d) = store();
    file(&s, "t", "", 1000);
    s.work_queue_cancel("t", "", 7000).unwrap();

    s.work_steps_record(&["t".to_string()], 9000).unwrap();

    assert_eq!(rows(&s, "t"), [row(7000, "cancelled", false, true, "")]);
}

#[test]
fn the_rows_outlive_the_history() {
    let (s, _d) = store();
    file(&s, "t", "", 1000);
    s.work_queue_cancel("t", "", 1000).unwrap();
    event(&s, "t", 1000, "cancelled", "cancelled", "tester");
    s.work_steps_record(&["t".to_string()], 1000).unwrap();
    let before = rows(&s, "t");

    let later = 1000 + crate::backend::storage::work_board::EVENTS_RETENTION_MS + 1;
    assert!(s.work_events_prune(later).unwrap() > 0);

    assert_eq!(rows(&s, "t"), before);
}

#[test]
fn the_tasks_due_are_the_ones_changed_and_the_ones_never_recorded() {
    let (s, _d) = store();
    file(&s, "old", "", 1000);
    file(&s, "new", "", 5000);
    s.work_deps_set("old", &["new".to_string()]).unwrap();

    let mut missing = s.work_steps_missing(10).unwrap();
    missing.sort();
    assert_eq!(missing, ["new", "old"]);
    s.work_steps_record(&missing, 6000).unwrap();
    assert!(s.work_steps_missing(10).unwrap().is_empty());

    let changed = s.work_steps_changed_since(5000).unwrap();
    assert!(changed.contains(&"new".to_string()), "{changed:?}");
    assert!(changed.contains(&"old".to_string()), "it starts after one that changed: {changed:?}");
}
