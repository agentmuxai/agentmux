// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::sensitive_requests::registry;
use crate::drone::storage::DroneStore;
use crate::server::drone_handlers::upsert_drone;

fn drone(state: &AppState, name: &str) -> DroneDefinition {
    let def: DroneDefinition = serde_json::from_value(json!({
        "id": "", "name": name, "created_at": 0, "updated_at": 0,
        "graph": { "nodes": [{ "id": "v", "position": { "x": 0, "y": 0 }, "data": { "kind": "variables" } }], "edges": [] },
    }))
    .unwrap();
    upsert_drone(state, def).unwrap()
}

/// File the request the way the Drone tool does, and read it back as the runner gets it.
async fn asked(state: &AppState, d: &DroneDefinition, input: Value) -> Request {
    // Each request is from its own agent: the tests run side by side and an agent may have only two waiting.
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let (uid, slug) = (format!("uid-asker-{n}"), format!("asker-{n}"));
    let answer = ask(state, (&uid, &slug), d, input, What::FireNotYours).await.unwrap();
    registry().get(answer["request_id"].as_str().unwrap()).expect("the request is open")
}

#[tokio::test]
async fn an_unvetoed_request_starts_the_run_as_the_agent_that_asked() {
    let state = crate::server::tests::test_state();
    let d = drone(&state, "Quiet one");
    let request = asked(&state, &d, json!({ "who": "world" })).await;
    run_after_countdown(state.clone(), request).await.unwrap();
    let runs = state.mstore.drone_runs_for(&d.id, 10).unwrap();
    assert_eq!(runs.len(), 1, "one run: {runs:?}");
}

#[tokio::test]
async fn a_drone_edited_while_the_request_waited_is_not_run() {
    let state = crate::server::tests::test_state();
    let d = drone(&state, "Edited");
    let request = asked(&state, &d, Value::Null).await;
    let mut edited = d.clone();
    edited.graph.nodes.push(serde_json::from_value(json!({ "id": "w", "position": { "x": 1, "y": 1 }, "data": { "kind": "variables" } })).unwrap());
    upsert_drone(&state, edited).unwrap();
    let err = run_after_countdown(state.clone(), request).await.unwrap_err();
    assert!(err.contains("edited while the request waited"), "{err}");
    assert!(state.mstore.drone_runs_for(&d.id, 10).unwrap().is_empty());
}

#[tokio::test]
async fn a_request_whose_payload_is_gone_runs_nothing() {
    let state = crate::server::tests::test_state();
    let d = drone(&state, "Gone");
    let request = asked(&state, &d, Value::Null).await;
    held().remove(&request.id);
    let err = run_after_countdown(state.clone(), request).await.unwrap_err();
    assert!(err.contains("payload for this request is gone"), "{err}");
    assert!(state.mstore.drone_runs_for(&d.id, 10).unwrap().is_empty());
}

#[tokio::test]
async fn a_deleted_drone_is_not_run() {
    let state = crate::server::tests::test_state();
    let d = drone(&state, "Deleted");
    let request = asked(&state, &d, Value::Null).await;
    state.id_store.drone_delete(&d.id).unwrap();
    let err = run_after_countdown(state.clone(), request).await.unwrap_err();
    assert!(err.contains("was deleted"), "{err}");
}

#[tokio::test]
async fn a_payload_is_let_go_when_its_request_ends_without_running() {
    let state = crate::server::tests::test_state();
    let d = drone(&state, "Withdrawn");
    let first = asked(&state, &d, json!({ "n": 1 })).await;
    assert!(held().contains_key(&first.id));
    registry().cancel(&first.id, &first.requester_uid, 1).unwrap();
    let second = asked(&state, &d, json!({ "n": 2 })).await;
    assert!(!held().contains_key(&first.id), "the withdrawn request's payload is gone");
    assert!(held().contains_key(&second.id));
}

#[tokio::test]
async fn a_long_drone_name_still_files_the_request() {
    let state = crate::server::tests::test_state();
    let d = drone(&state, &"long ".repeat(200));
    let request = asked(&state, &d, Value::Null).await;
    assert!(request.facts["drone"].chars().count() <= VALUE_MAX, "the fact fits what a request holds");
    assert!(request.facts["drone"].ends_with(&format!("({})", d.id)), "the id is never cut: {}", request.facts["drone"]);
    assert_eq!(fit("short"), "short");
}

#[test]
fn the_payload_is_told_by_size_and_digest_so_two_payloads_are_two_requests() {
    assert_eq!(payload_fact(&Value::Null), "none");
    // Same length and the same first four bytes of the digest: still two requests.
    assert_ne!(payload_fact(&json!({ "n": "089403" })), payload_fact(&json!({ "n": "111298" })));
    let one = payload_fact(&json!({ "a": 1 }));
    let two = payload_fact(&json!({ "a": 2 }));
    assert!(one.starts_with("7 bytes, sha256 ") && one != two, "{one} / {two}");
    // Two requests with the same facts are joined into one, so the whole digest tells payloads apart.
    assert_eq!(one.rsplit(' ').next().map(str::len), Some(64), "{one}");
}

#[test]
fn the_banner_names_three_outside_calls_writes_first_and_counts_the_rest() {
    let nodes: Vec<Value> = ["GET https://a.example/x", "POST https://b.example/y", "GET https://c.example/z", "GET https://d.example/q?k=1", "DELETE https://e.example/w"]
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let (m, u) = c.split_once(' ').unwrap();
            json!({ "id": format!("n{i}"), "position": { "x": 0, "y": 0 }, "data": { "kind": "api", "method": m, "url": u } })
        })
        .collect();
    let def: DroneDefinition = serde_json::from_value(json!({ "id": "d", "name": "n", "created_at": 0, "updated_at": 0, "graph": { "nodes": nodes, "edges": [] } })).unwrap();
    let said = outside_calls(&def);
    assert!(said.starts_with("; calls: POST https://b.example/y, DELETE https://e.example/w, GET "), "{said}");
    assert!(said.ends_with("+2 more"), "{said}");
}
