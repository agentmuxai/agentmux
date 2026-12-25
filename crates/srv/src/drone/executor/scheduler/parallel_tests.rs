// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Branches that are ready together run together.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use serde_json::{json, Value};
use tokio::sync::mpsc;

use super::super::{execute, Limits};
use super::{MAX_AGENTS, PARALLELISM};
use crate::backend::jobs::agent_capacity::{AgentCapacity, Occupied};
use crate::backend::jobs::policy::GLOBAL_LIMIT;
use crate::drone::executor::engine::{RunEnd, RunEvent};
use crate::drone::types::{DroneGraph, FlowEdge, FlowNode, NodePosition};

fn node(id: &str, data: Value) -> FlowNode {
    FlowNode { id: id.to_string(), position: NodePosition::default(), data, node_type: None }
}

fn edge(id: &str, source: &str, target: &str) -> FlowEdge {
    FlowEdge { id: id.to_string(), source: source.to_string(), target: target.to_string(), source_handle: None, target_handle: None }
}

/// `start` fans out to blocks `c1`..`cN`, each made by `make`.
fn fan(count: usize, make: impl Fn(&str) -> FlowNode) -> DroneGraph {
    let mut nodes = vec![node("start", json!({ "kind": "variables", "entries": [{ "name": "s", "value": "1" }] }))];
    let mut edges = Vec::new();
    for n in 1..=count {
        let id = format!("c{n}");
        edges.push(edge(&format!("e{n}"), "start", &id));
        nodes.push(make(&id));
    }
    DroneGraph { nodes, edges }
}

fn condition(id: &str) -> FlowNode {
    node(id, json!({ "kind": "condition", "expr": "1 == 1" }))
}

/// An Agent block whose folder is a container agent's: it fails after the runner's asynchronous folder
/// check, without starting a process, so several blocks are in flight long enough to see the capacity.
fn refusing_agent(id: &str, dir: &std::path::Path) -> FlowNode {
    node(id, json!({
        "kind": "agent",
        "task": "hi",
        "agent_ref": { "workingDirectory": dir.to_string_lossy() }
    }))
}

/// A temp folder counted as a container agent's, kept alive for the test.
fn bound_folder() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    crate::backend::fs_ops::container_folders::add_for_test(dir.path(), "agentmux-parallel-test", "/workspace");
    dir
}

/// A capacity of `GLOBAL_LIMIT` whose `occupied` records the most slots actually taken at once.
fn counted_capacity() -> (Arc<AgentCapacity>, Arc<AtomicUsize>) {
    let peak = Arc::new(AtomicUsize::new(0));
    let seen = peak.clone();
    let occupied: Occupied = Arc::new(move |held| {
        let total: usize = held.values().sum();
        if total <= GLOBAL_LIMIT {
            seen.fetch_max(total, Ordering::SeqCst);
        }
        total
    });
    (AgentCapacity::new(GLOBAL_LIMIT, occupied), peak)
}

async fn run(graph: DroneGraph) -> (Result<Value, String>, Vec<RunEvent>) {
    run_with(graph, "run-1", Limits::default()).await
}

async fn run_with(graph: DroneGraph, run_id: &str, limits: Limits) -> (Result<Value, String>, Vec<RunEvent>) {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let states = Arc::new(tokio::sync::Mutex::new(HashMap::new()));
    let ended = execute(run_id, (&graph, Value::Null, limits, "main"), &tx, &states).await;
    drop(tx);
    let mut events = Vec::new();
    while let Some(ev) = rx.recv().await {
        events.push(ev);
    }
    (ended.map_err(|end| match end {
        RunEnd::Failed(e) | RunEnd::Cancelled(e) => e,
    }), events)
}

fn started(events: &[RunEvent]) -> Vec<&str> {
    events.iter().filter_map(|e| if let RunEvent::BlockStarted { block_id, .. } = e { Some(block_id.as_str()) } else { None }).collect()
}

fn done(events: &[RunEvent]) -> Vec<&str> {
    events.iter().filter_map(|e| if let RunEvent::BlockDone { block_id, .. } = e { Some(block_id.as_str()) } else { None }).collect()
}

fn errors(events: &[RunEvent]) -> usize {
    events.iter().filter(|e| matches!(e, RunEvent::BlockError { .. })).count()
}

/// How many of the blocks `c*` had started when the first of them ended, however it ended.
fn started_before_the_first_ends(events: &[RunEvent]) -> usize {
    let mut started = 0;
    for ev in events {
        match ev {
            RunEvent::BlockStarted { block_id, .. } if block_id.starts_with('c') => started += 1,
            RunEvent::BlockDone { block_id, .. } | RunEvent::BlockError { block_id, .. } if block_id.starts_with('c') => return started,
            _ => {}
        }
    }
    started
}

#[tokio::test]
async fn blocks_that_are_ready_together_start_together_and_are_taken_up_in_order() {
    let (result, events) = run(fan(3, condition)).await;
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(started_before_the_first_ends(&events), 3);
    assert_eq!(done(&events), ["start", "c1", "c2", "c3"]);
    assert_eq!(started(&events), ["start", "c1", "c2", "c3"]);
}

#[tokio::test]
async fn no_more_than_the_parallelism_run_at_once_and_the_rest_wait_their_turn() {
    let (result, events) = run(fan(PARALLELISM + 2, condition)).await;
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(started_before_the_first_ends(&events), PARALLELISM);
    assert_eq!(done(&events).len(), PARALLELISM + 3, "all of them ran: {:?}", done(&events));
}

#[tokio::test]
async fn a_run_with_one_shared_capacity_starts_up_to_the_fleet_limit_of_agents_at_once() {
    let folder = bound_folder();
    let (capacity, peak) = counted_capacity();
    let limits = Limits { capacity: Some(capacity), ..Limits::default() };
    let make = |id: &str| refusing_agent(id, folder.path());
    let (result, events) = run_with(fan(MAX_AGENTS, make), "run-1", limits).await;
    assert!(result.unwrap_err().contains("block c1 failed"));
    assert_eq!(peak.load(Ordering::SeqCst), GLOBAL_LIMIT, "no more agents at once than the fleet allows");
    assert_eq!(errors(&events), MAX_AGENTS, "the agent that waited took its turn as slots freed: {:?}", started(&events));
}

#[tokio::test]
async fn two_runs_at_once_share_the_fleet_limit_of_agents() {
    let folder = bound_folder();
    let (capacity, peak) = counted_capacity();
    let graph_a = fan(2, |id| refusing_agent(id, folder.path()));
    let graph_b = fan(2, |id| refusing_agent(id, folder.path()));
    let limits_a = Limits { capacity: Some(capacity.clone()), ..Limits::default() };
    let limits_b = Limits { capacity: Some(capacity), ..Limits::default() };
    let ((result_a, events_a), (result_b, events_b)) = tokio::join!(
        run_with(graph_a, "run-a", limits_a),
        run_with(graph_b, "run-b", limits_b),
    );
    assert!(result_a.unwrap_err().contains("block c1 failed"));
    assert!(result_b.unwrap_err().contains("block c1 failed"));
    assert_eq!(peak.load(Ordering::SeqCst), GLOBAL_LIMIT, "two runs together never pass the fleet limit");
    assert_eq!(errors(&events_a) + errors(&events_b), 4, "every agent of both runs ran: {:?} {:?}", started(&events_a), started(&events_b));
}

#[tokio::test]
async fn a_run_stopped_while_waiting_for_an_agent_slot_leaves_no_slot_held() {
    let folder = bound_folder();
    let (capacity, _) = counted_capacity();
    let holder = capacity.acquire("another-run", &crate::drone::executor::engine::Cancel::default()).await.expect("holder slot");
    // Fill the fleet limit with reservations of another run so this run's agent waits.
    let mut held = vec![holder];
    while capacity.held().values().sum::<usize>() < GLOBAL_LIMIT {
        held.push(capacity.acquire("another-run", &crate::drone::executor::engine::Cancel::default()).await.expect("slot"));
    }
    let cancel = crate::drone::executor::engine::Cancel::default();
    let limits = Limits { capacity: Some(capacity.clone()), cancel: cancel.clone(), ..Limits::default() };
    let graph = fan(1, |id| refusing_agent(id, folder.path()));
    let task = tokio::spawn(async move { run_with(graph, "run-waiting", limits).await });
    for _ in 0..10 {
        tokio::task::yield_now().await;
    }
    assert!(!task.is_finished(), "the agent waits for a slot");
    cancel.cancel("stopped");
    let (result, _events) = task.await.expect("task");
    let err = result.unwrap_err();
    assert!(err.contains("stopped"), "{err:?}");
    assert_eq!(capacity.held().get("run-waiting"), None, "a stopped run holds no slot");
    drop(held);
    assert!(capacity.held().is_empty(), "all released");
}

#[tokio::test]
async fn a_branch_that_fails_does_not_lose_what_the_others_said() {
    let mut g = fan(3, condition);
    g.nodes[2] = node("c2", json!({ "kind": "condition", "expr": "(" }));
    let (result, events) = run(g).await;
    assert!(result.unwrap_err().contains("block c2 failed"));
    assert_eq!(done(&events), ["start", "c1", "c3"], "the others were taken up");
    assert!(events.iter().any(|e| matches!(e, RunEvent::BlockError { block_id, .. } if block_id == "c2")));
}

#[tokio::test]
async fn a_block_that_writes_the_run_runs_by_itself() {
    // Two Variables blocks are not batched: each is done before the next starts.
    let (result, events) = run(fan(2, |id| node(id, json!({ "kind": "variables", "entries": [{ "name": format!("v_{id}"), "value": "1" }] })))).await;
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(started_before_the_first_ends(&events), 1);
}

#[tokio::test]
async fn a_step_that_waits_for_a_free_agent_slot_says_so_and_says_when_it_has_one() {
    let (capacity, _) = counted_capacity();
    let mut held = Vec::new();
    for _ in 0..GLOBAL_LIMIT {
        held.push(capacity.acquire("another-run", &crate::drone::executor::engine::Cancel::default()).await.expect("slot"));
    }
    let folder = bound_folder();
    let graph = fan(1, |id| refusing_agent(id, folder.path()));
    let limits = Limits { capacity: Some(capacity), ..Limits::default() };
    let (tx, mut rx) = mpsc::unbounded_channel();
    let states = Arc::new(tokio::sync::Mutex::new(HashMap::new()));
    let run = execute("run-1", (&graph, Value::Null, limits, "main"), &tx, &states);
    let watch = async {
        // What the run says about c1's slot: each word, with the state the step has then.
        let mut said = Vec::new();
        while said.len() < 2 {
            let ev = serde_json::to_value(rx.recv().await.expect("events")).unwrap();
            if ev["kind"] == "agent_slot" && ev["block_id"] == "c1" {
                let status = states.lock().await["c1"].status.clone();
                said.push((ev["waiting"].as_bool().unwrap(), status));
                held.clear();
            }
        }
        said
    };
    let (_, said) = tokio::time::timeout(std::time::Duration::from_secs(20), async { tokio::join!(run, watch) })
        .await
        .expect("the step said that it waited");
    assert_eq!(said[0], (true, "pending".to_string()));
    assert!(!said[1].0, "{said:?}");
}
