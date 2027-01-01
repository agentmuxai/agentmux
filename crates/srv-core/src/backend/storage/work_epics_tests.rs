// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The store side of epics (SPEC_KANBAN_EPICS_2026_12_31.md): who may learn of one, and what it counts.

use super::*;
use crate::backend::storage::work_board::NewCard;
use crate::backend::storage::work_boards::BoardEdit;
use crate::backend::storage::work_queue::WorkItem;

fn store() -> (Store, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let s = Store::open_identity_store(&dir.path().join("identity-store.db")).unwrap();
    (s, dir)
}

/// A waiting task on `board` (empty: the default one).
fn task(s: &Store, id: &str, board: &str) {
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
        created_by: "filer".into(),
        created_by_uid: String::new(),
        created_at: 1,
        updated_at: 1,
        not_before: None,
        result: String::new(),
    })
    .unwrap();
    s.work_card_create(id, &NewCard { board: board.into(), ..Default::default() }, 1).unwrap();
}

fn epic(s: &Store, name: &str) -> i64 {
    let new = NewEpic { name: name.into(), owner: "lead".into(), ..Default::default() };
    s.work_epic_create(&new, "lead", 10).unwrap().num
}

const INSIDER: EpicReader = EpicReader::Agent { id: "insider", uid: "" };
const OUTSIDER: EpicReader = EpicReader::Agent { id: "outsider", uid: "" };

#[test]
fn an_epic_with_a_task_on_a_board_you_dont_see_is_not_there_for_you() {
    let (s, _dir) = store();
    let edit = BoardEdit { name: Some("Secret".into()), agents: Some(vec!["insider".into()]), ..Default::default() };
    let closed_board = s.work_board_create(&edit, "operator", 1).unwrap();
    task(&s, "open-task", "");
    task(&s, "secret-task", &closed_board.id);
    let num = epic(&s, "A goal");
    s.work_epic_add_task(num, "open-task", 20).unwrap();
    assert_eq!(s.work_epics_for(OUTSIDER, 30).unwrap().len(), 1);

    s.work_epic_add_task(num, "secret-task", 20).unwrap();
    assert!(s.work_epics_for(OUTSIDER, 30).unwrap().is_empty());
    assert!(s.work_epic_for(num, OUTSIDER, 30).unwrap().is_none());
    assert_eq!(s.work_epic_line("open-task", OUTSIDER, 30).unwrap(), None);
    let held = ["open-task".to_string()];
    let default_board = s.work_board_resolve(None, 30).unwrap().id;
    assert_eq!(s.work_epic_for_follow_up(&held, &default_board, OUTSIDER, 30).unwrap(), None);
    assert_eq!(s.work_epic_for_follow_up(&held, &default_board, INSIDER, 30).unwrap(), Some(num));
    assert_eq!(s.work_epics_for(EpicReader::Person, 30).unwrap().len(), 1);
}

#[test]
fn an_epic_with_no_task_is_only_its_owners() {
    let (s, _dir) = store();
    let num = epic(&s, "Not yet");
    assert!(s.work_epic_for(num, OUTSIDER, 30).unwrap().is_none());
    assert!(s.work_epic_for(num, EpicReader::Agent { id: "Lead", uid: "" }, 30).unwrap().is_some());
}

#[test]
fn a_task_counts_once_and_only_in_its_epic() {
    let (s, _dir) = store();
    for id in ["a", "b"] {
        task(&s, id, "");
    }
    let (first, second) = (epic(&s, "First"), epic(&s, "Second"));
    s.work_epic_add_task(first, "a", 20).unwrap();
    s.work_epic_add_task(first, "b", 20).unwrap();
    s.work_epic_add_task(second, "b", 25).unwrap();
    let count = |num| s.work_epic_for(num, EpicReader::Person, 30).unwrap().unwrap().todo;
    assert_eq!((count(first), count(second)), (1, 1));
    assert!(s.work_epic_remove_task("b").unwrap());
    assert_eq!(count(second), 0);
}

#[test]
fn a_task_moved_to_another_board_stays_one_task_of_its_epic() {
    let (s, _dir) = store();
    let edit = BoardEdit { name: Some("Work".into()), ..Default::default() };
    s.work_board_create(&edit, "operator", 1).unwrap();
    task(&s, "a", "");
    let num = epic(&s, "A goal");
    s.work_epic_add_task(num, "a", 20).unwrap();

    let moved = s.work_task_move("a", "work", "mover", false, 30).unwrap();
    let seen = s.work_epic_for(num, EpicReader::Person, 40).unwrap().unwrap();
    // The closed original is not a finished task of the epic.
    assert_eq!((seen.todo, seen.done, seen.task_ids), (1, 0, vec![moved.id.clone()]));
    assert_eq!(s.work_epic_of("a").unwrap(), None);
}

#[test]
fn a_deleted_boards_tasks_leave_their_epic_hidden() {
    let (s, _dir) = store();
    let edit = BoardEdit { name: Some("Secret".into()), agents: Some(vec!["insider".into()]), ..Default::default() };
    let board = s.work_board_create(&edit, "operator", 1).unwrap();
    task(&s, "gone", &board.id);
    task(&s, "older", &board.id);
    let (here, older) = (epic(&s, "Deleted here"), epic(&s, "Deleted by an older build"));
    s.work_epic_add_task(here, "gone", 20).unwrap();
    s.work_epic_add_task(older, "older", 20).unwrap();
    // An older AgentMux sharing the store removes the task and leaves the link.
    {
        let conn = s.conn().lock().unwrap();
        conn.execute("DELETE FROM db_work_cards WHERE work_id = 'older'", []).unwrap();
        conn.execute("DELETE FROM db_work_queue WHERE id = 'older'", []).unwrap();
    }
    s.work_board_remove_seeded(&board.id, &["gone".to_string()]).unwrap();
    for num in [here, older] {
        assert!(s.work_epic_for(num, OUTSIDER, 30).unwrap().is_none(), "epic {num}");
    }
}
