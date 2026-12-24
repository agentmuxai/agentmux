// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use serde_json::json;

use super::*;
use crate::backend::kanban::prs::{close_merged, PrRef};
use crate::backend::storage::work_factory::FactoryRecord;
use crate::backend::storage::work_factory_gates::{mark_state, NewMark};
use crate::backend::storage::work_queue::{ClaimFilter, WorkItem};

const NOW: i64 = 1_800_000_000_000;

fn store() -> (Store, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let s = Store::open_identity_store(&dir.path().join("identity-store.db")).unwrap();
    (s, dir)
}

/// Makes the default board a factory with a gate an agent marks after each of `after`.
fn make_factory(s: &Store, after: &[(&str, &str)]) {
    let board = s.work_board_resolve(None, NOW).unwrap();
    let gates: Vec<_> = after.iter().map(|(id, stage)| json!({ "id": id, "after": stage, "who": "agent", "needs": "marks" })).collect();
    s.factory_record_put(&FactoryRecord {
        board_id: board.id,
        template: "custom".into(),
        template_version: 1,
        record: json!({ "graph": { "gates": gates } }),
        rev: 1,
        created_by: "tester".into(),
        created_at: NOW,
        updated_at: NOW,
    })
    .unwrap();
}

/// A task `agent-a` holds.
fn held(s: &Store, id: &str) -> BoardTask {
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
    let filter = ClaimFilter { agent_id: "agent-a".into(), ..ClaimFilter::default() };
    s.work_claim_one(id, &filter, NOW, 120_000).unwrap().unwrap();
    task(s, id)
}

fn task(s: &Store, id: &str) -> BoardTask {
    s.work_board_get(id).unwrap().unwrap()
}

fn in_review(s: &Store, id: &str) -> BoardTask {
    let t = held(s, id);
    s.work_submit(id, "agent-a", "", t.item.attempts, "done", NOW).unwrap().unwrap();
    task(s, id)
}

fn pass(s: &Store, id: &str, gate: &str) {
    let board = task(s, id).card.board_id;
    let mark = NewMark { board, gate: gate.into(), work_id: id.into(), state: mark_state::PASSED.into(), by: "agent-b".into(), ..NewMark::default() };
    s.factory_gate_mark(&mark, NOW).unwrap();
}

#[test]
fn an_open_gate_holds_a_factory_card_and_no_card_of_an_ordinary_board() {
    let (s, _dir) = store();
    let t = in_review(&s, "a");
    assert_eq!(holding(&s, &t).unwrap(), None, "an ordinary board");

    make_factory(&s, &[("parity", "review")]);
    let gate = holding(&s, &t).unwrap().expect("held");
    assert_eq!((gate.id.as_str(), gate.how), ("parity", "waiting"));
    assert_eq!(gate.says(), "gate parity is waiting; an agent that can see the board can pass it");

    pass(&s, "a", "parity");
    assert_eq!(holding(&s, &task(&s, "a")).unwrap(), None);
}

#[test]
fn a_finish_is_held_only_when_it_would_leave_the_stage() {
    let (s, _dir) = store();
    make_factory(&s, &[("built", "progress")]);
    let mut t = held(&s, "a");
    for to_review in [true, false] {
        assert_eq!(holding_a_finish(&s, &t, to_review).unwrap().map(|g| g.id), Some("built".into()), "to_review {to_review}");
    }
    // A card waiting on a question is still where it was worked.
    t.item.state = work_state::BLOCKED.to_string();
    assert!(holding_a_finish(&s, &t, false).unwrap().is_some());

    make_factory(&s, &[("parity", "review")]);
    // With a pull request the card is in the review stage already: handing it in moves it past nothing, finishing it does.
    t.item.state = work_state::CLAIMED.to_string();
    t.card.pr_url = "https://github.com/o/r/pull/7".into();
    assert_eq!(holding_a_finish(&s, &t, true).unwrap(), None);
    assert!(holding_a_finish(&s, &t, false).unwrap().is_some());
}

#[test]
fn a_merge_leaves_a_held_card_in_review_until_the_gate_has_passed() {
    let (s, _dir) = store();
    make_factory(&s, &[("parity", "review")]);
    in_review(&s, "a");
    let pr = PrRef { repo: "o/r".into(), number: 7 };

    assert!(!close_merged(&s, "a", &pr, NOW));
    assert!(!close_merged(&s, "a", &pr, NOW + 1));
    assert_eq!(task(&s, "a").item.state, work_state::REVIEW);
    let said: Vec<String> = s.work_events("a", 50).unwrap().into_iter().filter(|e| e.kind == "gate_hold").map(|e| e.body).collect();
    assert_eq!(said, ["PR #7 merged; gate parity is waiting; an agent that can see the board can pass it"], "said once");

    pass(&s, "a", "parity");
    assert!(close_merged(&s, "a", &pr, NOW + 2));
    assert_eq!(task(&s, "a").item.state, work_state::DONE);
}
