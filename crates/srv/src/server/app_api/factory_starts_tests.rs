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

fn program(name: &str, since: i64) -> Watcher {
    Watcher::new(name, since)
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

    // AgentMux ended before the message went: the agent holds the task and was never told. The next run sends it.
    let after = NOW + MARK_STALE_MS;
    let again = program("desktop-again", NOW);
    let looked = look_as(&s, &again, vec![builder()], after);
    assert_eq!(ids(&looked), ["cut-off"]);
    let task = s.work_board_get("cut-off").unwrap().unwrap();
    assert_eq!((task.item.claimed_by.as_str(), task.item.attempts), ("pip", 1));

    delivered(&s, &looked);
    assert!(look_as(&s, &again, vec![builder()], after + 10_000).starts.is_empty());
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
    let desktop = program("desktop-again", back);
    assert!(look_as(&s, &desktop, Vec::new(), back).starts.is_empty());
    assert_eq!(ids(&look_as(&s, &desktop, vec![builder()], back + MARK_STALE_MS)), ["cut-off"]);
    // An agent that never opens does not hold the task for ever: that run ends too, and the next one gives up on it.
    let third = back + 60 * 60_000;
    let last = program("desktop-third", third);
    assert!(look_as(&s, &last, Vec::new(), third).starts.is_empty());
    assert_eq!(ids(&look_as(&s, &last, Vec::new(), third + RESUME_GRACE_MS)), ["cut-off"]);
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
    // The desktop says nothing more of the second task: its reason no longer stands. It still runs, so its start on the
    // first is not the other's.
    s.autostart_beat("desktop", NOW + RESUME_GRACE_MS).unwrap();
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
fn a_start_in_flight_is_its_makers_while_it_runs_and_one_others_when_it_ends() {
    let (s, _dir) = factory();
    file(&s, "cut-off", 0);
    assert_eq!(ids(&look_as(&s, &program("first", NOW), vec![builder()], NOW)), ["cut-off"]);

    // Still running, however slow the delivery: a second run leaves it alone, though the agent is open there too.
    let later = NOW + 5 * 60_000;
    s.autostart_beat("first", later).unwrap();
    let second = program("second", NOW);
    assert!(look_as(&s, &second, vec![builder()], later + 10_000).starts.is_empty());

    // It ends, and two others read the row at the same moment: one of them sends.
    let gone = later + MARK_STALE_MS;
    let read = s.autostart_pending().unwrap();
    let sent = look(&s, &second, read.clone(), vec![builder()], None, gone);
    let also = look(&s, &program("third", NOW), read, vec![builder()], None, gone);
    assert_eq!((ids(&sent), ids(&also)), (vec!["cut-off"], Vec::<&str>::new()));
}

#[test]
fn after_a_sleep_the_maker_has_time_to_stamp_before_another_takes_its_start_over() {
    let (s, _dir) = factory();
    file(&s, "cut-off", 0);
    assert_eq!(ids(&run(&s, vec![builder()])), ["cut-off"]);
    let other = program("headless", NOW);

    // Both slept an hour, and the other one looks first.
    let woke = NOW + 60 * 60_000;
    other.looking(woke);
    assert!(look_as(&s, &other, vec![builder()], woke).starts.is_empty());
    s.autostart_beat("desktop", woke + 1_000).unwrap();
    assert!(look_as(&s, &other, vec![builder()], woke + MARK_STALE_MS).starts.is_empty());
}

#[test]
fn a_row_left_after_its_message_arrived_is_removed_and_nothing_is_sent() {
    let (s, _dir) = factory();
    file(&s, "sent", 0);
    let me = program("desktop", NOW);
    assert_eq!(ids(&look_as(&s, &me, vec![builder()], NOW)), ["sent"]);
    // As `pass` does when the removal fails.
    me.kept().insert("sent".into());
    assert!(look_as(&s, &me, vec![builder()], NOW + 10_000).starts.is_empty());
    assert!(s.autostart_pending().unwrap().is_empty());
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
