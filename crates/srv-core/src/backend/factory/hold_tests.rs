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
    assert_eq!(holding(&s, &t, Move::Finish).unwrap(), None, "an ordinary board");

    make_factory(&s, &[("parity", "review")]);
    let gate = holding(&s, &t, Move::Finish).unwrap().expect("held");
    assert_eq!((gate.id.as_str(), gate.how), ("parity", "waiting"));
    assert_eq!(gate.says(), "gate parity is waiting; an agent that can see the board can pass it");

    pass(&s, "a", "parity");
    assert_eq!(holding(&s, &task(&s, "a"), Move::Finish).unwrap(), None);
}

/// A move asks every gate on the way to where it lands, whatever stage the card shows now.
#[test]
fn a_move_asks_every_gate_it_passes() {
    let (s, _dir) = store();
    let mut t = held(&s, "a");
    make_factory(&s, &[("early", "backlog"), ("built", "progress"), ("parity", "review")]);
    let asked = |t: &BoardTask, mv: Move| holding(&s, t, mv).unwrap().map(|g| g.id);
    assert_eq!(asked(&t, Move::Start), Some("early".into()), "a claim passes the backlog");
    pass(&s, "a", "early");
    assert_eq!(asked(&t, Move::Start), None);
    assert_eq!(asked(&t, Move::HandIn), Some("built".into()));
    assert_eq!(asked(&t, Move::Finish), Some("built".into()));
    // A linked pull request shows the card in review: the gate after progress is still asked.
    t.card.pr_url = "https://github.com/o/r/pull/7".into();
    assert_eq!(holding_a_finish(&s, &t, true).unwrap().map(|g| g.id), Some("built".into()));
    pass(&s, "a", "built");
    assert_eq!(holding_a_finish(&s, &t, true).unwrap(), None, "the hand-in stops before the gate after review");
    assert_eq!(holding_a_finish(&s, &t, false).unwrap().map(|g| g.id), Some("parity".into()), "done without review passes it");
    // What the card's history says when it is taken off the board.
    let graph = super::super::graph_for_board(&s, &t.card.board_id).unwrap();
    let marks = s.factory_gate_marks(None, None).unwrap();
    assert_eq!(unpassed(&t, &rules_of(&graph), &marks), ["parity"]);
}

/// The claim that picks the next task leaves out one a gate holds.
#[test]
fn the_next_claim_skips_a_card_a_gate_holds() {
    let (s, _dir) = store();
    make_factory(&s, &[("early", "backlog")]);
    held(&s, "a");
    s.work_queue_release("a", "agent-a", "", 1, "back", NOW).unwrap().unwrap();
    let filter = ClaimFilter { agent_id: "agent-b".into(), ..ClaimFilter::default() };
    assert!(s.work_queue_claim_in(&filter, None, NOW, 120_000, None).unwrap().is_none());
    pass(&s, "a", "early");
    assert_eq!(s.work_queue_claim_in(&filter, None, NOW, 120_000, None).unwrap().map(|i| i.id), Some("a".into()));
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
