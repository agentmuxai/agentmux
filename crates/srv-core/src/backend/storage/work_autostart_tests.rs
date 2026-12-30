// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use serde_json::json;

use super::*;
use crate::backend::storage::work_board::NewCard;
use crate::backend::storage::work_factory::FactoryRecord;
use crate::backend::storage::work_queue::WorkItem;

const NOW: i64 = 1_800_000_000_000;

fn store() -> (Store, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let s = Store::open_identity_store(&dir.path().join("identity-store.db")).unwrap();
    (s, dir)
}

fn file(s: &Store, id: &str) {
    let board = s.work_board_resolve(None, NOW).unwrap();
    s.work_queue_enqueue(&WorkItem {
        id: id.into(),
        title: id.into(),
        payload: "do it".into(),
        kind: String::new(),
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
    s.work_card_create(id, &NewCard { board: board.id, ..NewCard::default() }, NOW).unwrap();
}

fn make_factory(s: &Store) {
    let board_id = s.work_board_resolve(None, NOW).unwrap().id;
    s.factory_record_put(&FactoryRecord {
        board_id,
        template: "software".into(),
        template_version: 1,
        record: json!({}),
        rev: 1,
        created_by: "tester".into(),
        created_at: NOW,
        updated_at: NOW,
    })
    .unwrap();
}

fn waiting(s: &Store) -> Vec<String> {
    s.autostart_pending().unwrap().into_iter().map(|p| p.work_id).collect()
}

#[test]
fn only_a_task_added_to_a_factory_waits_to_be_started_and_one_claim_ends_that() {
    let (s, _dir) = store();
    file(&s, "there-before");
    make_factory(&s);
    assert!(waiting(&s).is_empty());
    file(&s, "added");
    assert_eq!(waiting(&s), ["added"]);

    let claimed = s.work_start_for("added", "agent-a", "uid-a", NOW, 60_000).unwrap().unwrap();
    assert!(waiting(&s).is_empty());
    // Handed back, it is not the factory's to start again.
    s.work_unstart("added", "agent-a", claimed.attempts, "open", "", "", NOW).unwrap();
    assert!(waiting(&s).is_empty());
}
