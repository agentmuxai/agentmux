// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use serde_json::json;

use super::*;
use crate::backend::storage::work_board::NewCard;
use crate::backend::storage::work_factory::FactoryRecord;
use crate::backend::storage::work_queue::WorkItem;

const NOW: i64 = 1_800_000_000_000;

/// A store whose default board is a factory, its build step worked by the `builder` seat.
fn factory() -> (Store, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let s = Store::open_identity_store(&dir.path().join("identity-store.db")).unwrap();
    let board = s.work_board_resolve(None, NOW).unwrap();
    s.factory_record_put(&FactoryRecord {
        board_id: board.id.clone(),
        template: "software".into(),
        template_version: 1,
        record: json!({}),
        rev: 1,
        created_by: "tester".into(),
        created_at: NOW,
        updated_at: NOW,
    })
    .unwrap();
    s.factory_stage_put_seat(&board.id, &stage_id(&board, "progress"), "builder", "tester", NOW).unwrap();
    (s, dir)
}

fn file(s: &Store, id: &str, priority: i64) {
    let board = s.work_board_resolve(None, NOW).unwrap();
    s.work_queue_enqueue(&WorkItem {
        id: id.into(),
        title: id.into(),
        payload: "do it".into(),
        kind: String::new(),
        target_agent: String::new(),
        target_group: String::new(),
        priority,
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
    s.work_card_create(id, &NewCard { board: board.id, ..NewCard::default() }, NOW).unwrap();
}

fn builder() -> SeatCandidate {
    SeatCandidate { id: "pip".into(), uid: "uid-pip".into(), qualifier: "builder".into(), area: String::new(), held: 0, state: "idle".into(), groups: Vec::new() }
}

fn run(s: &Store, agents: Vec<SeatCandidate>) -> Look {
    look(s, s.autostart_pending().unwrap(), agents, None, NOW)
}

fn ids(looked: &Look) -> Vec<&str> {
    looked.starts.iter().map(|(p, _)| p.work_id.as_str()).collect()
}

/// What `pass` does once the messages of a look have arrived.
fn delivered(s: &Store, looked: &Look) {
    for (p, _) in &looked.starts {
        s.autostart_drop(&p.work_id).unwrap();
    }
}

#[test]
fn a_free_agent_of_the_seat_gets_one_task_once_and_the_next_one_says_why_it_waits() {
    let (s, _dir) = factory();
    file(&s, "later", 0);
    file(&s, "first", 1);

    let looked = run(&s, vec![builder()]);
    assert_eq!(ids(&looked), ["first"]);
    delivered(&s, &looked);
    assert_eq!(s.work_board_get("first").unwrap().unwrap().item.claimed_by, "pip");
    assert_eq!(s.autostart_whys().unwrap().get("later").map(String::as_str), Some("Every builder agent is busy"));

    // As after a restart: what was started is not started again.
    let again = run(&s, vec![builder()]);
    assert_eq!(ids(&again), ["later"]);
    delivered(&s, &again);
    assert!(run(&s, vec![builder()]).starts.is_empty());
}

#[test]
fn with_no_agent_in_the_seat_the_task_waits_and_says_so() {
    let (s, _dir) = factory();
    file(&s, "lonely", 0);
    assert!(run(&s, Vec::new()).starts.is_empty());
    assert_eq!(s.autostart_whys().unwrap().get("lonely").map(String::as_str), Some("No open agent holds the builder seat"));
}

#[test]
fn a_start_whose_message_never_arrived_is_sent_again_with_the_same_claim() {
    let (s, _dir) = factory();
    file(&s, "cut-off", 0);
    assert_eq!(ids(&run(&s, vec![builder()])), ["cut-off"]);

    // AgentMux ended before the message went: the agent holds the task and was never told.
    assert_eq!(ids(&run(&s, vec![builder()])), ["cut-off"]);
    let task = s.work_board_get("cut-off").unwrap().unwrap();
    assert_eq!((task.item.claimed_by.as_str(), task.item.attempts), ("pip", 1));

    let looked = run(&s, vec![builder()]);
    delivered(&s, &looked);
    assert!(run(&s, vec![builder()]).starts.is_empty());
}

#[test]
fn a_board_that_could_not_be_read_keeps_its_tasks_waiting() {
    let (s, dir) = factory();
    file(&s, "kept", 0);
    let other = rusqlite::Connection::open(dir.path().join("identity-store.db")).unwrap();
    other.execute_batch("ALTER TABLE db_boards RENAME TO db_boards_away").unwrap();

    run(&s, vec![builder()]);
    assert_eq!(s.autostart_pending().unwrap().len(), 1);
}

#[test]
fn a_tight_quota_holds_back_what_an_unnamed_claim_would_not_take() {
    let (s, _dir) = factory();
    file(&s, "routine", 0);
    file(&s, "pressing", 1);
    let free = |id: &str| SeatCandidate { id: id.into(), uid: format!("uid-{id}"), ..builder() };

    let looked = look(&s, s.autostart_pending().unwrap(), vec![free("pip"), free("bo")], Some(1), NOW);
    assert_eq!(ids(&looked), ["pressing"]);
    assert_eq!(s.autostart_whys().unwrap().get("routine").map(String::as_str), Some("Quota mode is tight"));
}
