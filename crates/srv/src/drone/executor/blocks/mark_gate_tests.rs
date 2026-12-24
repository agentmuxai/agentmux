// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use serde_json::{json, Value};

use super::*;
use crate::drone::types::DroneDefinition;
use crate::backend::storage::work_factory::FactoryRecord;
use crate::backend::storage::work_factory_evidence::GateRun;
use crate::backend::storage::work_queue::WorkItem;
use crate::drone::host;
use crate::drone::versions::graph_hash;
use crate::server::AppState;

const NOW: i64 = 1_800_000_000_000;

fn node(data: Value) -> FlowNode {
    serde_json::from_value(json!({ "id": "m", "position": { "x": 0, "y": 0 }, "data": data })).unwrap()
}

fn mark_node() -> FlowNode {
    node(json!({ "kind": "mark_gate", "task": "{{trigger.task}}", "gate": "parity", "state": "passed" }))
}

/// The drone `d1` as saved, its one block saying `said`.
fn drone(said: &str) -> DroneDefinition {
    serde_json::from_value(json!({
        "id": "d1",
        "name": "Parity",
        "graph": { "nodes": [{ "id": "r", "position": { "x": 0, "y": 0 }, "data": { "kind": "response", "template": said } }], "edges": [] },
        "triggers": [],
        "created_at": 1,
        "updated_at": 1,
    }))
    .unwrap()
}

/// A run of `drone` as it is now.
fn run_of(drone: &DroneDefinition) -> ExecutionScope {
    let mut scope = ExecutionScope::for_drone(&drone.id, json!({ "task": "t1" }));
    scope.run_id = "run-1".into();
    scope.graph_hash = graph_hash(&drone.graph);
    scope
}

/// Makes the default board a factory whose gate `parity` names `d1` at the version `named`.
fn name_in_the_gate(state: &AppState, named: &DroneDefinition) {
    let board = state.work_store.work_board_resolve(None, NOW).unwrap();
    let by = [crate::backend::factory::plan::drone_name("d1", &graph_hash(&named.graph))];
    state
        .work_store
        .factory_record_put(&FactoryRecord {
            board_id: board.id,
            template: "custom".into(),
            template_version: 1,
            record: json!({ "graph": { "gates": [{ "id": "parity", "after": "review", "who": "agent", "needs": "marks", "by": by }] } }),
            rev: 1,
            created_by: "tester".into(),
            created_at: NOW,
            updated_at: NOW,
        })
        .unwrap();
}

/// Records that the gate's check started `scope`'s run for `t1`: only such a run's mark counts.
fn started_by_the_gate(state: &AppState, scope: &ExecutionScope) {
    let board = state.work_store.work_board_resolve(None, NOW).unwrap();
    let run = GateRun {
        run_id: scope.run_id.clone(),
        board: board.id,
        gate: "parity".into(),
        work_id: "t1".into(),
        drone: crate::backend::factory::plan::drone_name("d1", &scope.graph_hash),
        hash: String::new(),
        head_key: String::new(),
        at: NOW,
    };
    state.work_store.factory_gate_run_add(&run, "tester", None).unwrap();
}

fn add_task(state: &AppState) {
    state
        .work_store
        .work_queue_enqueue(&WorkItem {
            id: "t1".into(),
            title: "task t1".into(),
            payload: "do it".into(),
            kind: "build".into(),
            target_agent: String::new(),
            target_group: String::new(),
            priority: 0,
            state: String::new(),
            claimed_by: String::new(),
            target_agent_uid: String::new(),
            claimed_by_uid: String::new(),
            claim_expires: None,
            attempts: 0,
            max_attempts: 3,
            created_by: "tester".into(),
            created_by_uid: String::new(),
            created_at: 1,
            updated_at: 1,
            not_before: None,
            result: String::new(),
        })
        .unwrap();
    state.work_store.work_card_ensure("t1", 1).unwrap();
}

#[tokio::test]
async fn editing_the_drone_during_a_run_refuses_the_mark() {
    let state = crate::server::tests::test_state();
    host::install(&state);
    add_task(&state);
    let (first, edited) = (drone("one"), drone("two"));
    state.id_store.drone_upsert(&first).unwrap();
    name_in_the_gate(&state, &first);
    let started_on_first = run_of(&first);
    started_by_the_gate(&state, &started_on_first);
    let answer = run(&mark_node(), &started_on_first).await.unwrap();
    assert_eq!((answer["counted"].as_bool(), answer["gate"].as_str()), (Some(true), Some("parity")));

    state.id_store.drone_upsert(&edited).unwrap();
    let refused = run(&mark_node(), &started_on_first).await.unwrap_err();
    assert!(refused.contains("edited since this run started"), "{refused}");

    // The gate names the edited version: the run that started before the edit still marks nothing.
    name_in_the_gate(&state, &edited);
    let refused = run(&mark_node(), &started_on_first).await.unwrap_err();
    assert!(refused.contains("edited since this run started"), "{refused}");
    let mut started_on_edited = run_of(&edited);
    started_on_edited.run_id = "run-2".into();
    started_by_the_gate(&state, &started_on_edited);
    run(&mark_node(), &started_on_edited).await.expect("a run of the named version");
}

#[tokio::test]
async fn some_runs_mark_no_gate() {
    let scope = run_of(&drone("one"));
    let cases: [(&str, fn(&mut ExecutionScope)); 4] = [
        ("called by another drone", |s| s.called = true),
        ("saved drone", |s| s.graph_hash.clear()),
        ("replay", |s| s.replayed = true),
        ("skipped", |s| s.steered = true),
    ];
    for (why, change) in cases {
        let mut scope = scope.clone();
        change(&mut scope);
        let refused = run(&mark_node(), &scope).await.unwrap_err();
        assert!(refused.contains(why), "{why}: {refused}");
    }
}

#[test]
fn the_gate_and_the_verdict_are_written_in_the_graph() {
    let scope = run_of(&drone("one"));
    let body = compose(&mark_node(), &scope).unwrap();
    assert_eq!((body["task"].as_str(), body["gate"].as_str(), body["state"].as_str()), (Some("t1"), Some("parity"), Some("passed")));
    for data in [
        json!({ "task": "t1", "gate": "{{trigger.task}}", "state": "passed" }),
        json!({ "task": "t1", "gate": "parity", "state": "{{trigger.task}}" }),
        json!({ "task": "{{trigger.none}}", "gate": "parity", "state": "passed" }),
        json!({ "gate": "parity", "state": "passed" }),
    ] {
        assert!(compose(&node(data.clone()), &scope).is_err(), "{data}");
    }
}
