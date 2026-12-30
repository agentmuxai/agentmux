// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use std::path::Path;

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

fn program(name: &str, since: i64) -> Watcher {
    Watcher { program: name.into(), since }
}

fn look_as(s: &Store, me: &Watcher, agents: Vec<SeatCandidate>, now: i64) -> Look {
    look(s, me, s.autostart_pending().unwrap(), agents, None, now)
}

fn run(s: &Store, agents: Vec<SeatCandidate>) -> Look {
    look_as(s, &program("desktop", NOW), agents, NOW)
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

    let looked = look(&s, &program("desktop", NOW), s.autostart_pending().unwrap(), vec![free("pip"), free("bo")], Some(1), NOW);
    assert_eq!(ids(&looked), ["pressing"]);
    assert_eq!(s.autostart_whys().unwrap().get("routine").map(String::as_str), Some("Quota mode is tight"));
}

#[test]
fn after_a_long_shutdown_the_claim_waits_for_its_agent_to_open() {
    let (s, _dir) = factory();
    file(&s, "cut-off", 0);
    assert_eq!(ids(&run(&s, vec![builder()])), ["cut-off"]);

    // An hour later AgentMux starts again, and no agent is open yet.
    let back = NOW + 60 * 60_000;
    let desktop = program("desktop", back);
    assert!(look_as(&s, &desktop, Vec::new(), back).starts.is_empty());
    assert_eq!(ids(&look_as(&s, &desktop, vec![builder()], back + 30_000)), ["cut-off"]);
    // An agent that never opens does not hold the task for ever.
    assert_eq!(ids(&look_as(&s, &desktop, Vec::new(), back + RESUME_GRACE_MS)), ["cut-off"]);
}

#[test]
fn another_agentmux_on_the_board_leaves_a_start_in_flight_and_the_reason_alone() {
    let (s, _dir) = factory();
    file(&s, "first", 1);
    file(&s, "second", 0);
    assert_eq!(ids(&run(&s, vec![builder()])), ["first"]);
    let why = || s.autostart_whys().unwrap().get("second").cloned().unwrap_or_default();
    assert_eq!(why(), "Every builder agent is busy");

    let other = program("headless", NOW);
    assert!(look_as(&s, &other, Vec::new(), NOW + 10_000).starts.is_empty());
    assert_eq!(why(), "Every builder agent is busy");
    // Nothing from the desktop for long: its reason no longer stands, and its start is still not the other's to send.
    assert!(look_as(&s, &other, Vec::new(), NOW + RESUME_GRACE_MS).starts.is_empty());
    assert_eq!(why(), "No open agent holds the builder seat");
}

#[test]
fn a_start_another_program_takes_after_the_rows_were_read_keeps_its_row() {
    let (s, _dir) = factory();
    file(&s, "one", 0);
    let read_before = s.autostart_pending().unwrap();
    assert!(s.autostart_take("one", "headless", "mark", NOW).unwrap());
    s.work_start_for("one", "pip", "uid-pip", NOW, 60_000).unwrap().unwrap();
    look(&s, &program("desktop", NOW), read_before, vec![builder()], None, NOW);
    assert_eq!(s.autostart_pending().unwrap().len(), 1);
}

#[test]
fn a_program_is_the_same_one_after_an_upgrade() {
    let of = |version: &str| program_of(Path::new(&format!("/home/a/.agentmux/channels/stable/versions/{version}/data")));
    assert_eq!(of("0.60.1"), of("0.60.2"));
    assert_ne!(of("0.60.1"), program_of(Path::new("/home/a/.agentmux/channels/beta/versions/0.60.1/data")));
}

#[test]
fn a_task_someone_claimed_and_let_go_is_not_the_factorys_to_start() {
    let (s, _dir) = factory();
    file(&s, "taken", 0);
    let claimed = s.work_start_for("taken", "bo", "uid-bo", NOW, 60_000).unwrap().unwrap();
    s.work_queue_release("taken", "bo", "uid-bo", claimed.attempts, "later", NOW).unwrap();
    assert!(run(&s, vec![builder()]).starts.is_empty());
    assert!(s.autostart_pending().unwrap().is_empty());
}

#[test]
fn a_claim_that_lapsed_before_its_agent_was_told_is_made_again() {
    let (s, _dir) = factory();
    file(&s, "cut-off", 0);
    assert_eq!(ids(&run(&s, vec![builder()])), ["cut-off"]);
    s.work_queue_release("cut-off", "pip", "uid-pip", 1, "lapsed", NOW).unwrap();

    assert!(run(&s, vec![builder()]).starts.is_empty());
    assert_eq!(ids(&run(&s, vec![builder()])), ["cut-off"]);
}
