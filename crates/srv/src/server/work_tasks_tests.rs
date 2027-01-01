// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Kanban's agent routes end to end through the router (SPEC_WARDEN_KANBAN_2026_10_20.md).

use axum::body::Body;
use axum::http::{Request, StatusCode};
use serde_json::{json, Value};
use tower::ServiceExt;

#[test]
fn a_filing_that_names_no_repository_stores_none_and_the_notice_still_sees_the_checkout() {
    assert_eq!(super::stored_repo(None), "");
    assert_eq!(super::stored_repo(Some("   ")), "");
    assert_eq!(super::stored_repo(Some(" acme/app ")), "acme/app");
    assert_eq!(super::notice_repo("", false, "fork/app"), "fork/app");
    assert_eq!(super::notice_repo("   ", false, "fork/app"), "fork/app");
    assert_eq!(super::notice_repo("", true, "fork/app"), "");
    assert_eq!(super::notice_repo("acme/app", false, "fork/app"), "acme/app");
}

/// A router and the state behind it; a request acts as the agent its body names.
struct Api {
    router: axum::Router,
    state: crate::server::AppState,
}

fn app() -> Api {
    app_and_state().0
}

async fn post(app: &Api, uri: &str, body: Value) -> (StatusCode, Value) {
    let token = crate::server::tests::token_for(&app.state, &crate::server::tests::actor_in(&body));
    let req = Request::builder()
        .uri(uri)
        .method("POST")
        .header("X-AuthKey", "test-secret-key")
        .header("X-Agent-Token", token)
        .header("Content-Type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let resp = app.router.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

#[tokio::test]
async fn tasks_get_numbers_that_work_wherever_an_id_does() {
    let app = app();
    let (s, v) = post(&app, "/agentmux/work", json!({"title": "t", "payload": "p"})).await;
    assert_eq!(s, StatusCode::OK);
    let num = v["num"].as_i64().expect("a number");
    let (_, c) = post(&app, "/agentmux/work/claim", json!({"agent_id": "a1"})).await;
    assert_eq!(c["num"].as_i64(), Some(num));
    let attempt = c["attempt"].as_i64().unwrap();
    let (s, _) = post(&app, &format!("/agentmux/work/{num}/heartbeat"), json!({"agent_id": "a1", "attempt": attempt})).await;
    assert_eq!(s, StatusCode::OK, "the number is accepted as the id");
}

#[tokio::test]
async fn a_document_link_must_be_a_full_path() {
    let app = app();
    post(&app, "/agentmux/work", json!({"title": "t", "payload": "p"})).await;
    let (_, c) = post(&app, "/agentmux/work/claim", json!({"agent_id": "a1"})).await;
    let (num, attempt) = (c["num"].as_i64().unwrap(), c["attempt"].as_i64().unwrap());
    let uri = format!("/agentmux/work/{num}/update");
    let update = |doc: &str| json!({"agent_id": "a1", "attempt": attempt, "doc": doc});

    let (s, v) = post(&app, &uri, update("docs/specs/SPEC_X.md")).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    assert!(v["error"].as_str().unwrap().contains("relative path"), "{v}");
    for ok in ["C:/Users/a/SPEC_X.md", r"c:\Users\a\SPEC_X.md", "/home/a/SPEC_X.md", "~/work/SPEC_X.md", r"\\host\share\SPEC_X.md"] {
        let (s, v) = post(&app, &uri, update(ok)).await;
        assert_eq!(s, StatusCode::OK, "{ok}: {v}");
    }

    let submit = json!({"agent_id": "a1", "attempt": attempt, "text": "done", "doc": "SPEC_X.md"});
    let (s, v) = post(&app, &format!("/agentmux/work/{num}/submit"), submit).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "submit checks it too: {v}");
}

#[tokio::test]
async fn a_build_claimed_by_anyone_is_shown_its_specs_document() {
    let app = app();
    let (_, pair) = post(&app, "/agentmux/work", json!({"title": "Feature", "payload": "p", "first": "spec"})).await;
    let (spec_num, build_num) = (pair["num"].as_i64().unwrap(), pair["build_num"].as_i64().unwrap());

    let (_, c) = post(&app, "/agentmux/work/claim", json!({"agent_id": "writer"})).await;
    assert_eq!(c["num"].as_i64(), Some(spec_num), "the build waits for its spec");
    assert_eq!(c["after"], json!([]), "a spec starts after nothing");
    let doc = "C:/work/SPEC_FEATURE.md";
    let done = json!({"agent_id": "writer", "attempt": c["attempt"], "text": "approved", "doc": doc});
    let (s, v) = post(&app, &format!("/agentmux/work/{spec_num}/submit"), done).await;
    assert_eq!(s, StatusCode::OK, "{v}");

    // Another agent takes the build; no unlock note went to it, the claim carries the path.
    let (_, c) = post(&app, "/agentmux/work/claim", json!({"agent_id": "builder"})).await;
    assert_eq!(c["num"].as_i64(), Some(build_num), "{c}");
    let after = c["after"].as_array().expect("after");
    assert_eq!(after.len(), 1);
    assert_eq!((after[0]["num"].as_i64(), after[0]["doc"].as_str()), (Some(spec_num), Some(doc)), "{after:?}");
}

#[tokio::test]
async fn finishing_a_task_names_the_next_one_waiting_for_the_agent() {
    let app = app();
    post(&app, "/agentmux/work", json!({"title": "first", "payload": "p", "target_agent": "a1"})).await;
    let (_, c) = post(&app, "/agentmux/work/claim", json!({"agent_id": "a1"})).await;
    let (first, attempt) = (c["num"].as_i64().unwrap(), c["attempt"].as_i64().unwrap());
    let (_, second) = post(&app, "/agentmux/work", json!({"title": "second", "payload": "p", "target_agent": "a1"})).await;
    post(&app, "/agentmux/work", json!({"title": "someone else's", "payload": "p", "target_agent": "a2"})).await;

    let (s, v) =
        post(&app, &format!("/agentmux/work/{first}/complete"), json!({"agent_id": "a1", "attempt": attempt, "result": "done"})).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["state"], "done", "no review asked for: done");
    assert_eq!(v["next"]["num"], second["num"]);
    assert_eq!(v["next"]["title"], "second");
    assert_eq!(v["waiting"], 1);
}

#[tokio::test]
async fn a_held_stage_is_not_offered_as_next_and_a_claim_by_id_names_the_hold() {
    let (app, state) = app_and_state();
    post(&app, "/agentmux/work", json!({"title": "first", "payload": "p", "target_agent": "a1"})).await;
    let (_, c) = post(&app, "/agentmux/work/claim", json!({"agent_id": "a1"})).await;
    let (first, attempt) = (c["num"].as_i64().unwrap(), c["attempt"].as_i64().unwrap());
    let (_, second) = post(&app, "/agentmux/work", json!({"title": "second", "payload": "p", "target_agent": "a1"})).await;
    let second_num = second["num"].as_i64().unwrap().to_string();
    let board = state.work_store.work_board_resolve(None, 1_800_000_000_000).unwrap();
    state.work_store.factory_stage_hold(&board.id, "backlog", "freeze", "a1", 1_800_000_000_000).unwrap();

    let (s, v) = post(&app, &format!("/agentmux/work/{first}/complete"), json!({"agent_id": "a1", "attempt": attempt, "text": "done"})).await;
    assert_eq!(s, StatusCode::OK);
    assert!(v["next"].is_null(), "a task on a held stage is not offered as next: {v}");
    assert_eq!(v["waiting"], 0, "{v}");

    let (s, v) = post(&app, "/agentmux/work/claim", json!({"agent_id": "a1", "id": second_num})).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["claimed"], false);
    let why = v["why"].as_str().unwrap_or("");
    assert!(why.contains("backlog") && why.contains("freeze"), "the refusal names the hold: {v}");
}

#[tokio::test]
async fn a_task_that_needs_review_is_handed_in_not_done_and_ask_blocks_it() {
    let app = app();
    post(&app, "/agentmux/work", json!({"title": "t", "payload": "p", "review": true})).await;
    let (_, c) = post(&app, "/agentmux/work/claim", json!({"agent_id": "a1"})).await;
    let (num, attempt) = (c["num"].as_i64().unwrap(), c["attempt"].as_i64().unwrap());

    let (s, _) = post(&app, &format!("/agentmux/work/{num}/update"), json!({"agent_id": "a1", "attempt": attempt + 1, "note": "x"})).await;
    assert_eq!(s, StatusCode::CONFLICT, "a stale attempt");
    let (s, _) = post(
        &app,
        &format!("/agentmux/work/{num}/update"),
        json!({"agent_id": "a1", "attempt": attempt, "note": "half way", "checklist": [{"text": "a", "status": "completed"}]}),
    )
    .await;
    assert_eq!(s, StatusCode::OK);

    let (s, v) = post(&app, &format!("/agentmux/work/{num}/ask"), json!({"agent_id": "a1", "attempt": attempt, "text": "which one?"})).await;
    assert_eq!((s, v["state"].as_str()), (StatusCode::OK, Some("blocked")));
    let (s, _) = post(&app, &format!("/agentmux/work/{num}/ask"), json!({"agent_id": "a1", "attempt": attempt, "text": ""})).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "a question is required");

    let (s, v) =
        post(&app, &format!("/agentmux/work/{num}/submit"), json!({"agent_id": "a1", "attempt": attempt, "text": "PR #1"})).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["state"], "review", "the agent can't accept its own work");
    assert!(v["next"].is_null());
}

#[tokio::test]
async fn filing_for_later_can_hold_a_task_out_of_reach() {
    let app = app();
    post(&app, "/agentmux/work", json!({"title": "later", "payload": "p", "hold": true})).await;
    let (_, c) = post(&app, "/agentmux/work/claim", json!({"agent_id": "a1"})).await;
    assert_eq!(c["claimed"], false, "held: nobody takes it");
}

// SPEC_KANBAN_AGENTS_HOLD_AND_UNHOLD_2026_10_22.md: agents hold and unhold.

/// A router and the state behind it, to read a task's history.
fn app_and_state() -> (Api, crate::server::AppState) {
    let state = crate::server::tests::test_state();
    (Api { router: crate::server::build_router(state.clone()), state: state.clone() }, state)
}

fn history(state: &crate::server::AppState, num: i64) -> Vec<(String, String, String)> {
    let id = state.identity_store.work_board_get(&num.to_string()).unwrap().unwrap().item.id;
    state.identity_store.work_events(&id, 100).unwrap().into_iter().map(|e| (e.kind, e.actor, e.body)).collect()
}

#[tokio::test]
async fn any_agent_holds_and_unholds_a_waiting_task_and_the_history_says_who() {
    let (app, state) = app_and_state();
    let (_, v) = post(&app, "/agentmux/work", json!({"title": "t", "payload": "p", "target_agent": "a1"})).await;
    let num = v["num"].as_i64().unwrap();

    let (s, v) = post(&app, &format!("/agentmux/work/{num}/hold"), json!({"agent_id": "a2", "reason": "waiting on a reply"})).await;
    assert_eq!((s, v["state"].as_str(), v["changed"].as_bool()), (StatusCode::OK, Some("held"), Some(true)), "another agent's task: {v}");
    let (_, c) = post(&app, "/agentmux/work/claim", json!({"agent_id": "a1"})).await;
    assert_eq!(c["claimed"], false, "held: nobody takes it");
    let (s, v) = post(&app, &format!("/agentmux/work/{num}/hold"), json!({"agent_id": "a2"})).await;
    assert_eq!((s, v["changed"].as_bool()), (StatusCode::OK, Some(false)), "a repeat is not an error");

    let (s, v) = post(&app, &format!("/agentmux/work/{num}/unhold"), json!({"agent_id": "a3", "reason": "it came"})).await;
    assert_eq!((s, v["state"].as_str(), v["for"].as_str()), (StatusCode::OK, Some("open"), Some("a1")));
    let (s, v) = post(&app, &format!("/agentmux/work/{num}/unhold"), json!({"agent_id": "a3"})).await;
    assert_eq!((s, v["changed"].as_bool()), (StatusCode::OK, Some(false)));

    let rows = history(&state, num);
    let moves: Vec<_> = rows.iter().filter(|(k, _, _)| k == "held" || k == "unheld").collect();
    assert_eq!(moves.len(), 2, "one row per move, none for a repeat: {rows:?}");
    assert!(moves.iter().any(|(k, a, b)| k == "held" && a == "a2" && b == "waiting on a reply"));
    assert!(moves.iter().any(|(k, a, b)| k == "unheld" && a == "a3" && b == "it came"));
    let (_, c) = post(&app, "/agentmux/work/claim", json!({"agent_id": "a1"})).await;
    assert_eq!(c["num"].as_i64(), Some(num));
}

#[tokio::test]
async fn a_claim_recovers_a_task_whose_lease_ran_out_and_the_history_says_so() {
    let (app, state) = app_and_state();
    let (_, v) = post(&app, "/agentmux/work", json!({"title": "t", "payload": "p"})).await;
    let num = v["num"].as_i64().unwrap();
    let (_, c) = post(&app, "/agentmux/work/claim", json!({"agent_id": "a1", "lease_ms": 1})).await;
    assert_eq!(c["num"].as_i64(), Some(num));
    let first = c["attempt"].as_i64().unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(30)).await;

    let (_, c) = post(&app, "/agentmux/work/claim", json!({"agent_id": "a2"})).await;
    assert_eq!(c["num"].as_i64(), Some(num), "the next claimer gets the expired task: {c}");
    assert!(c["attempt"].as_i64().unwrap() > first, "a new attempt: {c}");
    let rows = history(&state, num);
    assert!(rows.iter().any(|(k, _, why)| k == "expired" && why == "lease expired"), "{rows:?}");
}

#[tokio::test]
async fn claims_are_kept_over_a_start_while_their_holders_are_resumed() {
    let (app, state) = app_and_state();
    let (_, v) = post(&app, "/agentmux/work", json!({"title": "t", "payload": "p"})).await;
    let num = v["num"].as_i64().unwrap();
    let (_, c) = post(&app, "/agentmux/work/claim", json!({"agent_id": "a1", "lease_ms": 1})).await;
    assert_eq!(c["num"].as_i64(), Some(num));
    tokio::time::sleep(std::time::Duration::from_millis(30)).await;

    super::hold_claims_over_a_start(&state, agentmux_common::time::now_ms());
    let (_, c) = post(&app, "/agentmux/work/claim", json!({"agent_id": "a2"})).await;
    assert_eq!(c["claimed"].as_bool(), Some(false), "a1 is not back yet, and keeps its task: {c}");
}

/// Reap the expired claims without taking the task itself: a claim for a kind nothing matches.
async fn reap_expired(app: &Api) {
    let (s, v) = post(app, "/agentmux/work/claim", json!({"agent_id": "reaper", "kind": "no-such-kind"})).await;
    assert_eq!(s, StatusCode::OK, "{v}");
}

#[tokio::test]
async fn a_holder_can_complete_its_own_task_after_its_lease_expired() {
    let app = app();
    let (_, v) = post(&app, "/agentmux/work", json!({"title": "t", "payload": "p", "max_attempts": 1})).await;
    let num = v["num"].as_i64().unwrap();
    let (_, c) = post(&app, "/agentmux/work/claim", json!({"agent_id": "a1", "lease_ms": 1})).await;
    let attempt = c["attempt"].as_i64().unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(30)).await;
    reap_expired(&app).await;

    let (s, v) = post(
        &app,
        &format!("/agentmux/work/{num}/complete"),
        json!({"agent_id": "a1", "attempt": attempt, "result": "done"}),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["state"], "done", "{v}");
}

#[tokio::test]
async fn a_holder_can_submit_its_own_task_after_its_lease_expired() {
    let app = app();
    let (_, v) = post(
        &app,
        "/agentmux/work",
        json!({"title": "t", "payload": "p", "max_attempts": 1, "review": true}),
    )
    .await;
    let num = v["num"].as_i64().unwrap();
    let (_, c) = post(&app, "/agentmux/work/claim", json!({"agent_id": "a1", "lease_ms": 1})).await;
    let attempt = c["attempt"].as_i64().unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(30)).await;
    reap_expired(&app).await;

    let (s, v) = post(
        &app,
        &format!("/agentmux/work/{num}/submit"),
        json!({"agent_id": "a1", "attempt": attempt, "text": "PR #1"}),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["state"], "review", "{v}");
}

#[tokio::test]
async fn a_holder_can_reclaim_by_id_its_own_task_after_its_lease_expired() {
    let app = app();
    let (_, v) = post(&app, "/agentmux/work", json!({"title": "t", "payload": "p", "max_attempts": 1})).await;
    let num = v["num"].as_i64().unwrap();
    let (_, c) = post(&app, "/agentmux/work/claim", json!({"agent_id": "a1", "lease_ms": 1})).await;
    let first = c["attempt"].as_i64().unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(30)).await;

    let (s, again) = post(&app, "/agentmux/work/claim", json!({"agent_id": "a1", "id": num.to_string()})).await;
    assert_eq!(s, StatusCode::OK, "{again}");
    assert_eq!(again["claimed"], true, "{again}");
    assert_eq!(again["num"].as_i64(), Some(num));
    assert!(again["attempt"].as_i64().unwrap() > first, "a new attempt: {again}");
}

#[tokio::test]
async fn another_agents_claim_after_expiry_wins_and_the_old_holder_is_refused() {
    let app = app();
    let (_, v) = post(&app, "/agentmux/work", json!({"title": "t", "payload": "p"})).await;
    let num = v["num"].as_i64().unwrap();
    let (_, c) = post(&app, "/agentmux/work/claim", json!({"agent_id": "a1", "lease_ms": 1})).await;
    let old_attempt = c["attempt"].as_i64().unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(30)).await;

    let (_, c2) = post(&app, "/agentmux/work/claim", json!({"agent_id": "a2", "id": num.to_string()})).await;
    assert_eq!(c2["claimed"], true, "{c2}");
    let (s, v) = post(&app, "/agentmux/work/claim", json!({"agent_id": "a1", "id": num.to_string()})).await;
    assert_eq!((s, v["claimed"].as_bool()), (StatusCode::OK, Some(false)), "{v}");
    let (s, v) = post(
        &app,
        &format!("/agentmux/work/{num}/complete"),
        json!({"agent_id": "a1", "attempt": old_attempt, "result": "stale"}),
    )
    .await;
    assert_eq!(s, StatusCode::CONFLICT, "{v}");
    let (s, v) = post(
        &app,
        &format!("/agentmux/work/{num}/complete"),
        json!({"agent_id": "a2", "attempt": c2["attempt"], "result": "done"}),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
}

#[tokio::test]
async fn only_its_holder_can_put_a_claimed_task_on_hold_and_the_pause_costs_no_attempt() {
    let app = app();
    post(&app, "/agentmux/work", json!({"title": "t", "payload": "p"})).await;
    let (_, c) = post(&app, "/agentmux/work/claim", json!({"agent_id": "a1"})).await;
    let (num, attempt) = (c["num"].as_i64().unwrap(), c["attempt"].as_i64().unwrap());

    let (s, v) = post(&app, &format!("/agentmux/work/{num}/hold"), json!({"agent_id": "a2"})).await;
    assert_eq!(s, StatusCode::CONFLICT);
    assert!(v["error"].as_str().unwrap().contains("a1"), "names who is working on it: {v}");
    let (s, _) = post(&app, &format!("/agentmux/work/{num}/hold"), json!({"agent_id": "a1"})).await;
    assert_eq!(s, StatusCode::CONFLICT, "its holder, without the attempt");

    let (s, v) = post(&app, &format!("/agentmux/work/{num}/hold"), json!({"agent_id": "a1", "attempt": attempt, "reason": "blocked on X"})).await;
    assert_eq!((s, v["state"].as_str(), v["for"].as_str()), (StatusCode::OK, Some("held"), Some("a1")), "{v}");
    let (_, c) = post(&app, "/agentmux/work/claim", json!({"agent_id": "a1", "id": num.to_string()})).await;
    let again = c["attempt"].as_i64().unwrap();
    assert_eq!((c["claimed"].as_bool(), again), (Some(true), attempt + 1), "a new claim, a new fence");
    assert_eq!(c["item"]["max_attempts"].as_i64(), Some(4), "the pause didn't use up an attempt");
    let (s, _) = post(&app, &format!("/agentmux/work/{num}/update"), json!({"agent_id": "a1", "attempt": attempt, "note": "late"})).await;
    assert_eq!(s, StatusCode::CONFLICT, "the paused claim's attempt no longer works");
}

#[tokio::test]
async fn a_finished_or_questioned_task_cant_be_held_and_an_open_one_cant_be_unheld() {
    let app = app();
    post(&app, "/agentmux/work", json!({"title": "t", "payload": "p", "review": true})).await;
    let (_, c) = post(&app, "/agentmux/work/claim", json!({"agent_id": "a1"})).await;
    let (num, attempt) = (c["num"].as_i64().unwrap(), c["attempt"].as_i64().unwrap());
    post(&app, &format!("/agentmux/work/{num}/ask"), json!({"agent_id": "a1", "attempt": attempt, "text": "which?"})).await;
    let (s, _) = post(&app, &format!("/agentmux/work/{num}/hold"), json!({"agent_id": "a1", "attempt": attempt})).await;
    assert_eq!(s, StatusCode::CONFLICT, "blocked: its question is the pause");
    post(&app, &format!("/agentmux/work/{num}/submit"), json!({"agent_id": "a1", "attempt": attempt, "text": "done"})).await;
    let (s, v) = post(&app, &format!("/agentmux/work/{num}/hold"), json!({"agent_id": "a1"})).await;
    assert_eq!(s, StatusCode::CONFLICT);
    assert!(v["error"].as_str().unwrap().contains("review"), "handed in: {v}");
    let (s, _) = post(&app, &format!("/agentmux/work/{num}/unhold"), json!({"agent_id": "a1"})).await;
    assert_eq!(s, StatusCode::CONFLICT, "not on hold");
    let (s, _) = post(&app, "/agentmux/work/9999/hold", json!({"agent_id": "a1"})).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_named_claim_takes_a_held_task_and_says_why_when_it_cant() {
    let (app, state) = app_and_state();
    let (_, mine) = post(&app, "/agentmux/work", json!({"title": "mine", "payload": "p", "target_agent": "a1", "hold": true})).await;
    let (_, other) = post(&app, "/agentmux/work", json!({"title": "next", "payload": "p", "target_agent": "a1"})).await;
    let (_, theirs) = post(&app, "/agentmux/work", json!({"title": "theirs", "payload": "p", "target_agent": "a2"})).await;
    let num = mine["num"].as_i64().unwrap();

    let (_, c) = post(&app, "/agentmux/work/claim", json!({"agent_id": "a1", "id": format!("#{num}")})).await;
    assert_eq!((c["claimed"].as_bool(), c["num"].as_i64()), (Some(true), Some(num)), "that task, not the open one: {c}");
    let kinds: Vec<_> = history(&state, num).into_iter().map(|(k, _, _)| k).collect();
    assert!(kinds.contains(&"unheld".to_string()) && kinds.contains(&"claimed".to_string()), "{kinds:?}");

    let theirs = theirs["num"].as_i64().unwrap();
    let (_, c) = post(&app, "/agentmux/work/claim", json!({"agent_id": "a1", "id": theirs.to_string()})).await;
    assert_eq!(c["claimed"], false);
    let why = c["why"].as_str().unwrap();
    assert!(why.contains("is for a2 (not running: stopped, parked or gone), not you"), "{c}");
    assert!(why.contains("Tasks move with id and target_agent"), "it says how to go on: {c}");
    let (_, c) = post(&app, "/agentmux/work/claim", json!({"agent_id": "a1", "id": num.to_string()})).await;
    assert!(c["why"].as_str().unwrap().contains("claimed"), "already taken: {c}");
    let (_, c) = post(&app, "/agentmux/work/claim", json!({"agent_id": "a1"})).await;
    assert_eq!(c["num"], other["num"], "without id, claim is unchanged");
}

#[tokio::test]
async fn a_reason_that_looks_like_a_credential_is_refused_and_nothing_moves() {
    let (app, state) = app_and_state();
    let (_, v) = post(&app, "/agentmux/work", json!({"title": "t", "payload": "p"})).await;
    let num = v["num"].as_i64().unwrap();
    let (s, _) = post(&app, &format!("/agentmux/work/{num}/hold"), json!({"agent_id": "a1", "reason": "waiting: password=hunter2"})).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    let id = state.identity_store.work_board_get(&num.to_string()).unwrap().unwrap().item.id;
    assert_eq!(state.identity_store.work_queue_get(&id).unwrap().unwrap().state, "open", "nothing moved");
    assert!(history(&state, num).iter().all(|(k, _, _)| k != "held"));
    post(&app, &format!("/agentmux/work/{num}/hold"), json!({"agent_id": "a1"})).await;
    let (s, _) = post(&app, &format!("/agentmux/work/{num}/unhold"), json!({"agent_id": "a1", "reason": "ran rm -rf on it"})).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "unhold too");
}

#[tokio::test]
async fn a_group_member_refused_by_name_is_told_the_real_reason() {
    let (app, state) = app_and_state();
    let block = format!("blk-a1-{}", uuid::Uuid::new_v4());
    state.mstore.agent_group_create("g1", "Group 1", &[block.clone()], 1000).unwrap();
    state.reactive_handler.register_agent_full("a1", &block, None, 0, None, Some("uid-a1"), "test").unwrap();
    let (_, first) = post(&app, "/agentmux/work", json!({"title": "first", "payload": "p"})).await;
    let first = first["num"].as_i64().unwrap();
    let (_, t) = post(
        &app,
        "/agentmux/work",
        json!({"title": "group work", "payload": "p", "target_group": "g1", "after": [first.to_string()]}),
    )
    .await;
    let num = t["num"].as_i64().unwrap();
    let (_, c) = post(&app, "/agentmux/work/claim", json!({"agent_id": "a1", "id": num.to_string()})).await;
    assert_eq!(c["claimed"], false);
    assert!(c["why"].as_str().unwrap().contains(&format!("starts after #{first}")), "a member: {c}");
    let (_, c) = post(&app, "/agentmux/work/claim", json!({"agent_id": "a2", "id": num.to_string(), "groups": ["g1"]})).await;
    assert!(c["why"].as_str().unwrap().contains("group g1"), "not a member, even with a caller-sent group list: {c}");
}

#[tokio::test]
async fn a_group_task_is_claimed_only_by_a_registered_member() {
    let (app, state) = app_and_state();
    let member_block = format!("blk-member-{}", uuid::Uuid::new_v4());
    let outsider_block = format!("blk-outsider-{}", uuid::Uuid::new_v4());
    state.mstore.agent_group_create("g-claim", "Claim group", &[member_block.clone()], 1000).unwrap();
    state.reactive_handler.register_agent_full("member", &member_block, None, 0, None, Some("uid-member"), "test").unwrap();
    state.reactive_handler.register_agent_full("outsider", &outsider_block, None, 0, None, Some("uid-outsider"), "test").unwrap();
    let (_, t) = post(&app, "/agentmux/work", json!({"title": "group work", "payload": "p", "target_group": "g-claim"})).await;
    let num = t["num"].as_i64().unwrap();
    // The outsider sends a group list claiming membership; srv ignores it and resolves membership from the block.
    let (_, c) = post(&app, "/agentmux/work/claim", json!({"agent_id": "outsider", "groups": ["g-claim"]})).await;
    assert_eq!(c["claimed"], false, "a caller-sent group list does not grant membership: {c}");
    let (_, c) = post(&app, "/agentmux/work/claim", json!({"agent_id": "member"})).await;
    assert_eq!(c["claimed"], true, "{c}");
    assert_eq!(c["num"].as_i64(), Some(num));
}

#[tokio::test]
async fn a_task_for_an_unknown_group_is_refused_at_enqueue() {
    let app = app();
    let (s, v) = post(&app, "/agentmux/work", json!({"title": "t", "payload": "p", "target_group": "no-such-group"})).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    assert!(v["error"].as_str().unwrap().contains("no agent group no-such-group"), "{v}");
}

/// A live holder that is out of quota or signed out lets go of a task nobody in
/// particular owns, after 30 minutes with its reset far off; nothing else changes
/// its lease (R5 of SPEC_UNRESPONSIVE_AGENTS_2026_10_23.md).
mod lease_for_an_unavailable_holder {
    use super::super::{holds_on, renews_lease};
    use crate::agents::failure::FailureClass;
    use crate::backend::agent_state::{AgentState, Unavailable};
    use crate::backend::storage::work_queue::WorkItem;

    const MIN: i64 = 60_000;
    const NOW: i64 = 10_000 * MIN;

    #[test]
    fn a_holder_that_said_it_is_waiting_keeps_its_task_until_that_time_ends() {
        let now = NOW as u64;
        assert!(holds_on(true, None, NOW), "running");
        assert!(holds_on(false, Some(now + 1), NOW), "quiet, and said so");
        assert!(!holds_on(false, Some(now), NOW), "the time it named has ended");
        assert!(!holds_on(false, None, NOW), "gone and silent");
    }

    fn task(target_agent: &str, target_uid: &str, target_group: &str) -> WorkItem {
        WorkItem {
            id: "t".into(),
            title: "t".into(),
            payload: String::new(),
            kind: String::new(),
            target_agent: target_agent.into(),
            target_group: target_group.into(),
            priority: 0,
            state: "claimed".into(),
            claimed_by: "Naki-2".into(),
            target_agent_uid: target_uid.into(),
            claimed_by_uid: String::new(),
            claim_expires: None,
            attempts: 1,
            max_attempts: 3,
            created_by: "x".into(),
            created_by_uid: String::new(),
            created_at: 0,
            updated_at: 0,
            not_before: None,
            result: String::new(),
        }
    }

    fn down(state: AgentState, since_min_ago: i64, resets_in_min: Option<i64>) -> Unavailable {
        Unavailable {
            state,
            code: FailureClass::UsageLimit,
            title: String::new(),
            resets_at_ms: resets_in_min.map(|m| (NOW + m * MIN) as u64),
            since_ms: (NOW - since_min_ago * MIN) as u64,
            account_id: None,
        }
    }

    #[test]
    fn a_holder_that_can_work_keeps_its_lease() {
        assert!(renews_lease(&task("", "", ""), None, NOW));
    }

    #[test]
    fn a_task_for_anyone_or_a_group_is_let_go_after_30_minutes_with_the_reset_far_off() {
        for item in [task("", "", ""), task("", "", "reviewers")] {
            assert!(renews_lease(&item, Some(&down(AgentState::Limited, 29, Some(300))), NOW), "not yet 30 minutes");
            assert!(!renews_lease(&item, Some(&down(AgentState::Limited, 30, Some(300))), NOW), "30 minutes, reset in 5 h");
            assert!(renews_lease(&item, Some(&down(AgentState::Limited, 90, Some(59))), NOW), "the reset is within the hour: wait it out");
            assert!(!renews_lease(&item, Some(&down(AgentState::Limited, 90, Some(61))), NOW));
            assert!(!renews_lease(&item, Some(&down(AgentState::Limited, 90, None)), NOW), "no reset known counts as far");
            assert!(!renews_lease(&item, Some(&down(AgentState::SignedOut, 45, None)), NOW), "signed out has no reset");
        }
    }

    #[test]
    fn a_task_aimed_at_an_agent_stays_with_it() {
        let long_gone = down(AgentState::Limited, 600, Some(2_000));
        assert!(renews_lease(&task("Naki-2", "", ""), Some(&long_gone), NOW));
        assert!(renews_lease(&task("", "uid-n", ""), Some(&long_gone), NOW));
    }
}

/// A build with a work store of its own (`task dev`) keeps the queue there: a task
/// it creates and claims never reaches the host's identity store, where the
/// operator's real queue is.
#[tokio::test]
async fn a_task_goes_to_the_work_store_not_the_identity_store() {
    use crate::backend::storage::store::Store;
    let mut state = crate::server::tests::test_state();
    let own = Store::open_in_memory().unwrap();
    own.apply_identity_schema_for_tests().unwrap();
    state.work_store = std::sync::Arc::new(own);
    let app = Api { router: crate::server::build_router(state.clone()), state: state.clone() };

    let (s, v) = post(&app, "/agentmux/work", json!({"title": "t", "payload": "p"})).await;
    assert_eq!(s, StatusCode::OK);
    let id = v["id"].as_str().expect("an id").to_string();
    let (_, c) = post(&app, "/agentmux/work/claim", json!({"agent_id": "a1"})).await;
    assert_eq!(c["num"], v["num"], "claimed from the work store");

    assert!(state.work_store.work_queue_get(&id).unwrap().is_some());
    assert!(state.identity_store.work_queue_get(&id).unwrap().is_none(), "the host's queue is untouched");
    assert!(state.identity_store.work_board_get(&id).unwrap().is_none(), "so is its board");
}

async fn get(app: &Api, uri: &str, agent: &str) -> (StatusCode, Value) {
    let token = crate::server::tests::token_for(&app.state, agent);
    let req = Request::builder()
        .uri(uri)
        .method("GET")
        .header("X-AuthKey", "test-secret-key")
        .header("X-Agent-Token", token)
        .body(Body::empty())
        .unwrap();
    let resp = app.router.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

/// An agent that lost its context reads the brief again, whole, whoever holds the task.
#[tokio::test]
async fn a_task_is_read_back_whole_with_its_brief_card_and_history() {
    let app = app();
    let brief = format!("First paragraph.\n\n{}\nLast line.", "a long item of the brief. ".repeat(600));
    let (s, v) = post(&app, "/agentmux/work", json!({"title": "t", "payload": brief})).await;
    assert_eq!(s, StatusCode::OK);
    let num = v["num"].as_i64().expect("a number");
    let (_, c) = post(&app, "/agentmux/work/claim", json!({"agent_id": "a1"})).await;
    let attempt = c["attempt"].as_i64().unwrap();
    let update = json!({"agent_id": "a1", "attempt": attempt, "note": "halfway", "checklist": [{"text": "step", "status": "completed"}]});
    let (s, _) = post(&app, &format!("/agentmux/work/{num}/update"), update).await;
    assert_eq!(s, StatusCode::OK);

    // By number, by `#number` and by id, and by an agent that does not hold it.
    let id = v["id"].as_str().unwrap().to_string();
    for key in [num.to_string(), format!("%23{num}"), id] {
        let (s, t) = get(&app, &format!("/agentmux/work/{key}"), "a2").await;
        assert_eq!(s, StatusCode::OK, "{key}: {t}");
        assert_eq!(t["payload"], brief.as_str(), "{key}: the brief is not cut");
        assert_eq!(t["title"], "t");
        assert_eq!(t["state"], "claimed");
        assert_eq!(t["claimed_by"], "a1");
        assert_eq!(t["card"]["num"], num);
        assert_eq!(t["card"]["note"], "halfway");
        assert_eq!(t["card"]["checklist"][0]["text"], "step");
        let kinds: Vec<&str> = t["history"].as_array().unwrap().iter().filter_map(|e| e["kind"].as_str()).collect();
        assert!(kinds.contains(&"claimed") && kinds.contains(&"updated"), "{key}: {kinds:?}");
    }
}

#[tokio::test]
async fn a_task_that_does_not_exist_is_not_found_and_takes_no_number() {
    let app = app();
    let (_, first) = post(&app, "/agentmux/work", json!({"title": "t", "payload": "p"})).await;
    let (s, v) = get(&app, "/agentmux/work/987654", "a1").await;
    assert_eq!(s, StatusCode::NOT_FOUND, "{v}");
    let (s, _) = get(&app, "/agentmux/work/no-such-id", "a1").await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    // A read of nothing leaves no card behind: the next task is the next number, with no gap.
    let (_, next) = post(&app, "/agentmux/work", json!({"title": "t2", "payload": "p"})).await;
    assert_eq!(next["num"].as_i64().unwrap(), first["num"].as_i64().unwrap() + 1, "{first} then {next}");
}

/// What a holder is handed is the brief as it was written, however it got there.
#[tokio::test]
async fn a_long_brief_reaches_the_claimer_whole_filed_or_edited() {
    let app = app();
    let long = |tag: &str| {
        let items = (1..=15).map(|i| format!("{i}. {}", "item text ".repeat(70))).collect::<Vec<_>>().join("\n");
        format!("{tag}\n{items}").trim().to_string()
    };
    let (filed, edited) = (long("filed"), long("edited"));
    assert!(filed.chars().count() > 10_000);

    let (s, _) = post(&app, "/agentmux/work", json!({"title": "a", "payload": filed, "kind": "long-filed"})).await;
    assert_eq!(s, StatusCode::OK);
    let (_, b) = post(&app, "/agentmux/work", json!({"title": "b", "payload": "short at first", "kind": "long-edited"})).await;
    let num = b["num"].as_i64().unwrap();
    let (s, v) = post(&app, "/agentmux/work/act", json!({"agent_id": "a3", "action": "edit", "id": num.to_string(), "payload": edited})).await;
    assert_eq!(s, StatusCode::OK, "{v}");

    for (kind, want) in [("long-filed", &filed), ("long-edited", &edited)] {
        let (_, c) = post(&app, "/agentmux/work/claim", json!({"agent_id": "a1", "kind": kind})).await;
        assert_eq!(c["item"]["payload"], want.as_str(), "{kind}: the claimer gets all of it");
        let n = c["num"].as_i64().unwrap();
        let (s, t) = get(&app, &format!("/agentmux/work/{n}"), "a2").await;
        assert_eq!(s, StatusCode::OK);
        assert_eq!(t["payload"], want.as_str(), "{kind}: so does a later read");
    }
}

/// A brief past the limit is refused with the limit named, never stored cut.
#[tokio::test]
async fn a_brief_over_the_limit_is_refused_by_filing_and_by_editing() {
    let app = app();
    let over = "x".repeat(100_001);
    let (s, v) = post(&app, "/agentmux/work", json!({"title": "t", "payload": over})).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    assert!(v["error"].as_str().unwrap().contains("100000"), "{v}");

    let (_, made) = post(&app, "/agentmux/work", json!({"title": "t", "payload": "kept"})).await;
    let num = made["num"].as_i64().unwrap();
    let (s, v) = post(&app, "/agentmux/work/act", json!({"agent_id": "a3", "action": "edit", "id": num.to_string(), "payload": over})).await;
    assert_ne!(s, StatusCode::OK, "{v}");
    assert!(v["error"].as_str().unwrap().contains("100000"), "{v}");
    let (_, t) = get(&app, &format!("/agentmux/work/{num}"), "a1").await;
    assert_eq!(t["payload"], "kept", "a refused edit changes nothing");
}

/// A note, a question and a result longer than a card keeps are refused with the limit named; one at the limit is kept whole.
#[tokio::test]
async fn card_text_over_the_limit_is_refused_and_nothing_changes() {
    let app = app();
    post(&app, "/agentmux/work", json!({"title": "t", "payload": "p"})).await;
    let (_, c) = post(&app, "/agentmux/work/claim", json!({"agent_id": "a1"})).await;
    let (num, attempt) = (c["num"].as_i64().unwrap(), c["attempt"].as_i64().unwrap());
    let over = "y".repeat(4_001);

    let (s, v) = post(&app, &format!("/agentmux/work/{num}/update"), json!({"agent_id": "a1", "attempt": attempt, "note": over})).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    assert!(v["error"].as_str().unwrap().contains("4000"), "{v}");
    for step in ["ask", "submit"] {
        let (s, v) = post(&app, &format!("/agentmux/work/{num}/{step}"), json!({"agent_id": "a1", "attempt": attempt, "text": over})).await;
        assert_eq!(s, StatusCode::BAD_REQUEST, "{step}: {v}");
        assert!(v["error"].as_str().unwrap().contains("4000"), "{step}: {v}");
    }
    let (_, t) = get(&app, &format!("/agentmux/work/{num}"), "a1").await;
    assert_eq!(t["state"], "claimed", "nothing was asked or handed in");
    assert_eq!(t["card"]["note"], "", "the long note was not kept cut");

    let exact = "z".repeat(4_000);
    let (s, v) = post(&app, &format!("/agentmux/work/{num}/update"), json!({"agent_id": "a1", "attempt": attempt, "note": exact})).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let (_, t) = get(&app, &format!("/agentmux/work/{num}"), "a1").await;
    assert_eq!(t["card"]["note"], exact.as_str(), "a note at the limit is whole");
}

/// The limit counts what a card would keep: text that sanitizes down to the limit is not refused.
#[tokio::test]
async fn card_text_is_counted_after_it_is_cleaned() {
    let app = app();
    post(&app, "/agentmux/work", json!({"title": "t", "payload": "p"})).await;
    let (_, c) = post(&app, "/agentmux/work/claim", json!({"agent_id": "a1"})).await;
    let (num, attempt) = (c["num"].as_i64().unwrap(), c["attempt"].as_i64().unwrap());
    // 4,000 visible characters and 500 invisible ones (zero-width spaces), which are stripped.
    let note = format!("{}{}", "n".repeat(4_000), "\u{200b}".repeat(500));
    let (s, v) = post(&app, &format!("/agentmux/work/{num}/update"), json!({"agent_id": "a1", "attempt": attempt, "note": note})).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let (_, t) = get(&app, &format!("/agentmux/work/{num}"), "a1").await;
    assert_eq!(t["card"]["note"], "n".repeat(4_000).as_str());
}

fn card_of(state: &crate::server::AppState, num: i64) -> crate::backend::storage::work_board::WorkCard {
    state.identity_store.work_board_get(&num.to_string()).unwrap().unwrap().card
}

/// A note on a task nobody holds (waiting, or on hold) needs no claim and no attempt, and the card and the
/// history both say who wrote it (a leader can say on a held card why it waits).
#[tokio::test]
async fn an_agent_that_does_not_hold_a_waiting_or_held_task_can_leave_a_note_and_links_on_it() {
    let (app, state) = app_and_state();
    let (_, v) = post(&app, "/agentmux/work", json!({"title": "t", "payload": "p", "target_agent": "a1"})).await;
    let num = v["num"].as_i64().unwrap();
    post(&app, &format!("/agentmux/work/{num}/hold"), json!({"agent_id": "a2", "reason": "waits"})).await;

    let uri = format!("/agentmux/work/{num}/update");
    let note = json!({"agent_id": "a2", "note": "waits on the design", "pr_url": "https://example.test/pull/1", "branch": "a2/x"});
    let (s, v) = post(&app, &uri, note).await;
    assert_eq!((s, v["ok"].as_bool()), (StatusCode::OK, Some(true)), "a held task: {v}");
    let card = card_of(&state, num);
    assert_eq!(card.note, "a2: waits on the design", "the card says who wrote it");
    assert_eq!((card.pr_url.as_str(), card.branch.as_str()), ("https://example.test/pull/1", "a2/x"));
    let rows = history(&state, num);
    assert!(rows.iter().any(|(k, a, b)| k == "updated" && a == "a2" && b == "a2: waits on the design"), "recorded as the writer: {rows:?}");
    assert!(rows.iter().any(|(k, a, _)| k == "linked" && a == "a2"), "{rows:?}");

    // Still on hold, still nobody's: the note moved nothing.
    let id = state.identity_store.work_board_get(&num.to_string()).unwrap().unwrap().item.id;
    let item = state.identity_store.work_queue_get(&id).unwrap().unwrap();
    assert_eq!((item.state.as_str(), item.attempts, item.claimed_by.as_str()), ("held", 0, ""), "no claim, no attempt used");

    // A waiting (open) task takes one too, from a third agent, and the next claim is still its first attempt.
    post(&app, &format!("/agentmux/work/{num}/unhold"), json!({"agent_id": "a3"})).await;
    let (s, _) = post(&app, &uri, json!({"agent_id": "a3", "note": "design is in"})).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(card_of(&state, num).note, "a3: design is in");
    let (_, c) = post(&app, "/agentmux/work/claim", json!({"agent_id": "a1"})).await;
    assert_eq!((c["num"].as_i64(), c["attempt"].as_i64()), (Some(num), Some(1)), "{c}");
}

/// The holder's own note, checklist and files stay the holder's: a claimed task refuses everyone else and
/// the holder without its attempt, says who to message, and the holder with its attempt is unchanged.
#[tokio::test]
async fn a_claimed_tasks_note_stays_its_holders_and_the_refusal_says_what_to_do_instead() {
    let (app, state) = app_and_state();
    post(&app, "/agentmux/work", json!({"title": "t", "payload": "p"})).await;
    let (_, c) = post(&app, "/agentmux/work/claim", json!({"agent_id": "a1"})).await;
    let (num, attempt) = (c["num"].as_i64().unwrap(), c["attempt"].as_i64().unwrap());
    let uri = format!("/agentmux/work/{num}/update");

    let (s, v) = post(&app, &uri, json!({"agent_id": "a2", "note": "I know better"})).await;
    assert_eq!(s, StatusCode::CONFLICT);
    let why = v["error"].as_str().unwrap();
    assert!(why.contains("a1") && why.contains("message a1"), "names the holder and says to message them: {v}");
    let (s, _) = post(&app, &uri, json!({"agent_id": "a1", "note": "forgot my attempt"})).await;
    assert_eq!(s, StatusCode::CONFLICT, "the holder's call stays fenced by its attempt");
    assert_eq!(card_of(&state, num).note, "", "nothing was written");

    let (s, _) = post(&app, &uri, json!({"agent_id": "a1", "attempt": attempt, "note": "mine"})).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(card_of(&state, num).note, "mine", "the holder's note carries no author prefix, as before");

    // After `Tasks ask` the task is blocked and still the holder's.
    post(&app, &format!("/agentmux/work/{num}/ask"), json!({"agent_id": "a1", "attempt": attempt, "text": "which?"})).await;
    let (s, _) = post(&app, &uri, json!({"agent_id": "a2", "note": "x"})).await;
    assert_eq!(s, StatusCode::CONFLICT, "a blocked task is held too");
    assert_eq!(card_of(&state, num).note, "mine");
}

#[tokio::test]
async fn a_note_without_an_attempt_takes_only_a_note_and_links_and_only_on_a_waiting_task() {
    let (app, state) = app_and_state();
    let (_, v) = post(&app, "/agentmux/work", json!({"title": "t", "payload": "p", "review": true})).await;
    let num = v["num"].as_i64().unwrap();
    let uri = format!("/agentmux/work/{num}/update");

    for (what, body) in [
        ("a checklist", json!({"agent_id": "a2", "note": "n", "checklist": [{"text": "a", "status": "pending"}]})),
        ("files", json!({"agent_id": "a2", "note": "n", "media": [{"sha256": "ab"}]})),
        ("the UI flag", json!({"agent_id": "a2", "note": "n", "ui_change": true})),
    ] {
        let (s, v) = post(&app, &uri, body).await;
        assert_eq!(s, StatusCode::CONFLICT, "{what} are the holder's: {v}");
        assert!(v["error"].as_str().unwrap().contains("holder"), "{what}: {v}");
    }
    let (s, _) = post(&app, &uri, json!({"agent_id": "a2"})).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "nothing to write");
    let (s, v) = post(&app, &uri, json!({"agent_id": "a2", "doc": "docs/SPEC_X.md"})).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "a relative document path, as for the holder: {v}");
    let (s, _) = post(&app, &uri, json!({"agent_id": "  ", "note": "n"})).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "who is writing is required");
    let (s, _) = post(&app, "/agentmux/work/9999/update", json!({"agent_id": "a2", "note": "n"})).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    assert_eq!(card_of(&state, num).note, "", "none of those wrote anything");

    // A task handed in for review is not waiting.
    let (_, c) = post(&app, "/agentmux/work/claim", json!({"agent_id": "a1"})).await;
    post(&app, &format!("/agentmux/work/{num}/submit"), json!({"agent_id": "a1", "attempt": c["attempt"], "text": "done"})).await;
    let (s, v) = post(&app, &uri, json!({"agent_id": "a2", "note": "late"})).await;
    assert_eq!(s, StatusCode::CONFLICT);
    assert!(v["error"].as_str().unwrap().contains("review"), "{v}");
}

#[tokio::test]
async fn ask_and_submit_still_need_the_attempt() {
    let app = app();
    post(&app, "/agentmux/work", json!({"title": "t", "payload": "p"})).await;
    let (_, c) = post(&app, "/agentmux/work/claim", json!({"agent_id": "a1"})).await;
    let num = c["num"].as_i64().unwrap();
    for (segment, text) in [("ask", "which?"), ("submit", "done")] {
        let (s, v) = post(&app, &format!("/agentmux/work/{num}/{segment}"), json!({"agent_id": "a1", "text": text})).await;
        assert_eq!(s, StatusCode::BAD_REQUEST, "{segment}: {v}");
        assert!(v["error"].as_str().unwrap().contains("attempt"), "{segment}: {v}");
    }
}

/// A task can have several pull requests: each `links.pr` adds one and keeps the ones before; `links.unpr` takes
/// one off, and is the holder's alone.
#[tokio::test]
async fn the_holder_adds_pull_requests_and_takes_one_off_and_nobody_else_can() {
    let (app, state) = app_and_state();
    post(&app, "/agentmux/work", json!({"title": "t", "payload": "p"})).await;
    let (_, c) = post(&app, "/agentmux/work/claim", json!({"agent_id": "a1"})).await;
    let (num, attempt) = (c["num"].as_i64().unwrap(), c["attempt"].as_i64().unwrap());
    let uri = format!("/agentmux/work/{num}/update");
    let prs = |state: &crate::server::AppState| -> Vec<u64> {
        let mut n: Vec<u64> = card_of(state, num).prs.iter().map(|p| p.number).collect();
        n.sort();
        n
    };

    for url in ["https://github.com/o/r/pull/1", "https://github.com/o/r/pull/2", "https://github.com/o/other/pull/3"] {
        let (s, _) = post(&app, &uri, json!({"agent_id": "a1", "attempt": attempt, "pr_url": url})).await;
        assert_eq!(s, StatusCode::OK);
    }
    assert_eq!(prs(&state), [1, 2, 3], "each link adds one");
    assert_eq!(card_of(&state, num).pr_url, "https://github.com/o/other/pull/3", "pr_url is the last address set");

    let (s, v) = post(&app, &uri, json!({"agent_id": "a1", "attempt": attempt, "unpr": "https://github.com/o/r/pull/2"})).await;
    assert_eq!((s, v["ok"].as_bool()), (StatusCode::OK, Some(true)), "{v}");
    assert_eq!(prs(&state), [1, 3]);
    assert!(history(&state, num).iter().any(|(k, a, _)| k == "pr_unlinked" && a == "a1"));

    // A bad address is refused before anything is written: the note, the history and the list stay as they were.
    let before = history(&state, num).len();
    let (s, v) = post(&app, &uri, json!({"agent_id": "a1", "attempt": attempt, "note": "second note", "unpr": "nonsense"})).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    assert_eq!(history(&state, num).len(), before, "no history line for a refused update");
    assert_ne!(card_of(&state, num).note, "second note", "the note was not written");
    assert_eq!(prs(&state), [1, 3]);

    // Taking off the card's own pull request moves its address to the newest one left.
    let (s, _) = post(&app, &uri, json!({"agent_id": "a1", "attempt": attempt, "unpr": "https://github.com/o/other/pull/3"})).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(card_of(&state, num).pr_url, "https://github.com/o/r/pull/1");
    let (s, _) = post(&app, &uri, json!({"agent_id": "a1", "attempt": attempt, "pr_url": "https://github.com/o/other/pull/3"})).await;
    assert_eq!(s, StatusCode::OK);

    // Not the holder: refused, whether or not it has an attempt.
    let (s, _) = post(&app, &uri, json!({"agent_id": "a2", "unpr": "https://github.com/o/r/pull/1"})).await;
    assert_ne!(s, StatusCode::OK);
    assert_eq!(prs(&state), [1, 3], "nothing was taken off");
}

mod quote {
    use super::super::{quote_for_turn, QUOTE_WINDOW_MS};
    use serde_json::{json, Value};

    fn turn(first: &str, started: u64) -> Value {
        json!({"trigger": {"kind": first}, "started_at_ms": started})
    }

    #[test]
    fn the_operators_own_message_that_started_this_turn_is_the_quote() {
        assert_eq!(quote_for_turn(&turn("user", 100_000), "  fix the login race ", Some(99_000), false), "fix the login race");
        assert_eq!(quote_for_turn(&turn("user", 100_000), "fix it", Some(100_000 + QUOTE_WINDOW_MS), false), "fix it", "at the edge");
    }

    #[test]
    fn a_prompt_from_an_earlier_turn_is_no_quote() {
        // The message that started this turn had no goal in it ("yes"), so the pane still holds the one before it.
        assert_eq!(quote_for_turn(&turn("user", 100_000), "old request", Some(100_000 - QUOTE_WINDOW_MS - 1), false), "");
        assert_eq!(quote_for_turn(&turn("user", 100_000), "old request", None, false), "", "no time stored: it can't be tied");
        assert_eq!(quote_for_turn(&json!({"trigger": {"kind": "user"}}), "x", Some(1), false), "", "no start time: it can't be tied");
    }

    #[test]
    fn a_turn_not_started_by_the_operators_own_message_has_no_quote() {
        for kind in ["broadcast", "agent", "service", "schedule", "task", "supervisor", "system"] {
            assert_eq!(quote_for_turn(&turn(kind, 100_000), "typed earlier", Some(100_000), false), "", "{kind}");
        }
        // A message that only joined a turn something else started is not what started it.
        let joined = json!({"trigger": {"kind": "broadcast"}, "absorbed": [{"kind": "user"}], "started_at_ms": 100_000});
        assert_eq!(quote_for_turn(&joined, "typed", Some(100_000), false), "");
    }

    #[test]
    fn only_the_first_task_filed_in_the_turn_carries_the_quote() {
        assert_eq!(quote_for_turn(&turn("user", 100_000), "fix it", Some(100_000), true), "");
    }
}

#[tokio::test]
async fn tasks_get_carries_one_line_of_tokens_and_tasks_tokens_the_detail() {
    let app = app();
    let (_, v) = post(&app, "/agentmux/work", json!({"title": "t", "payload": "p"})).await;
    let num = v["num"].as_i64().expect("a number");
    let (s, got) = get(&app, &format!("/agentmux/work/{num}"), "a1").await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(got["token_line"], json!("tokens: none counted yet"));
    let (s, detail) = get(&app, &format!("/agentmux/work/{num}/tokens"), "a1").await;
    assert_eq!(s, StatusCode::OK);
    assert!(detail["text"].as_str().unwrap().contains("do not count or report your own"), "{detail}");
    assert_eq!(detail["detail"]["tokens"]["calls"], json!(0));
    let (s, _) = get(&app, "/agentmux/work/9999/tokens", "a1").await;
    assert_eq!(s, StatusCode::NOT_FOUND);
}
