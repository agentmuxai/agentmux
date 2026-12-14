// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::drone::access::DroneAccessStore;
use crate::drone::storage::DroneStore;
use crate::drone::types::DroneDefinition;
use crate::server::drone_handlers::upsert_drone;
use crate::server::remote_ops::{lookup, Verification};
use crate::server::tests::test_state;

fn caller(slug: &str) -> RemoteCaller {
    RemoteCaller {
        agent_uid: "uid-peer".into(),
        slug: slug.into(),
        machine: "charlie".into(),
        instance_id: "inst".into(),
        install_trusted: true,
        verification: Verification::Lan,
        reason: String::new(),
    }
}

fn saved(state: &AppState, name: &str) -> DroneDefinition {
    let def: DroneDefinition = serde_json::from_value(json!({
        "id": "", "name": name, "created_at": 0, "updated_at": 0,
        "graph": { "nodes": [{ "id": "v", "position": { "x": 0, "y": 0 }, "data": { "kind": "variables" } }], "edges": [] },
    }))
    .unwrap();
    upsert_drone(state, def).unwrap()
}

#[test]
fn firing_a_drone_needs_a_certificate_backed_caller() {
    assert!(lookup("drone.fire").expect("registered").changes_state);
}

/// A peer's fire does not start the run: the drone's owner is asked, with the peer named as `slug@machine`, even for a
/// drone whose owner here has the same slug as the peer's agent.
#[tokio::test]
async fn a_peers_fire_asks_the_owner_even_when_a_local_agent_has_its_name() {
    let state = test_state();
    let d = saved(&state, "Nightly follow-up");
    state.id_store.access_set_owner(&d.id, "rop", 1).unwrap();
    let answer = fire(&state, &caller("rop"), json!({ "drone_id": d.id, "input": { "build": "green" } })).await.unwrap();
    assert_eq!(answer["asked"], true, "{answer}");
    assert!(answer.get("run_id").is_none(), "no run: {answer}");
    assert!(state.mstore.drone_runs_for(&d.id, 10).unwrap().is_empty(), "nothing started");
    let request = crate::backend::sensitive_requests::registry().get(answer["request_id"].as_str().unwrap()).expect("open");
    assert_eq!(request.op, "drone_fire");
    assert_eq!(request.requester_slug, "rop@charlie", "{request:?}");
    assert!(request.requester_uid.starts_with(crate::backend::sensitive_requests::REMOTE_OWNER_PREFIX), "{request:?}");
}

#[tokio::test]
async fn a_payload_that_is_not_an_object_or_a_missing_drone_is_refused_with_a_code() {
    let state = test_state();
    let d = saved(&state, "Quiet");
    let err = fire(&state, &caller("rop"), json!({ "drone_id": d.id, "input": "text" })).await.unwrap_err();
    assert_eq!(err.code, "invalid_arg", "{err:?}");
    let err = fire(&state, &caller("rop"), json!({ "drone_id": "nothing like it" })).await.unwrap_err();
    assert_eq!(err.code, "not_found", "{err:?}");
    let err = fire(&state, &caller("rop"), json!({})).await.unwrap_err();
    assert_eq!(err.code, "invalid_arg", "{err:?}");
}

#[tokio::test]
async fn a_runs_status_is_read_by_its_id_and_a_missing_one_is_refused() {
    assert!(!lookup("drone.run_status").expect("registered").changes_state);
    let state = test_state();
    let err = run_status(&state, &caller("rop"), json!({})).await.unwrap_err();
    assert_eq!(err.code, "invalid_arg", "{err:?}");
    let err = run_status(&state, &caller("rop"), json!({ "run_id": "no-such-run" })).await.unwrap_err();
    assert_eq!(err.code, "not_found", "{err:?}");
}
