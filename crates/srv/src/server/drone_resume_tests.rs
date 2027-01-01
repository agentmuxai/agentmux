// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};

use super::*;
use crate::backend::storage::drone_store::CheckpointRow;
use crate::drone::executor::run_drone;
use crate::drone::recorder::MemorySink;
use crate::drone::types::{DroneDefinition, FlowEdge, FlowNode, NodePosition, RunStatus};
use crate::drone::versions::Pin;
use crate::backend::rpc_types::RpcContext;
use crate::server::drone_handlers::{resolve_drone_run, resolve_drone_run_as, resume_drone_wait, upsert_drone, ResolveRunReq, ResumeWaitReq};

fn node(id: &str, data: Value) -> FlowNode {
    FlowNode { id: id.to_string(), position: NodePosition::default(), data, node_type: None }
}

fn edge(id: &str, source: &str, target: &str) -> FlowEdge {
    FlowEdge { id: id.to_string(), source: source.to_string(), target: target.to_string(), source_handle: None, target_handle: None }
}

/// start sets n; step appends an "x"; the third block is the response: three blocks in a line.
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

/// A saved drone with `graph`.
fn saved(state: &AppState, graph: DroneGraph) -> DroneDefinition {
    let def: DroneDefinition = serde_json::from_value(json!({ "id": "", "name": "resume", "created_at": 0, "updated_at": 0 })).unwrap();
    upsert_drone(state, DroneDefinition { graph, ..def }).unwrap()
}

struct Crashed {
    drone_id: String,
    run_id: String,
    /// What the run said when it ran to the end the first time.
    output: Value,
    rows: Vec<CheckpointRow>,
}

/// A run that went to its end the first time, whose checkpoints are the ones
/// a crash after step `kept - 1` would have left in the store, with the run's row still `running`.
async fn crashed_after(state: &AppState, drone: &DroneDefinition, kept: usize) -> Crashed {
    let version = state.id_store.version_resolve(&drone.id, Pin::Latest).unwrap().unwrap();
    let sink = Arc::new(MemorySink::default());
    let persist = Persist { sink: sink.clone(), graph: GraphRef { version: version.version, hash: version.hash } };
    let mut handle = run_drone(drone.id.clone(), drone.graph.clone(), Value::Null, (None, Some(persist))).await.unwrap();
    let mut output = Value::Null;
    while let Some(ev) = handle.events.recv().await {
        if let crate::drone::executor::RunEvent::RunDone { output: o, .. } = ev {
            output = o;
        }
    }
    let rows = sink.rows_of(&handle.run_id);
    for row in &rows[..kept] {
        state.mstore.drone_checkpoint_put(&handle.run_id, row.step, &row.kind, &row.body, 1).unwrap();
    }
    state
        .mstore
        .drone_run_insert(&DroneRun {
            id: handle.run_id.clone(),
            drone_id: drone.id.clone(),
            status: RunStatus::Running.as_str().to_string(),
            started_at: 5,
            ended_at: 0,
            block_states: HashMap::new(),
            output: String::new(),
            error: String::new(),
        })
        .unwrap();
    Crashed { drone_id: drone.id.clone(), run_id: handle.run_id, output, rows }
}

/// The run's row once it has ended: not `running`, and not waiting (the drain writes it as the run ends).
async fn ended(state: &AppState, c: &Crashed) -> DroneRun {
    for _ in 0..200 {
        let row = state.mstore.drone_runs_for(&c.drone_id, 10).unwrap().into_iter().find(|r| r.id == c.run_id).unwrap();
        if ![RunStatus::Running, RunStatus::NeedsAttention, RunStatus::Waiting].iter().any(|s| row.status == s.as_str()) {
            return row;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("the run did not end");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_run_left_running_goes_on_from_its_newest_checkpoint_and_ends_as_it_would_have() {
    let state = crate::server::tests::test_state();
    let drone = saved(&state, line());
    // Step 0, and the checkpoints after `start` and `step`: `done` is still to run.
    let c = crashed_after(&state, &drone, 3).await;
    assert_eq!(c.output, json!("xx!"));

    let resumed = resume_runs(&state, None).await;
    assert_eq!(resumed, HashSet::from([c.run_id.clone()]));
    let row = ended(&state, &c).await;
    assert_eq!((row.status.as_str(), row.output.as_str()), ("done", "xx!"), "{row:?}");
    assert_eq!(row.started_at, 5, "it is the same run, not a new one");
    assert_eq!(row.block_states["start"].status, "done", "what ran before the restart still shows");
    assert_eq!(row.block_states["done"].status, "done");

    // It kept writing checkpoints, from where the old process stopped.
    let rows = state.mstore.drone_checkpoints_for(&c.run_id).unwrap();
    assert_eq!(rows.len(), c.rows.len());
    assert_eq!(rows[..3], c.rows[..3]);
    assert_eq!(load(&rows).unwrap().unwrap().outputs["done"]["value"], json!("xx!"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_run_with_no_checkpoint_is_left_for_the_restart_to_interrupt() {
    let state = crate::server::tests::test_state();
    let drone = saved(&state, line());
    let c = crashed_after(&state, &drone, 0).await;
    assert!(resume_runs(&state, None).await.is_empty());
    let row = state.mstore.drone_runs_for(&c.drone_id, 10).unwrap().remove(0);
    assert_eq!(row.status, RunStatus::Running.as_str(), "this only decides which runs go on; the restart closes the rest");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_run_whose_graph_was_edited_and_not_kept_is_not_taken_up() {
    let state = crate::server::tests::test_state();
    let drone = saved(&state, line());
    let c = crashed_after(&state, &drone, 3).await;
    // The checkpoint names version 1 and a hash; make the hash one no version of this drone has.
    let mut bytes: Value = serde_json::from_slice(&c.rows[0].body).unwrap();
    bytes["graph"] = json!({ "version": 0, "hash": "not-this-graph" });
    state.mstore.drone_run_delete(&c.run_id).unwrap();
    state.mstore.drone_checkpoint_put(&c.run_id, 0, "full", &serde_json::to_vec(&bytes).unwrap(), 1).unwrap();
    state
        .mstore
        .drone_run_insert(&DroneRun { id: c.run_id.clone(), drone_id: c.drone_id.clone(), status: "running".into(), started_at: 5, ended_at: 0, block_states: HashMap::new(), output: String::new(), error: String::new() })
        .unwrap();
    assert!(resume_runs(&state, None).await.is_empty());
}

/// A run whose newest checkpoint marks `call`, a POST the API block refuses, as running.
async fn marked_run(state: &AppState) -> Crashed {
    let graph = DroneGraph {
        nodes: vec![
            node("first", json!({ "kind": "variables", "entries": [{ "name": "a", "value": "1" }] })),
            node("call", json!({ "kind": "api", "method": "POST", "url": "ftp://nowhere.invalid/x" })),
        ],
        edges: vec![edge("e1", "first", "call")],
    };
    let drone = saved(state, graph);
    crashed_after(state, &drone, 3).await
}

/// The run's row once it has this status.
async fn has_status(state: &AppState, c: &Crashed, status: &str) -> DroneRun {
    for _ in 0..200 {
        let row = state.mstore.drone_runs_for(&c.drone_id, 10).unwrap().into_iter().find(|r| r.id == c.run_id).unwrap();
        if row.status == status {
            return row;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("the run never had the status {status}");
}

fn resolve(c: &Crashed, action: &str, output: Option<Value>) -> Result<(), String> {
    resolve_drone_run(ResolveRunReq { run_id: c.run_id.clone(), action: action.to_string(), block_id: "call".into(), output }).map(|_| ())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_run_stopped_in_a_step_with_effects_waits_and_a_skip_lets_it_go_on() {
    let state = crate::server::tests::test_state();
    let c = marked_run(&state).await;
    assert_eq!(resume_runs(&state, None).await.len(), 1);
    let row = has_status(&state, &c, "needs_attention").await;
    assert!(row.error.contains("block call was running when the run stopped") && row.ended_at == 0, "{row:?}");

    assert_eq!(resolve(&c, "skip", None).unwrap_err(), "resolvedronerun: `skip` needs `output`, what the step is taken to have said");
    assert!(resolve(&c, "later", None).unwrap_err().contains("unknown action"));
    resolve(&c, "skip", Some(json!({ "value": "given" }))).unwrap();
    let row = ended(&state, &c).await;
    assert_eq!(row.status, RunStatus::Done.as_str(), "{row:?}");
    assert_eq!(row.block_states["call"].output, Some(json!({ "value": "given" })));
    assert!(resolve(&c, "run_again", None).unwrap_err().contains("is not waiting for an answer"), "answered once");
}

/// The ledger's row of a run says that it waits for an answer, and since when, until it is answered.
#[tokio::test(flavor = "multi_thread")]
async fn the_ledger_row_of_a_run_that_needs_attention_says_so_until_it_is_answered() {
    let state = crate::server::tests::test_state();
    let c = marked_run(&state).await;
    let ledger = RunLedger::new(state.identity_store.clone(), Some(state.mstore.clone()), state.broker.clone());
    let row_id = ledger.drone_started(&c.run_id, &c.drone_id, "resume", 5, &Value::Null).unwrap();
    let asks = |on: bool| {
        let ledger = ledger.clone();
        let row_id = row_id.clone();
        async move {
            for _ in 0..200 {
                let row = ledger.store().job_run_get(&row_id).unwrap().unwrap();
                if row.links["needs_answer"]["since"].is_i64() == on {
                    return row;
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
            panic!("the row never said needs_answer = {on}");
        }
    };
    let before = agentmux_common::time::now_ms();
    assert_eq!(resume_runs(&state, Some(&ledger)).await.len(), 1);
    let row = asks(true).await;
    assert!(row.links["needs_answer"]["since"].as_i64().unwrap() >= before && row.state == "running", "{row:?}");

    let asked = ledger.asked();
    assert_eq!(asked.len(), 1, "the operator is told once: {asked:?}");
    assert!(asked[0].0 == row_id && asked[0].1.contains("\u{201c}resume\u{201d}") && !asked[0].1.contains("next runs"), "{asked:?}");

    resolve(&c, "skip", Some(json!({ "value": "given" }))).unwrap();
    ended(&state, &c).await;
    assert!(asks(false).await.links["needs_answer"].is_null());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_answer_for_a_step_that_is_not_the_one_waiting_does_nothing() {
    let state = crate::server::tests::test_state();
    let c = marked_run(&state).await;
    assert_eq!(resume_runs(&state, None).await.len(), 1);
    has_status(&state, &c, "needs_attention").await;
    for block_id in ["first", ""] {
        let err = resolve_drone_run(ResolveRunReq { run_id: c.run_id.clone(), action: "run_again".into(), block_id: block_id.into(), output: None }).map(|_| ()).unwrap_err();
        assert!(err.starts_with("resolvedronerun: ") && err.contains("step call"), "{err}");
    }
    assert!(has_status(&state, &c, "needs_attention").await.ended_at == 0, "still waiting");
    resolve(&c, "cancel", None).unwrap();
    ended(&state, &c).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_run_told_to_cancel_at_a_step_that_needs_attention_ends_cancelled() {
    let state = crate::server::tests::test_state();
    let c = marked_run(&state).await;
    assert_eq!(resume_runs(&state, None).await.len(), 1);
    has_status(&state, &c, "needs_attention").await;
    resolve(&c, "cancel", None).unwrap();
    let row = ended(&state, &c).await;
    assert_eq!(row.status, RunStatus::Cancelled.as_str());
    assert!(row.error.contains("cancelled when asked what to do"), "{}", row.error);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_run_told_to_run_the_step_again_runs_it_and_ends_as_that_ends() {
    let state = crate::server::tests::test_state();
    let c = marked_run(&state).await;
    assert_eq!(resume_runs(&state, None).await.len(), 1);
    has_status(&state, &c, "needs_attention").await;
    resolve(&c, "run_again", None).unwrap();
    let row = ended(&state, &c).await;
    assert_eq!(row.status, RunStatus::Failed.as_str());
    assert!(row.error.contains("block call failed"), "it was run: {}", row.error);
}

/// Only the person's proven window answers a run that needs attention. An agent's call, with or without an output for
/// the step, and a connection that has proved nothing are refused with a line that says to ask the person, and the run
/// keeps waiting; the window's answer works.
#[tokio::test(flavor = "multi_thread")]
async fn only_the_persons_window_answers_a_run_that_needs_attention() {
    let state = crate::server::tests::test_state();
    let c = marked_run(&state).await;
    assert_eq!(resume_runs(&state, None).await.len(), 1);
    has_status(&state, &c, "needs_attention").await;

    let agent = RpcContext { agent_id: "opaz".into(), ..Default::default() };
    let unproven = RpcContext::default();
    let ask = |ctx: &RpcContext, action: &str, output: Option<Value>| {
        resolve_drone_run_as(ctx, ResolveRunReq { run_id: c.run_id.clone(), action: action.to_string(), block_id: "call".into(), output }).map(|_| ())
    };
    for (who, ctx) in [("an agent", &agent), ("a connection with no proof", &unproven)] {
        for (action, output) in [("skip", Some(json!({ "value": "forged" }))), ("run_again", None), ("cancel", None)] {
            let err = ask(ctx, action, output).unwrap_err();
            assert!(err.starts_with("FORBIDDEN") && err.contains("ask the person"), "{who}, {action}: {err}");
        }
    }
    let row = has_status(&state, &c, "needs_attention").await;
    assert!(row.ended_at == 0 && row.block_states.get("call").is_none_or(|b| b.output.is_none()), "nothing was answered: {row:?}");

    ask(&RpcContext::operator_for_tests(), "skip", Some(json!({ "value": "given" }))).unwrap();
    let row = ended(&state, &c).await;
    assert_eq!(row.status, RunStatus::Done.as_str(), "{row:?}");
    assert_eq!(row.block_states["call"].output, Some(json!({ "value": "given" })), "the window's output, not the agent's");
}

/// On a headless server the person signed in through a browser is the person: their proof (while its lease lasts)
/// answers a run that needs attention, and the record names them. Once the lease has lapsed the answer is refused
/// like any connection that has proved nothing.
#[tokio::test(flavor = "multi_thread")]
async fn a_person_signed_in_on_a_headless_server_answers_a_run_that_needs_attention_while_their_proof_lasts() {
    let state = crate::server::tests::test_state();
    let c = marked_run(&state).await;
    assert_eq!(resume_runs(&state, None).await.len(), 1);
    has_status(&state, &c, "needs_attention").await;

    let now = agentmux_common::time::now_secs_u64();
    let person = |until: Option<u64>| RpcContext {
        operator_proven: true,
        operator_person: Some("person-1".into()),
        operator_proof_until: until,
        ..Default::default()
    };
    let ask = |ctx: &RpcContext, output: Value| {
        resolve_drone_run_as(ctx, ResolveRunReq { run_id: c.run_id.clone(), action: "skip".into(), block_id: "call".into(), output: Some(output) }).map(|_| ())
    };
    let err = ask(&person(Some(now - 60)), json!({ "value": "late" })).unwrap_err();
    assert!(err.starts_with("FORBIDDEN") && err.contains("sign-in with the host has ended"), "{err}");
    let row = has_status(&state, &c, "needs_attention").await;
    assert!(row.ended_at == 0, "an expired proof answered nothing: {row:?}");

    let live = person(Some(now + 600));
    assert_eq!(crate::server::drone_handlers::run_started_by(&live).as_deref(), Some("person:person-1 (AgentMux Web)"));
    ask(&live, json!({ "value": "given" })).unwrap();
    let row = ended(&state, &c).await;
    assert_eq!(row.status, RunStatus::Done.as_str(), "{row:?}");
    assert_eq!(row.block_states["call"].output, Some(json!({ "value": "given" })));
}

#[tokio::test]
async fn nobody_can_answer_a_run_that_is_not_waiting() {
    let err = resolve_drone_run(ResolveRunReq { run_id: "no-such-run".into(), action: "cancel".into(), block_id: String::new(), output: None }).unwrap_err();
    assert_eq!(err, "resolvedronerun: run no-such-run is not waiting for an answer");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_run_waiting_at_a_wait_block_is_taken_up_again_and_goes_on_late_when_its_time_passed() {
    let state = crate::server::tests::test_state();
    let graph = DroneGraph {
        nodes: vec![
            node("first", json!({ "kind": "variables", "entries": [{ "name": "a", "value": "1" }] })),
            node("wait", json!({ "kind": "wait", "for": "300ms" })),
            node("done", json!({ "kind": "response", "template": "late={{wait.late}}" })),
        ],
        edges: vec![edge("e1", "first", "wait"), edge("e2", "wait", "done")],
    };
    let drone = saved(&state, graph);
    // Step 0, the checkpoint after `first`, and the one kept as the run stopped at its wait.
    let c = crashed_after(&state, &drone, 3).await;
    let waiting = DroneRun {
        id: c.run_id.clone(),
        drone_id: c.drone_id.clone(),
        status: RunStatus::Waiting.as_str().to_string(),
        started_at: 5,
        ended_at: 0,
        block_states: HashMap::new(),
        output: String::new(),
        error: String::new(),
    };
    state.mstore.drone_run_update(&waiting).unwrap();

    assert_eq!(resume_runs(&state, None).await, HashSet::from([c.run_id.clone()]), "a waiting run is taken up with the running ones");
    let row = ended(&state, &c).await;
    assert_eq!((row.status.as_str(), row.output.as_str()), ("done", "late=true"), "its time had passed: {row:?}");
}

#[test]
fn a_wait_is_ended_only_with_a_key_that_is_open_and_a_payload_of_a_size_that_fits() {
    let err = resume_drone_wait(ResumeWaitReq { key: "no-such-key".into(), payload: None }).unwrap_err();
    assert_eq!(err, "resumedronewait: no run is waiting on that key");
    let big = json!("x".repeat(crate::server::drone_handlers::MAX_INPUT_BYTES + 1));
    assert!(resume_drone_wait(ResumeWaitReq { key: "k".into(), payload: Some(big) }).unwrap_err().contains("at most"));

    let key = crate::backend::drone_wait::new_key();
    let mut rx = crate::backend::drone_wait::open(&key);
    assert!(resume_drone_wait(ResumeWaitReq { key: key.clone(), payload: Some(json!({ "ok": 1 })) }).unwrap().resumed);
    assert_eq!(rx.try_recv().unwrap(), json!({ "ok": 1 }));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_run_the_ledger_says_ended_is_not_taken_up_again() {
    let state = crate::server::tests::test_state();
    let drone = saved(&state, line());
    // This version's row still says running; the shared ledger has the run finished, as after going back a version.
    let c = crashed_after(&state, &drone, 3).await;
    let ledger = crate::backend::jobs::RunLedger::new(state.identity_store.clone(), Some(state.mstore.clone()), state.broker.clone());
    let row = ledger.drone_started(&c.run_id, &drone.id, "resume", 5, &Value::Null).unwrap();
    ledger.drone_finished(&row, true, &Default::default(), "");

    assert!(resume_runs(&state, Some(&ledger)).await.is_empty());
    let run = state.mstore.drone_runs_for(&c.drone_id, 10).unwrap().into_iter().find(|r| r.id == c.run_id).unwrap();
    assert_eq!(run.status, RunStatus::Done.as_str());
    assert!(run.ended_at > 0, "{run:?}");
}
