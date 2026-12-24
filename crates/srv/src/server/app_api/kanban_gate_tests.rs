// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A factory's gates against the Kanban's Accept and a holder's finish.

use super::tests::{get_task, held_task, in_review, task_of};
use super::*;
use crate::server::tests::test_state;

/// Makes the default board a factory with a gate after the build and one after the review.
fn make_factory(state: &AppState) {
    use crate::backend::storage::work_factory::FactoryRecord;
    let board = state.identity_store.work_board_resolve(None, now_ms()).unwrap();
    let gate = |id: &str, after: &str| json!({ "id": id, "after": after, "who": "agent", "needs": "marks" });
    let record = json!({ "graph": { "gates": [gate("built", "progress"), gate("parity", "review")] } });
    let rec = FactoryRecord { board_id: board.id, template: "custom".into(), template_version: 1, record, rev: 1, created_by: "tess".into(), created_at: 1, updated_at: 1 };
    state.identity_store.factory_record_put(&rec).unwrap();
}

#[tokio::test]
async fn a_factorys_open_gate_holds_an_agents_accept_and_finish_and_not_the_persons_accept() {
    let state = test_state();
    let handed_in = in_review(&state, "Naki-2").await;
    let held = held_task(&state, "Loap-3").await;
    make_factory(&state);

    // An accept passes the gate after progress too, and that one is still open.
    let by = Decider::agent("AgentY", false);
    let err = accept_task(&state, &get_task(&state, &handed_in), &by, "", now_ms()).unwrap_err();
    assert!(err.starts_with("REFUSED: gate built is waiting"), "{err}");
    assert_eq!(task_of(&state, &handed_in).await["state"], "review");

    let attempts = state.identity_store.work_queue_get(&held).unwrap().unwrap().attempts;
    let (status, body) = crate::server::work_tasks::finish(&state, None, &held, "Loap-3", attempts, "done", None).await;
    assert_eq!(status, axum::http::StatusCode::CONFLICT);
    assert!(body.0["error"].as_str().unwrap().starts_with("REFUSED: gate built is waiting"), "{}", body.0);
    assert_eq!(task_of(&state, &held).await["state"], "claimed");

    act(&state, json!({"action": "accept", "id": handed_in})).await.unwrap();
    assert_eq!(task_of(&state, &handed_in).await["state"], "done");
    let events = state.identity_store.work_events(&handed_in, 10).unwrap();
    assert!(events.iter().any(|e| e.kind == "accepted" && e.body.contains("accepted while gate built is waiting")), "{events:?}");
}

/// Released back to the backlog, a card still owes its gates: an agent doesn't take it to another board, the person does.
#[tokio::test]
async fn an_agent_does_not_take_a_card_off_a_board_while_a_gate_holds_it() {
    use crate::backend::storage::work_boards::BoardEdit;
    let state = test_state();
    let id = held_task(&state, "Loap-3").await;
    make_factory(&state);
    let attempts = state.identity_store.work_queue_get(&id).unwrap().unwrap().attempts;
    state.identity_store.work_queue_release(&id, "Loap-3", "", attempts, "back", now_ms()).unwrap().unwrap();
    let elsewhere = BoardEdit { name: Some("Elsewhere".into()), ..Default::default() };
    state.identity_store.work_board_create(&elsewhere, "tess", now_ms()).unwrap();

    let away = json!({ "action": "move", "id": id, "board": "elsewhere" });
    let err = act_as(&state, away.clone(), &Actor::agent("AgentY")).await.unwrap_err();
    assert!(err.starts_with("REFUSED: gate built is waiting"), "{err}");
    act_as(&state, away, &Actor::operator()).await.unwrap();
}

/// Where a spec is approved by accepting it, an agent doesn't turn a spec card into a kind that skips that.
#[tokio::test]
async fn an_agent_does_not_change_a_spec_card_into_a_kind_that_skips_its_approval() {
    use crate::backend::storage::work_factory::FactoryRecord;
    let state = test_state();
    let id = held_task(&state, "Loap-3").await;
    act(&state, json!({ "action": "edit", "id": id, "kind": "spec" })).await.unwrap();
    let board = state.identity_store.work_board_resolve(None, now_ms()).unwrap();
    let record = json!({ "graph": { "gates": [{ "id": "spec-approval", "after": "review", "tracked": true }] } });
    let rec = FactoryRecord { board_id: board.id, template: "custom".into(), template_version: 1, record, rev: 1, created_by: "tess".into(), created_at: 1, updated_at: 1 };
    state.identity_store.factory_record_put(&rec).unwrap();

    let change = json!({ "action": "edit", "id": id, "kind": "fix" });
    let err = act_as(&state, change.clone(), &Actor::agent("AgentY")).await.unwrap_err();
    assert!(err.starts_with("REFUSED: gate spec-approval"), "{err}");
    assert_eq!(get_task(&state, &id).item.kind, "spec");
    act_as(&state, change, &Actor::operator()).await.unwrap();
}
