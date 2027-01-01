// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Epics through the agent routes: who may make and change one, and that an agent which can't see all of an epic's
// boards learns nothing of it from any of them.

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use serde_json::{json, Value};
use tower::ServiceExt;

use crate::registry::{AgentSeat, DefinitionStore};
use crate::server::work_boards::{board_act, BoardsRequest};
use crate::server::AppState;

struct Api {
    router: axum::Router,
    state: AppState,
    _definitions: tempfile::TempDir,
}

const LEAD: &str = "epic-lead";
const OUT: &str = "epic-out";
const WORKER: &str = "epic-worker";
/// Holds a token and isn't running.
const IDLE: &str = "epic-idle";

/// All three run, as a real caller does; [`LEAD`] holds a leader's seat.
fn api() -> Api {
    let state = crate::server::tests::test_state();
    let dir = tempfile::tempdir().unwrap();
    state.mstore.set_def_registry(Arc::new(DefinitionStore::open(dir.path().join("definitions")).unwrap()));
    for name in [LEAD, OUT, WORKER] {
        crate::server::tests::token_for(&state, name);
        let (block, uid) = (format!("block-{name}"), format!("uid-{name}"));
        let _ = state.reactive_handler.register_agent_full(name, &block, None, 0, Some(name), Some(&uid), "test.epics");
    }
    let seat = AgentSeat { role: "leader".into(), ..AgentSeat::default() };
    state.mstore.agent_seat_set("uid-epic-lead", Some(&seat)).unwrap();
    Api { router: crate::server::build_router(state.clone()), state, _definitions: dir }
}

async fn send(api: &Api, agent: &str, method: &str, uri: &str, body: Value) -> (StatusCode, Value) {
    let req = Request::builder()
        .uri(uri)
        .method(method)
        .header("X-AuthKey", "test-secret-key")
        .header("X-Agent-Token", crate::server::tests::token_for(&api.state, agent))
        .header("Content-Type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let resp = api.router.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

/// A board only [`LEAD`] sees.
fn secret_board(api: &Api) {
    let secret = BoardsRequest {
        action: "create".into(),
        name: Some("Secret".into()),
        agents: Some(vec![LEAD.into()]),
        ..Default::default()
    };
    board_act(&api.state, None, "operator", secret).unwrap();
}

async fn file(api: &Api, agent: &str, extra: Value) -> (StatusCode, Value) {
    let mut body = json!({ "created_by": agent, "title": "t", "payload": "p" });
    body.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    send(api, agent, "POST", "/agentmux/work", body).await
}

async fn get(api: &Api, agent: &str, uri: &str) -> (StatusCode, Value) {
    send(api, agent, "GET", uri, Value::Null).await
}

async fn claim(api: &Api, agent: &str, num: i64) -> (StatusCode, Value) {
    send(api, agent, "POST", "/agentmux/work/claim", json!({ "agent_id": agent, "id": num.to_string() })).await
}

async fn edit(api: &Api, agent: &str, id: &str, mut fields: Value) -> (StatusCode, Value) {
    let body = fields.as_object_mut().unwrap();
    body.extend([("action".to_string(), json!("edit")), ("id".to_string(), json!(id)), ("agent_id".to_string(), json!(agent))]);
    send(api, agent, "POST", "/agentmux/work/act", fields).await
}

#[tokio::test]
async fn an_agent_that_cant_see_every_board_of_an_epic_learns_nothing_of_it() {
    let api = api();
    secret_board(&api);
    let (s, v) = file(&api, LEAD, json!({ "kind": "epic", "title": "Hidden goal" })).await;
    assert_eq!((s, v["epic"].as_str()), (StatusCode::OK, Some("E1")), "{v}");
    let (_, open) = file(&api, LEAD, json!({ "epic": "E1" })).await;
    let (s, hidden) = file(&api, LEAD, json!({ "epic": "E1", "board": "secret" })).await;
    assert_eq!(s, StatusCode::OK, "{hidden}");
    let num = open["num"].as_i64().unwrap();

    // Running or not: a token's agent is never read as the person.
    for agent in [OUT, IDLE] {
        let (s, listed) = get(&api, agent, "/agentmux/work?epic=all").await;
        assert_eq!((s, listed["epics"].clone()), (StatusCode::OK, json!([])), "{listed}");
        let (s, v) = get(&api, agent, "/agentmux/work/E1").await;
        assert_eq!((s, v["error"].as_str()), (StatusCode::NOT_FOUND, Some("no epic E1")), "{v}");
    }
    for uri in ["/agentmux/work/E1", "/agentmux/work?epic=E1"] {
        let (s, v) = get(&api, OUT, uri).await;
        assert_eq!((s, v["error"].as_str()), (StatusCode::NOT_FOUND, Some("no epic E1")), "{uri}: {v}");
    }
    // The task it can see carries no line, when read and when taken.
    let (s, task) = get(&api, OUT, &format!("/agentmux/work/{num}")).await;
    assert_eq!(s, StatusCode::OK, "{task}");
    assert!(!task.to_string().contains("Hidden goal"), "{task}");
    let (s, claimed) = claim(&api, OUT, num).await;
    assert_eq!(s, StatusCode::OK, "{claimed}");
    assert!(!claimed.to_string().contains("Hidden goal"), "{claimed}");
    // Holding that task, its follow-up joins nothing, and naming the epic answers as for one that isn't there.
    let (s, follow) = file(&api, OUT, json!({})).await;
    assert_eq!(s, StatusCode::OK, "{follow}");
    assert!(follow.get("epic").is_none() && follow.get("epic_error").is_none(), "{follow}");
    let (s, v) = file(&api, OUT, json!({ "epic": "E1" })).await;
    assert_eq!((s, v["error"].as_str()), (StatusCode::BAD_REQUEST, Some("no epic E1")), "{v}");
    let (s, v) = edit(&api, OUT, "E1", json!({ "title": "mine now" })).await;
    assert_eq!((s, v["error"].as_str()), (StatusCode::NOT_FOUND, Some("no epic E1")), "{v}");

    let (s, seen) = get(&api, LEAD, "/agentmux/work/E1").await;
    assert_eq!(s, StatusCode::OK, "{seen}");
    assert_eq!(seen["tasks"].as_array().map(Vec::len), Some(2), "the one refused filing added none: {seen}");
}

#[tokio::test]
async fn a_leader_makes_and_edits_and_another_agent_moves_only_its_own_task() {
    let api = api();
    let (s, v) = file(&api, WORKER, json!({ "kind": "epic" })).await;
    assert_eq!(s, StatusCode::FORBIDDEN, "{v}");
    let (s, v) = file(&api, LEAD, json!({ "kind": "epic", "title": "Goal" })).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let (_, theirs) = file(&api, LEAD, json!({ "epic": "E1" })).await;
    let (s, v) = edit(&api, WORKER, "E1", json!({ "title": "renamed" })).await;
    assert_eq!(s, StatusCode::FORBIDDEN, "{v}");

    let (_, loose) = file(&api, LEAD, json!({})).await;
    let (_, own) = file(&api, WORKER, json!({})).await;
    let id = |v: &Value| v["num"].as_i64().unwrap().to_string();
    for (task, to) in [(&theirs, "none"), (&loose, "E1")] {
        let (s, v) = edit(&api, WORKER, &id(task), json!({ "epic": to })).await;
        assert_eq!(s, StatusCode::FORBIDDEN, "{v}");
    }
    let (s, v) = edit(&api, WORKER, &id(&own), json!({ "epic": "E1" })).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let (_, seen) = get(&api, LEAD, "/agentmux/work/E1").await;
    assert_eq!((seen["name"].as_str(), seen["tasks"].as_array().map(Vec::len)), (Some("Goal"), Some(2)), "{seen}");

    // One the person made empty: a leader can fill it, another agent doesn't hear of it.
    super::person_create(&api.state, "From the Kanban", "", None, (String::new(), String::new())).unwrap();
    let (s, v) = get(&api, WORKER, "/agentmux/work/E2").await;
    assert_eq!(s, StatusCode::NOT_FOUND, "{v}");
    // The rest of that edit is refused: the answer says the epic was changed all the same.
    let (s, v) = edit(&api, LEAD, &id(&loose), json!({ "epic": "E2", "after": ["nope"] })).await;
    assert_eq!(s, StatusCode::CONFLICT, "{v}");
    assert!(v["error"].as_str().is_some_and(|e| e.contains("changed to E2")), "{v}");

    // A task on a board the owner can't see takes the epic from its owner: whoever puts it there is told.
    secret_board(&api);
    let (_, made) = file(&api, LEAD, json!({ "kind": "epic", "title": "Owned", "target_agent": OUT })).await;
    assert_eq!(made["epic"].as_str(), Some("E3"), "{made}");
    let (_, there) = file(&api, LEAD, json!({ "epic": "E3", "board": "secret" })).await;
    assert!(there["epic_note"].as_str().is_some_and(|n| n.contains("its owner can't see")), "{there}");
    let (s, v) = get(&api, OUT, "/agentmux/work/E3").await;
    assert_eq!(s, StatusCode::NOT_FOUND, "{v}");
}

#[tokio::test]
async fn a_task_you_may_not_move_answers_the_same_in_a_hidden_epic_and_in_none() {
    let api = api();
    secret_board(&api);
    file(&api, LEAD, json!({ "kind": "epic", "title": "Hidden goal" })).await;
    let (_, inside) = file(&api, LEAD, json!({ "epic": "E1" })).await;
    file(&api, LEAD, json!({ "epic": "E1", "board": "secret" })).await;
    let (_, loose) = file(&api, LEAD, json!({})).await;

    let id = |v: &Value| v["num"].as_i64().unwrap().to_string();
    let in_hidden = edit(&api, WORKER, &id(&inside), json!({ "epic": "none" })).await;
    let in_none = edit(&api, WORKER, &id(&loose), json!({ "epic": "none" })).await;
    assert_eq!(in_hidden.0, StatusCode::FORBIDDEN, "{}", in_hidden.1);
    assert_eq!(in_hidden, in_none);
    let (_, seen) = get(&api, LEAD, "/agentmux/work/E1").await;
    assert_eq!(seen["tasks"].as_array().map(Vec::len), Some(2), "{seen}");
}

#[tokio::test]
async fn an_epics_text_is_cleaned_and_limited_and_a_bad_edit_changes_nothing() {
    let api = api();
    let long = "x".repeat(4_001);
    for bad in [json!({ "title": "one\ntwo" }), json!({ "title": long }), json!({ "title": "\u{200b}" })] {
        let mut epic = json!({ "kind": "epic" });
        epic.as_object_mut().unwrap().extend(bad.as_object().unwrap().clone());
        let (s, v) = file(&api, LEAD, epic).await;
        assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    }
    assert!(super::person_create(&api.state, "one\ntwo", "", None, (String::new(), String::new())).is_err());

    let hidden = "Go\u{1b}[31mal\u{202e}";
    let (s, v) = file(&api, LEAD, json!({ "kind": "epic", "title": hidden, "payload": hidden, "done_when": [hidden] })).await;
    assert_eq!((s, v["name"].as_str()), (StatusCode::OK, Some("Goal")), "{v}");
    for bad in [
        json!({ "done_when": "ship it" }),
        json!({ "title": "one\ntwo", "payload": "new goal" }),
        json!({ "title": 7 }),
        json!({ "payload": "x".repeat(100_001) }),
    ] {
        let (s, v) = edit(&api, LEAD, "E1", bad).await;
        assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    }
    let (s, v) = edit(&api, LEAD, "E1", json!({ "payload": "Go\u{200b}on" })).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let (_, seen) = get(&api, LEAD, "/agentmux/work/E1").await;
    let kept = (seen["name"].as_str(), seen["goal"].as_str(), seen["done_when"].clone());
    assert_eq!(kept, (Some("Goal"), Some("Goon"), json!(["Goal"])), "{seen}");
}
