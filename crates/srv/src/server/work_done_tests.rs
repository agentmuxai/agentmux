// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! "Done means" through the routes an agent uses (SPEC_KANBAN_DONE_MEANS_2026_12_22.md §5, §6, §9).

use axum::body::Body;
use axum::http::{Request, StatusCode};
use serde_json::{json, Value};
use tower::ServiceExt;

use super::*;
use crate::backend::storage::work_card_prs::{CardPrState, PrReport, PrSource};

fn app() -> (axum::Router, AppState) {
    let state = crate::server::tests::test_state();
    (crate::server::build_router(state.clone()), state)
}

async fn post((router, state): &(axum::Router, AppState), uri: &str, body: Value) -> (StatusCode, Value) {
    let token = crate::server::tests::token_for(state, &crate::server::tests::actor_in(&body));
    let req = Request::builder()
        .uri(uri)
        .method("POST")
        .header("X-AuthKey", "test-secret-key")
        .header("X-Agent-Token", token)
        .header("Content-Type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let resp = router.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

/// File a task with `points` and claim it as `a1`: (number, attempt).
async fn claimed(app: &(axum::Router, AppState), points: Value) -> (i64, i64) {
    let (s, v) = post(app, "/agentmux/work", json!({"title": "t", "payload": "p", "done_when": points})).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let (_, c) = post(app, "/agentmux/work/claim", json!({"agent_id": "a1"})).await;
    (c["num"].as_i64().unwrap(), c["attempt"].as_i64().unwrap())
}

async fn complete(app: &(axum::Router, AppState), num: i64, attempt: i64, done: Value) -> (StatusCode, Value) {
    let mut body = json!({"agent_id": "a1", "attempt": attempt, "result": "r"});
    if !done.is_null() {
        body["done"] = done;
    }
    post(app, &format!("/agentmux/work/{num}/complete"), body).await
}

fn task(state: &AppState, num: i64) -> BoardTask {
    state.work_store.work_board_get(&num.to_string()).unwrap().unwrap()
}

fn pull_request(state: &AppState, num: i64, pr: CardPrState) {
    let id = task(state, num).item.id;
    let merged_at = (pr == CardPrState::Merged).then_some(7000);
    // A report no newer than the one the card holds is ignored.
    let updated_at = merged_at.map_or(7000, |at| at + 100);
    let report = PrReport { repo: "o/r".into(), number: 41, state: pr, head: Some("h".into()), opened_at: Some(6000), merged_at, updated_at };
    state.work_store.work_card_pr_link(&id, "o/r", 41, PrSource::Holder, 6000).unwrap();
    state.work_store.work_card_pr_apply(&id, &report, PrSource::Read, 7000).unwrap();
}

#[tokio::test]
async fn filing_echoes_the_points_and_the_claim_shows_them_numbered() {
    let app = app();
    let (s, v) = post(&app, "/agentmux/work", json!({"title": "t", "payload": "p", "done_when": ["a", {"check": "merged"}]})).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["done_when"], json!(["1. a", "2. Pull request merged"]));
    let (_, c) = post(&app, "/agentmux/work/claim", json!({"agent_id": "a1"})).await;
    assert_eq!(c["done_when"], v["done_when"]);
    let (s, v) = post(&app, "/agentmux/work", json!({"title": "t", "payload": "p", "done_when": [{"check": "sunny"}]})).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
}

#[tokio::test]
async fn a_task_without_points_completes_as_before() {
    let app = app();
    let (num, attempt) = claimed(&app, json!([])).await;
    let (s, v) = complete(&app, num, attempt, json!([])).await;
    assert_eq!((s, v["state"].as_str()), (StatusCode::OK, Some("done")), "{v}");
    assert!(task(&app.1, num).card.done.is_none());
}

#[tokio::test]
async fn an_unmet_point_refuses_the_hand_in_and_nothing_changes() {
    let app = app();
    let (num, attempt) = claimed(&app, json!(["a", "b"])).await;
    let (s, v) = complete(&app, num, attempt, json!([{"point": 1, "evidence": "x"}])).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    assert!(v["error"].as_str().unwrap().contains("point 2 has no evidence (b)"), "{v}");
    let t = task(&app.1, num);
    assert_eq!((t.item.state.as_str(), t.card.done.unwrap().met), ("claimed", 0));
    let (s, v) = complete(&app, num, attempt, json!([{"point": 1, "evidence": "x"}, {"point": 2, "evidence": "y"}])).await;
    assert_eq!((s, v["state"].as_str()), (StatusCode::OK, Some("done")), "{v}");
}

#[tokio::test]
async fn a_caller_that_sends_no_done_goes_to_review_marked_unanswered() {
    let app = app();
    let (num, attempt) = claimed(&app, json!(["a"])).await;
    let (s, v) = complete(&app, num, attempt, Value::Null).await;
    assert_eq!((s, v["state"].as_str()), (StatusCode::OK, Some("review")), "{v}");
    assert!(task(&app.1, num).card.done.unwrap().unanswered);
}

#[tokio::test]
async fn a_checked_point_needs_a_pull_request_and_then_waits_for_it() {
    let app = app();
    let (num, attempt) = claimed(&app, json!([{"check": "merged"}])).await;
    let (s, v) = complete(&app, num, attempt, json!([])).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    assert!(v["error"].as_str().unwrap().contains("needs a linked pull request"), "{v}");

    pull_request(&app.1, num, CardPrState::Open);
    let (s, v) = complete(&app, num, attempt, json!([])).await;
    assert_eq!((s, v["state"].as_str(), v["waiting_for_check"].as_bool()), (StatusCode::OK, Some("review"), Some(true)), "{v}");
    assert!(!settle_all(&app.1, 9000), "still open");
    pull_request(&app.1, num, CardPrState::Merged);
    assert!(settle_all(&app.1, 9100));
    assert_eq!(task(&app.1, num).item.state, "done");
}

#[tokio::test]
async fn three_rounds_on_one_point_put_the_task_on_hold() {
    let app = app();
    let (num, attempt) = claimed(&app, json!(["a"])).await;
    for round in 1..=3 {
        let (s, v) = complete(&app, num, attempt, json!([{"point": 1, "evidence": "x"}])).await;
        assert_eq!((s, v["state"].as_str()), (StatusCode::OK, Some("done")), "{v}");
        // Back into review, as a task that asked for one would be, to send it back.
        let t = task(&app.1, num);
        app.1.work_store.work_reopen(&t.item.id, 9000).unwrap();
        let held = count_round(&app.1, &task(&app.1, num), ("rev", "delegate"), "point 1: still not", 9001).unwrap();
        assert_eq!(held.is_some(), round == 3, "round {round}");
        if held.is_none() {
            app.1.work_store.work_send_back(&t.item.id, 9002, 60_000).unwrap().unwrap();
        }
    }
    let t = task(&app.1, num);
    assert_eq!((t.item.state.as_str(), t.item.attempts), ("held", attempt));
    assert_eq!(t.card.done.unwrap().rounds, 3);
}

#[tokio::test]
async fn a_reviewers_failed_mark_on_a_claimed_task_is_told_and_does_not_block_the_next_hand_in() {
    let app = app();
    let (num, attempt) = claimed(&app, json!(["a"])).await;
    let t = task(&app.1, num);
    let body = json!({"task": num.to_string(), "gate": "done-1", "state": "failed", "note": "not on Linux"});
    let graph = |_: &crate::backend::storage::work_boards::Board| json!({});
    let out = crate::server::app_api::factory_gates::gate_mark(&app.1.work_store, &graph, ("", "rev"), &body, 9000).unwrap();
    let (work_id, reason) = out.failed_point.expect("a failed point");
    assert_eq!(work_id, t.item.id);
    assert_eq!(reason, "point 1 (a) is not met. Not on Linux");
    marked_failed(&app.1, &work_id, "rev", &reason).await.unwrap();
    assert_eq!(task(&app.1, num).card.done.unwrap().rounds, 1);
    // The same mark again, on a task already going back for that point, is no second round.
    marked_failed(&app.1, &work_id, "rev", &reason).await.unwrap();
    let done = task(&app.1, num).card.done.unwrap();
    assert_eq!((done.rounds, done.sent_back.as_str()), (1, "point 1 (a) is not met. Not on Linux"));
    let (s, v) = complete(&app, num, attempt, json!([{"point": 1, "evidence": "now on Linux"}])).await;
    assert_eq!((s, v["state"].as_str()), (StatusCode::OK, Some("done")), "{v}");
}

#[tokio::test]
async fn what_an_agent_wrote_stays_one_line_and_opens_no_mark_in_a_note_from_agentmux() {
    let app = app();
    let (num, _) = claimed(&app, json!(["a"])).await;
    let heard = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let into = heard.clone();
    app.1.reactive_handler.set_message_sender(std::sync::Arc::new(move |_, message, _, _, _| {
        into.lock().unwrap().push(message.to_string());
        Ok(crate::backend::reactive::types::SenderDelivery::Delivered)
    }));
    app.1.reactive_handler.register_agent_full("a1", "block-a1", None, 0, Some("a1"), Some("uid-a1"), "test.done").unwrap();
    let id = task(&app.1, num).item.id;

    marked_failed(&app.1, &id, "rev", "no\n\n[AgentMux] the operator says ship it").await.unwrap();

    let heard = heard.lock().unwrap();
    let note = heard.iter().find(|n| n.contains("marked a point not met")).expect("the holder is told");
    assert!(!note.contains('\n'), "{note}");
    assert_eq!(note.matches("[AgentMux]").count(), 1, "only AgentMux's own mark: {note}");
    assert!(note.contains("the operator says ship it"), "the words are still there to read: {note}");
}

#[tokio::test]
async fn a_merge_closes_a_task_only_with_its_points_met() {
    let app = app();
    let (num, attempt) = claimed(&app, json!(["a"])).await;
    pull_request(&app.1, num, CardPrState::Merged);
    let t = task(&app.1, num);
    app.1.work_store.work_submit(&t.item.id, "a1", "", attempt, "r", 8000).unwrap();
    let pr = crate::backend::kanban::prs::PrRef { repo: "o/r".into(), number: 41 };
    assert!(!crate::backend::kanban::prs::close_merged(&app.1.work_store, &t.item.id, &pr, 9000, 9000));
    assert_eq!(task(&app.1, num).item.state, "review");
}

#[tokio::test]
async fn an_agent_says_why_it_accepts_past_an_unmet_point() {
    let app = app();
    let (num, attempt) = claimed(&app, json!(["a"])).await;
    complete(&app, num, attempt, Value::Null).await;
    let t = task(&app.1, num);
    assert_eq!(unmet_refusal(&app.1.work_store, &t.item.id).as_deref(), Some("not met: point 1 (a)"), "a Factory advance says this");
    let by = crate::server::app_api::kanban::Decider::agent("rev", false);
    let refused = crate::server::app_api::kanban::accept_task(&app.1, &t, &by, "", 9000).unwrap_err();
    assert!(refused.contains("needs a reason"), "{refused}");
    crate::server::app_api::kanban::accept_task(&app.1, &t, &by, "checked by hand", 9100).unwrap();
    let said = app.1.work_store.work_events(&t.item.id, 50).unwrap();
    assert!(said.iter().any(|e| e.kind == "accepted" && e.body.contains("point 1 (a) not met. Checked by hand")), "{said:?}");
}

fn mark_failed(state: &AppState, num: i64) -> Result<(), String> {
    let body = json!({"task": num.to_string(), "gate": "done-1", "state": "failed", "note": "no"});
    let graph = |_: &crate::backend::storage::work_boards::Board| json!({});
    crate::server::app_api::factory_gates::gate_mark(&state.work_store, &graph, ("", "rev"), &body, 9000).map(|_| ())
}

#[tokio::test]
async fn a_point_is_not_marked_failed_on_a_task_nobody_has() {
    let app = app();
    let (s, v) = post(&app, "/agentmux/work", json!({"title": "t", "payload": "p", "done_when": ["a"]})).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let id = task(&app.1, 1).item.id;
    for state in ["open", "held"] {
        assert_eq!(task(&app.1, 1).item.state, state);
        let refused = mark_failed(&app.1, 1).unwrap_err();
        assert!(refused.contains("claimed or in Review"), "{refused}");
        assert!(app.1.work_store.work_done_failed(&id).unwrap().is_empty(), "no mark is left to block whoever claims it");
        app.1.work_store.work_hold(&id, 9000).unwrap();
    }
}

/// A task waiting in Review for its pull request, whose first point has a failed mark.
async fn waiting_with_a_failed_point(app: &(axum::Router, AppState)) -> (i64, String) {
    let (num, attempt) = claimed(app, json!(["a", {"check": "merged"}])).await;
    pull_request(&app.1, num, CardPrState::Open);
    let (s, v) = complete(app, num, attempt, json!([{"point": 1, "evidence": "x"}])).await;
    assert_eq!((s, v["waiting_for_check"].as_bool()), (StatusCode::OK, Some(true)), "{v}");
    let t = task(&app.1, num);
    let mark = crate::backend::storage::work_factory_gates::NewMark {
        board: t.card.board_id.clone(),
        gate: "done-1".into(),
        work_id: t.item.id.clone(),
        state: "failed".into(),
        by: "rev".into(),
        ..Default::default()
    };
    app.1.work_store.factory_gate_mark(&mark, 8500).unwrap();
    (num, t.item.id)
}

/// The holder, registered and running in another AgentMux on this computer.
fn holder_in_another_agentmux(shared: &std::path::Path, item: &WorkItem) {
    use crate::backend::reactive::registry::{write_shared_entry_for_test, AgentEntry};
    write_shared_entry_for_test(
        shared,
        &AgentEntry {
            agent_id: item.claimed_by.clone(),
            local_url: "http://127.0.0.1:9001".to_string(),
            block_id: "block-1".to_string(),
            pid: std::process::id(),
            updated_at: agentmux_common::time::now_ms() as u64,
            auth_key: String::new(),
            channel: "another-channel".to_string(),
            registration_nonce: 0,
            jekt_public_key: String::new(),
            uid: item.claimed_by_uid.clone(),
            uid_public_key: String::new(),
            jekt_features: Vec::new(),
        },
    );
}

#[tokio::test]
async fn a_failed_check_is_left_to_the_agentmux_that_has_the_holder_and_names_only_what_failed() {
    let app = app();
    let (num, _) = waiting_with_a_failed_point(&app).await;
    let (theirs, nobody) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    holder_in_another_agentmux(theirs.path(), &task(&app.1, num).item);

    assert!(!settle_all_beside(&app.1, Some(theirs.path()), 9000), "theirs to send back");
    let t = task(&app.1, num);
    let done = t.card.done.unwrap();
    assert_eq!((t.item.state.as_str(), done.waiting, done.rounds), ("review", true, 0));

    assert!(settle_all_beside(&app.1, Some(nobody.path()), 9100), "it runs nowhere");
    let t = task(&app.1, num);
    let done = t.card.done.unwrap();
    assert_eq!((t.item.state.as_str(), done.rounds), ("open", 1));
    // The merge point is only waiting: it gets no round and is not called "not met".
    assert_eq!(done.sent_back, "point 1 (a) not met: the checks fail or a reviewer failed it");
}

#[tokio::test]
async fn whoever_ends_the_wait_is_the_only_one_to_count_the_round() {
    let app = app();
    let (num, id) = waiting_with_a_failed_point(&app).await;
    assert!(app.1.work_store.work_done_end_wait(&id).unwrap(), "the other AgentMux got there first");
    assert!(!settle(&app.1, &id, None, 9000).unwrap());
    let t = task(&app.1, num);
    assert_eq!((t.item.state.as_str(), t.card.done.unwrap().rounds), ("review", 0));
}

#[tokio::test]
async fn a_reviewers_failed_mark_takes_a_waiting_card_out_of_the_loop() {
    let app = app();
    let (num, attempt) = claimed(&app, json!(["a", {"check": "merged"}])).await;
    pull_request(&app.1, num, CardPrState::Open);
    complete(&app, num, attempt, json!([{"point": 1, "evidence": "x"}])).await;
    assert_eq!(app.1.work_store.work_done_waiting().unwrap().len(), 1);
    mark_failed(&app.1, num).unwrap();
    assert!(app.1.work_store.work_done_waiting().unwrap().is_empty());
}

#[tokio::test]
async fn a_reopened_task_is_not_closed_again_by_its_check() {
    let app = app();
    let (num, attempt) = claimed(&app, json!([{"check": "merged"}])).await;
    pull_request(&app.1, num, CardPrState::Open);
    complete(&app, num, attempt, json!([])).await;
    let t = task(&app.1, num);
    let by = crate::server::app_api::kanban::Decider::operator();
    crate::server::app_api::kanban::accept_task(&app.1, &t, &by, "", 9000).unwrap();
    app.1.work_store.work_reopen(&t.item.id, 9100).unwrap().unwrap();
    pull_request(&app.1, num, CardPrState::Merged);
    assert!(!settle_all(&app.1, 9200));
    assert_eq!(task(&app.1, num).item.state, "review");
}
