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

    let by = Decider::agent("AgentY", false);
    let err = accept_task(&state, &get_task(&state, &handed_in), &by, "", now_ms()).unwrap_err();
    assert!(err.starts_with("REFUSED: gate parity is waiting"), "{err}");
    assert_eq!(task_of(&state, &handed_in).await["state"], "review");

    let attempts = state.identity_store.work_queue_get(&held).unwrap().unwrap().attempts;
    let (status, body) = crate::server::work_tasks::finish(&state, None, &held, "Loap-3", attempts, "done", None).await;
    assert_eq!(status, axum::http::StatusCode::CONFLICT);
    assert!(body.0["error"].as_str().unwrap().starts_with("REFUSED: gate built is waiting"), "{}", body.0);
    assert_eq!(task_of(&state, &held).await["state"], "claimed");

    act(&state, json!({"action": "accept", "id": handed_in})).await.unwrap();
    assert_eq!(task_of(&state, &handed_in).await["state"], "done");
    let events = state.identity_store.work_events(&handed_in, 10).unwrap();
    assert!(events.iter().any(|e| e.kind == "accepted" && e.body.contains("accepted while gate parity is waiting")), "{events:?}");
}
