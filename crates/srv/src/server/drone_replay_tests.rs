// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use std::time::Duration;

use serde_json::{json, Value};

use super::*;
use crate::drone::types::{DroneDefinition, DroneGraph, FlowEdge, FlowNode, NodePosition};
use crate::backend::rpc_types::RpcContext;
use crate::server::drone_approval_handlers::{answer_approval, AnswerDroneApprovalReq};
use crate::server::drone_handlers::{start_drone_run, upsert_drone, RunDroneReq};

fn node(id: &str, data: Value) -> FlowNode {
    FlowNode { id: id.to_string(), position: NodePosition::default(), data, node_type: None }
}

fn edge(id: &str, source: &str, target: &str) -> FlowEdge {
    FlowEdge { id: id.to_string(), source: source.to_string(), target: target.to_string(), source_handle: None, target_handle: None }
}

/// start sets n; step appends an "x"; done answers: three blocks in a line.
fn line() -> DroneGraph {
    DroneGraph {
        nodes: vec![
            node("start", json!({ "kind": "variables", "entries": [{ "name": "n", "value": "x" }] })),
            node("step", json!({ "kind": "variables", "entries": [{ "name": "n", "value": "{{var.n}}x" }] })),
            node("done", json!({ "kind": "response", "template": "{{var.n}}!" })),
        ],
        edges: vec![edge("e1", "start", "step"), edge("e2", "step", "done")],
    }
}

fn saved(state: &AppState) -> DroneDefinition {
    let def: DroneDefinition = serde_json::from_value(json!({ "id": "", "name": "replay", "created_at": 0, "updated_at": 0 })).unwrap();
    upsert_drone(state, DroneDefinition { graph: line(), ..def }).unwrap()
}

/// The run's row once it has ended.
async fn finished(state: &AppState, drone_id: &str, run_id: &str) -> DroneRun {
    for _ in 0..400 {
        if let Some(row) = state.mstore.drone_runs_for(drone_id, 50).unwrap().into_iter().find(|r| r.id == run_id) {
            if ended(&row).is_ok() {
                return row;
            }
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("the run did not end");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_finished_run_is_replayed_as_a_new_run_from_a_step() {
    let state = crate::server::tests::test_state();
    let drone = saved(&state);
    let first = start_drone_run(&state, RunDroneReq { drone_id: drone.id.clone(), input: None }).await.unwrap().run_id;
    assert_eq!(finished(&state, &drone.id, &first).await.output, "xx!");

    // From step 1: `start` is done, `step` and `done` are still to run.
    let r = replay_drone_run(&state, ReplayRunReq { run_id: first.clone(), from_step: 1, do_it_for_real: false }).await.unwrap();
    assert_eq!((r.forked_from.as_str(), r.from_step, r.real), (first.as_str(), 1, false));
    assert_ne!(r.run_id, first);
    let row = finished(&state, &drone.id, &r.run_id).await;
    assert_eq!((row.status.as_str(), row.output.as_str()), ("done", "xx!"), "{row:?}");

    let rows = state.mstore.drone_checkpoints_for(&r.run_id).unwrap();
    assert_eq!((rows[0].step, rows[0].kind.as_str()), (0, "full"));
    let last = load(&rows).unwrap().unwrap();
    assert_eq!(last.run_id, r.run_id);
    assert_eq!(last.fork, Some(Fork { run_id: first.clone(), step: 1, real: false }));
    assert_eq!(last.cost_usd, 0.0);
    // The run replayed is as it was.
    assert!(load(&state.mstore.drone_checkpoints_for(&first).unwrap()).unwrap().unwrap().fork.is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_step_the_run_did_not_reach_and_a_run_that_is_not_there_are_refused() {
    let state = crate::server::tests::test_state();
    let drone = saved(&state);
    let first = start_drone_run(&state, RunDroneReq { drone_id: drone.id.clone(), input: None }).await.unwrap().run_id;
    finished(&state, &drone.id, &first).await;
    let err = replay_drone_run(&state, ReplayRunReq { run_id: first.clone(), from_step: 99, do_it_for_real: false }).await.unwrap_err();
    assert!(err.contains("checkpoints 0 to 3, not 99"), "{err}");
    let err = replay_drone_run(&state, ReplayRunReq { run_id: "nope".into(), from_step: 0, do_it_for_real: false }).await.unwrap_err();
    assert!(err.contains("kept no checkpoints"), "{err}");
}

#[test]
fn a_run_that_is_still_going_is_not_replayed() {
    let row = |status: &str| DroneRun {
        id: "r".into(),
        drone_id: "d".into(),
        status: status.into(),
        started_at: 0,
        ended_at: 0,
        block_states: Default::default(),
        output: String::new(),
        error: String::new(),
    };
    for live in ["running", "waiting", "needs_attention"] {
        assert!(ended(&row(live)).unwrap_err().contains("still"), "{live}");
    }
    for over in ["done", "failed", "cancelled", "interrupted"] {
        assert!(ended(&row(over)).is_ok(), "{over}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_replay_taken_up_after_a_restart_is_still_a_replay() {
    let state = crate::server::tests::test_state();
    let drone = saved(&state);
    let first = start_drone_run(&state, RunDroneReq { drone_id: drone.id.clone(), input: None }).await.unwrap().run_id;
    finished(&state, &drone.id, &first).await;
    let r = replay_drone_run(&state, ReplayRunReq { run_id: first.clone(), from_step: 1, do_it_for_real: false }).await.unwrap();
    finished(&state, &drone.id, &r.run_id).await;
    let c = load(&state.mstore.drone_checkpoints_for(&r.run_id).unwrap()).unwrap().unwrap();
    let again = replay_for(&state, &c).unwrap().expect("it is a replay");
    assert!(!again.fork.real);
    assert_eq!(again.original["done"]["value"], json!("xx!"), "what the run it replays said is found again");
    // A run that is not a replay has none.
    assert!(replay_for(&state, &load(&state.mstore.drone_checkpoints_for(&first).unwrap()).unwrap().unwrap()).unwrap().is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_run_is_found_by_its_id_however_many_runs_came_after_it() {
    let state = crate::server::tests::test_state();
    let drone = saved(&state);
    for i in 0..1_100 {
        let row = DroneRun { id: format!("r{i}"), drone_id: drone.id.clone(), status: "done".into(), started_at: i, ended_at: i, block_states: Default::default(), output: String::new(), error: String::new() };
        state.mstore.drone_run_insert(&row).unwrap();
    }
    assert_eq!(state.mstore.drone_run_get("r0").unwrap().map(|r| r.started_at), Some(0), "the oldest of 1,100");
    assert!(state.mstore.drone_run_get("nope").unwrap().is_none());
}

/// start, an Approval, a step behind it and the answer; a no has its own way out.
fn gated() -> DroneGraph {
    let mut graph = line();
    graph.nodes.push(node("ask", json!({ "kind": "approval", "title": "Go on" })));
    graph.nodes.push(node("sorry", json!({ "kind": "response", "template": "not done" })));
    let mut refused = edge("e4", "ask", "sorry");
    refused.source_handle = Some("error".to_string());
    graph.edges = vec![edge("e1", "start", "ask"), edge("e2", "ask", "step"), edge("e3", "step", "done"), refused];
    graph
}

/// Waits until `run_id` asks at its Approval.
async fn asks(drone_id: &str, run_id: &str) {
    for _ in 0..400 {
        if crate::backend::drone_approval::list(drone_id).iter().any(|a| a.run_id == run_id) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("the run never asked");
}

fn answer(run_id: &str, approve: bool) {
    let ask = AnswerDroneApprovalReq { run_id: run_id.to_string(), block_id: "ask".to_string(), approve };
    answer_approval(&RpcContext::operator_for_tests(), ask).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_yes_covers_one_run_and_a_replay_for_real_asks_again() {
    let state = crate::server::tests::test_state();
    let def: DroneDefinition = serde_json::from_value(json!({ "id": "", "name": "gated replay", "created_at": 0, "updated_at": 0 })).unwrap();
    let drone = upsert_drone(&state, DroneDefinition { graph: gated(), ..def }).unwrap();
    let first = start_drone_run(&state, RunDroneReq { drone_id: drone.id.clone(), input: None }).await.unwrap().run_id;
    asks(&drone.id, &first).await;
    answer(&first, true);
    assert_eq!(finished(&state, &drone.id, &first).await.output, "xx!");
    // The step where the Approval has its yes and the block behind it has not run.
    let rows = state.mstore.drone_checkpoints_for(&first).unwrap();
    let from_step = (1..=rows.len())
        .find(|n| {
            let done = load(&rows[..*n]).unwrap().unwrap().position.finished;
            done.iter().any(|id| id == "ask") && !done.iter().any(|id| id == "step")
        })
        .map(|n| rows[n - 1].step)
        .expect("a checkpoint right after the Approval");
    let replay = |real: bool| ReplayRunReq { run_id: first.clone(), from_step, do_it_for_real: real };

    // A replay that stubs keeps the answer.
    let dry = replay_drone_run(&state, replay(false)).await.unwrap().run_id;
    assert_eq!(finished(&state, &drone.id, &dry).await.status, "done");

    let yes = replay_drone_run(&state, replay(true)).await.unwrap().run_id;
    asks(&drone.id, &yes).await;
    answer(&yes, true);
    let row = finished(&state, &drone.id, &yes).await;
    assert_eq!((row.status.as_str(), row.output.as_str()), ("done", "xx!"), "{row:?}");

    // A no ends the run, though the graph has a way out for one: nothing behind the Approval runs.
    let no = replay_drone_run(&state, replay(true)).await.unwrap().run_id;
    asks(&drone.id, &no).await;
    answer(&no, false);
    let row = finished(&state, &drone.id, &no).await;
    assert_eq!(row.status, "failed", "{row:?}");
    assert!(row.error.contains("approval_rejected"), "{}", row.error);
    assert!(!row.block_states.get("step").is_some_and(|s| s.status == "done"), "{row:?}");
}
