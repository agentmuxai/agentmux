// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use super::super::act;
use super::*;
use crate::drone::checkpoint::GraphRef;
use crate::drone::executor::run_drone;
use crate::drone::recorder::{MemorySink, Persist};
use crate::drone::types::{DroneDefinition, DroneGraph, FlowEdge, FlowNode, NodePosition, RunStatus};
use crate::drone::versions::{DroneVersionStore, Pin};
use crate::server::drone_handlers::{start_agent_drone_run, upsert_drone};
use crate::backend::rpc_types::RpcContext;
use crate::server::drone_approval_handlers::{answer_approval, AnswerDroneApprovalReq};
use crate::server::drone_resume::resume_runs;

fn node(id: &str, data: Value) -> FlowNode {
    FlowNode { id: id.to_string(), position: NodePosition::default(), data, node_type: None }
}

fn edge(id: &str, source: &str, target: &str) -> FlowEdge {
    FlowEdge { id: id.to_string(), source: source.to_string(), target: target.to_string(), source_handle: None, target_handle: None }
}

fn saved(state: &AppState, name: &str, graph: DroneGraph) -> DroneDefinition {
    let def: DroneDefinition = serde_json::from_value(json!({ "id": "", "name": name, "created_at": 0, "updated_at": 0 })).unwrap();
    upsert_drone(state, DroneDefinition { graph, ..def }).unwrap()
}

/// A drone with nothing outside: it can be replayed.
fn inside(state: &AppState, name: &str) -> DroneDefinition {
    saved(
        state,
        name,
        DroneGraph {
            nodes: vec![
                node("start", json!({ "kind": "variables", "entries": [{ "name": "n", "value": "x" }] })),
                node("done", json!({ "kind": "response", "template": "{{var.n}}!" })),
            ],
            edges: vec![edge("e1", "start", "done")],
        },
    )
}

/// A run of `drone` as a crash after `kept` checkpoints would leave it: its row `running`, its checkpoints in the store.
async fn crashed_after(state: &AppState, drone: &DroneDefinition, kept: usize) -> String {
    let version = state.id_store.version_resolve(&drone.id, Pin::Latest).unwrap().unwrap();
    let sink = Arc::new(MemorySink::default());
    let persist = Persist { sink: sink.clone(), graph: GraphRef { version: version.version, hash: version.hash } };
    let mut handle = run_drone(drone.id.clone(), drone.graph.clone(), Value::Null, (None, Some(persist))).await.unwrap();
    while handle.events.recv().await.is_some() {}
    for row in &sink.rows_of(&handle.run_id)[..kept] {
        state.mstore.drone_checkpoint_put(&handle.run_id, row.step, &row.kind, &row.body, 1).unwrap();
    }
    let row = crate::drone::types::DroneRun {
        id: handle.run_id.clone(),
        drone_id: drone.id.clone(),
        status: RunStatus::Running.as_str().to_string(),
        started_at: 5,
        ended_at: 0,
        block_states: HashMap::new(),
        output: String::new(),
        error: String::new(),
    };
    state.mstore.drone_run_insert(&row).unwrap();
    handle.run_id
}

/// A run stopped on `call`, a POST, that AgentMux was running when it stopped: it waits for an answer.
async fn needing_attention(state: &AppState, name: &str) -> (DroneDefinition, String) {
    let graph = DroneGraph {
        nodes: vec![
            node("first", json!({ "kind": "variables", "entries": [{ "name": "a", "value": "1" }] })),
            node("call", json!({ "kind": "api", "method": "POST", "url": "ftp://nowhere.invalid/x" })),
        ],
        edges: vec![edge("e1", "first", "call")],
    };
    let drone = saved(state, name, graph);
    let run_id = crashed_after(state, &drone, 3).await;
    assert_eq!(resume_runs(state, None).await, HashSet::from([run_id.clone()]));
    status_of(state, &drone, &run_id, "needs_attention").await;
    (drone, run_id)
}

async fn status_of(state: &AppState, drone: &DroneDefinition, run_id: &str, status: &str) -> crate::drone::types::DroneRun {
    for _ in 0..200 {
        let row = state.mstore.drone_runs_for(&drone.id, 10).unwrap().into_iter().find(|r| r.id == run_id).unwrap();
        if row.status == status {
            return row;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("the run never had the status {status}");
}

async fn call(state: &AppState, action: &str, body: Value) -> Result<Value, String> {
    act(state, ("agent-uid-1", "opaz"), action, &body).await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_step_that_needs_attention_is_skipped_with_an_output_and_the_answer_says_which_step() {
    let state = crate::server::tests::test_state();
    let (drone, run_id) = needing_attention(&state, "Skips").await;

    let err = call(&state, "skip", json!({ "run_id": run_id })).await.unwrap_err();
    assert!(err.starts_with("INVALID_ARG") && err.contains("`output`"), "{err}");
    let said = call(&state, "skip", json!({ "run_id": run_id, "output": { "value": "given" } })).await.unwrap();
    assert_eq!((said["skipped"][0]["node"].as_str(), said["skipped"][0]["kind"].as_str(), said["recorded_as"].as_str()), (Some("call"), Some("api"), Some("agent:opaz")), "{said:#}");
    let row = status_of(&state, &drone, &run_id, "done").await;
    assert_eq!(row.block_states["call"].output, Some(json!({ "value": "given" })));

    let err = call(&state, "rerun_step", json!({ "run_id": run_id })).await.unwrap_err();
    assert!(err.starts_with("CONFLICT") && err.contains("not waiting for an answer"), "answered once: {err}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_step_run_again_says_what_it_repeats() {
    let state = crate::server::tests::test_state();
    let (drone, run_id) = needing_attention(&state, "Reruns").await;
    let said = call(&state, "rerun_step", json!({ "run_id": run_id })).await.unwrap();
    assert_eq!(said["runs_again"][0]["node"], "call");
    assert!(said["runs_again"][0]["effect"].is_string(), "it names the effect: {said:#}");
    let row = status_of(&state, &drone, &run_id, "failed").await;
    assert!(row.error.contains("block call failed"), "it was run: {}", row.error);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_run_is_cancelled_as_the_agent_and_one_that_is_over_is_not() {
    let state = crate::server::tests::test_state();
    let (drone, run_id) = needing_attention(&state, "Cancels").await;
    let said = call(&state, "cancel", json!({ "run_id": run_id, "reason": "the endpoint is retired" })).await.unwrap();
    assert_eq!((said["cancelled"].clone(), said["recorded_as"].as_str()), (json!(true), Some("agent:opaz")));
    let row = status_of(&state, &drone, &run_id, "cancelled").await;
    assert!(row.error.contains("cancelled by agent:opaz: the endpoint is retired"), "{}", row.error);

    let err = call(&state, "cancel", json!({ "run_id": run_id })).await.unwrap_err();
    assert!(err.starts_with("CONFLICT") && err.contains("not going"), "{err}");
    assert!(call(&state, "cancel", json!({})).await.unwrap_err().starts_with("INVALID_ARG"));
    assert!(call(&state, "cancel", json!({ "run_id": "no-such-run" })).await.unwrap_err().starts_with("NOT_FOUND"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_run_that_does_not_wait_for_an_answer_cannot_be_skipped() {
    let state = crate::server::tests::test_state();
    let drone = inside(&state, "Plain");
    let run_id = crashed_after(&state, &drone, 3).await;
    let err = call(&state, "skip", json!({ "run_id": run_id, "output": 1 })).await.unwrap_err();
    assert!(err.starts_with("CONFLICT") && err.contains("not waiting for an answer"), "{err}");
    let err = call(&state, "resume", json!({ "run_id": run_id })).await.unwrap_err();
    assert!(err.starts_with("CONFLICT") && err.contains("waits on no event"), "{err}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_wait_for_an_event_is_ended_with_the_key_the_run_holds() {
    let state = crate::server::tests::test_state();
    let graph = DroneGraph {
        nodes: vec![
            node("hold", json!({ "kind": "wait", "on": "go" })),
            node("done", json!({ "kind": "response", "template": "released" })),
        ],
        edges: vec![edge("e1", "hold", "done")],
    };
    let drone = saved(&state, "Waits for go", graph);
    let run_id = start_agent_drone_run(&state, &drone, Value::Null, "agent-uid-1").await.unwrap();
    let mut seen = false;
    for _ in 0..200 {
        if newest(&state, &run_id).is_some_and(|c| !c.resume_on.is_empty()) {
            seen = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(seen, "the run holds a key for its wait");
    let shown = call(&state, "run", json!({ "run_id": run_id })).await.unwrap();
    assert!(shown["checkpoint"]["waiting"][0]["resume_key"].is_string(), "a Wait's key is shown: {shown:#}");

    let err = call(&state, "resume", json!({ "run_id": run_id, "key": "not-this-runs-key" })).await.unwrap_err();
    assert!(err.starts_with("CONFLICT") && err.contains("that you named"), "a key that is not the run's: {err}");
    let said = call(&state, "resume", json!({ "run_id": run_id, "payload": { "ok": true } })).await.unwrap();
    assert_eq!((said["resumed"].as_str(), said["recorded_as"].as_str()), (Some("hold"), Some("agent:opaz")), "{said:#}");
    status_of(&state, &drone, &run_id, "done").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_approval_is_answered_by_the_person_and_not_by_an_agents_resume_or_its_key() {
    let state = crate::server::tests::test_state();
    let graph = DroneGraph {
        nodes: vec![
            node("ask", json!({ "kind": "approval", "title": "Send it" })),
            node("done", json!({ "kind": "response", "template": "sent" })),
        ],
        edges: vec![edge("e1", "ask", "done")],
    };
    let drone = saved(&state, "Asks first", graph);
    let run_id = start_agent_drone_run(&state, &drone, Value::Null, "agent-uid-1").await.unwrap();
    let mut key = None;
    for _ in 0..200 {
        key = newest(&state, &run_id).and_then(|c| c.resume_on.get("ask").cloned());
        if key.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let key = key.expect("the run waits at its Approval");

    let yes = json!({ "approve": true, "by": "operator" });
    for body in [
        json!({ "run_id": run_id, "payload": yes }),
        json!({ "run_id": run_id, "node": "ask", "payload": yes }),
        json!({ "run_id": run_id, "key": key, "payload": yes }),
    ] {
        let err = call(&state, "resume", body).await.unwrap_err();
        assert!(err.starts_with("FORBIDDEN") && err.contains("only the person answers"), "{err}");
    }
    // What `resumedronewait` does with the key.
    let err = resume_drone_wait_as(ResumeWaitReq { key, payload: Some(yes) }, "agent:opaz").unwrap_err();
    assert!(err.contains("only the person answers it"), "{err}");

    let shown = call(&state, "run", json!({ "run_id": run_id })).await.unwrap();
    let waiting = &shown["checkpoint"]["waiting"][0];
    assert!(waiting.get("resume_key").is_none(), "no key for an Approval: {shown:#}");
    assert!(waiting["answered_by"].as_str().is_some_and(|w| w.starts_with("the person")), "{shown:#}");

    // The run still waits, and the person's answer is what ends it.
    let ask = AnswerDroneApprovalReq { run_id: run_id.clone(), block_id: "ask".to_string(), approve: true };
    answer_approval(&RpcContext::operator_for_tests(), ask).unwrap();
    let row = status_of(&state, &drone, &run_id, "done").await;
    assert_eq!(row.block_states["ask"].output, Some(json!({ "approved": true, "by": "operator" })));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_replay_is_held_to_the_rule_of_fire_and_starts_a_run_recorded_as_the_agent() {
    let state = crate::server::tests::test_state();
    // A drone that writes outside AgentMux is a person's to replay.
    let (outside, outside_run) = needing_attention(&state, "Writes outside").await;
    let err = call(&state, "replay", json!({ "run_id": outside_run, "from_step": 0 })).await.unwrap_err();
    assert!(err.starts_with("FORBIDDEN") && err.contains("not let you start"), "{err}");
    state.id_store.access_set_owner(&outside.id, "opaz", 1).unwrap();
    assert!(call(&state, "replay", json!({ "run_id": outside_run, "from_step": 0, "do_it_for_real": true })).await.unwrap_err().starts_with("FORBIDDEN"));

    // A drone that is inside only, but not the agent's.
    let drone = inside(&state, "Replayed");
    let run_id = crashed_after(&state, &drone, 3).await;
    resume_runs(&state, None).await;
    status_of(&state, &drone, &run_id, "done").await;
    let err = call(&state, "replay", json!({ "run_id": run_id, "from_step": 1 })).await.unwrap_err();
    assert!(err.starts_with("FORBIDDEN") && err.contains("not let you start"), "{err}");

    state.id_store.access_set_owner(&drone.id, "opaz", 1).unwrap();
    let err = call(&state, "replay", json!({ "run_id": run_id })).await.unwrap_err();
    assert!(err.starts_with("INVALID_ARG") && err.contains("from_step"), "{err}");
    let said = call(&state, "replay", json!({ "run_id": run_id, "from_step": 1 })).await.unwrap();
    assert_eq!((said["forked_from"].as_str(), said["from_step"].as_i64(), said["real"].clone()), (Some(run_id.as_str()), Some(1), json!(false)), "{said:#}");
    assert_ne!(said["run_id"], json!(run_id));
    let new_id = said["run_id"].as_str().unwrap();
    status_of(&state, &drone, new_id, "done").await;
}

/// A replay runs the graph the run ran on: a drone edited clean since is not a way to replay what it did before.
#[tokio::test(flavor = "multi_thread")]
async fn a_replay_is_held_to_the_graph_the_run_ran_on_and_not_only_the_one_saved_now() {
    let state = crate::server::tests::test_state();
    let (drone, run_id) = needing_attention(&state, "Edited clean").await;
    call(&state, "cancel", json!({ "run_id": run_id })).await.unwrap();
    status_of(&state, &drone, &run_id, "cancelled").await;
    let clean = DroneGraph { nodes: vec![node("done", json!({ "kind": "response", "template": "ok" }))], edges: vec![] };
    upsert_drone(&state, DroneDefinition { graph: clean, ..drone.clone() }).unwrap();
    state.id_store.access_set_owner(&drone.id, "opaz", 1).unwrap();
    for real in [false, true] {
        let err = call(&state, "replay", json!({ "run_id": run_id, "from_step": 0, "do_it_for_real": real })).await.unwrap_err();
        assert!(err.starts_with("FORBIDDEN") && err.contains("not let you start"), "real={real}: {err}");
    }
}
