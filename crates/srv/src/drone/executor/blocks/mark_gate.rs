// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Mark a gate block: records that a task passed or failed a gate of its factory, as this run (the Factory MuxAPI
//! spec §2.6).
//!
//! Block config (`node.data`):
//!   * `gate`   required, the gate's id. Written in the graph.
//!   * `state`  required, `passed` or `failed`. Written in the graph: the graph decides by which block it reaches.
//!   * `task`   required, the task's number (`12`, `#12` or `work#12`), which may be a `{{reference}}`.
//!   * `hash`   the evidence hash the drone checked (`sha256:...`), which may be a `{{reference}}`. A gate that resets on
//!     `new_evidence` refuses a mark without it.
//!   * `note`   optional; each `{{...}}` value is quoted data (§6.2).
//!
//! The mark counts only when the gate's `by` names this drone at the graph version the run started on
//! (`drone:<id>@<graph hash>`, which `Drone get` says as `gate_name`). That hash covers this drone's graph alone: not a
//! drone, a script or an agent it calls. A script a step runs by path can change without the hash changing.
//!
//! Output: `{ "marked": true, "task": "#12", "gate": "...", "state": "...", "counted": bool }`.

use serde_json::{json, Value};

use crate::backend::storage::drone_store::DroneStore;
use crate::drone::data_flow::ExecutionScope;
use crate::drone::executor::blocks::message::{quoted_text, strip_standing};
use crate::drone::types::FlowNode;
use crate::server::app_api::factory_gates::{mark_from_run, DroneRunMarker};

pub async fn run(node: &FlowNode, scope: &ExecutionScope) -> Result<Value, String> {
    refuse_run(scope)?;
    let body = compose(node, scope)?;
    let state = crate::drone::host::state()?;
    let drone = state
        .id_store
        .drone_get(&scope.drone_id)
        .map_err(|e| format!("mark a gate block: {e}"))?
        .ok_or_else(|| "mark a gate block: the drone is gone".to_string())?;
    if crate::drone::versions::graph_hash(&drone.graph) != scope.graph_hash {
        return Err("mark a gate block: the drone was edited since this run started, so the run marks nothing: start it again".to_string());
    }
    let marker = DroneRunMarker { drone_id: &drone.id, drone_name: &drone.name, graph_hash: &scope.graph_hash, run_id: &scope.run_id };
    let answer = mark_from_run(state, &marker, &body).await.map_err(|e| format!("mark a gate block: {e}"))?;
    Ok(json!({ "marked": true, "task": answer["task"], "gate": answer["gate"], "state": answer["state"], "counted": answer["counted"] }))
}

/// Which runs mark no gate, whatever the gate names.
fn refuse_run(scope: &ExecutionScope) -> Result<(), String> {
    let why = if scope.called {
        "a drone called by another drone marks no gate"
    } else if scope.run_id.is_empty() || scope.graph_hash.is_empty() {
        "a gate is marked only by a run of a saved drone"
    } else if scope.replayed {
        "a replay marks no gate: start a new run"
    } else if scope.steered {
        "a step of this run was skipped with an output given from outside, so the run marks no gate"
    } else {
        return Ok(());
    };
    Err(format!("mark a gate block: {why}"))
}

/// What the node asks to have marked, as `Factory gate_mark` takes it. Pure.
fn compose(node: &FlowNode, scope: &ExecutionScope) -> Result<Value, String> {
    let written = |key: &str| node.data.get(key).and_then(Value::as_str).unwrap_or_default().trim().to_string();
    let gate = written("gate");
    let state = written("state");
    if gate.is_empty() || gate.contains("{{") || state.contains("{{") {
        return Err("mark a gate block: `gate` and `state` are written in the graph".to_string());
    }
    let task = match node.data.get("task") {
        Some(Value::Number(n)) => n.to_string(),
        _ => scope.resolve(&written("task")).trim().to_string(),
    };
    if task.is_empty() || task.contains("{{") {
        return Err("mark a gate block: `task` is a task number (12, #12 or work#12)".to_string());
    }
    let hash = scope.resolve(&written("hash")).trim().to_string();
    let note = strip_standing(&quoted_text(&written("note"), scope)).trim().to_string();
    Ok(json!({ "task": task, "gate": gate, "state": state, "hash": hash, "note": note }))
}

#[cfg(test)]
#[path = "mark_gate_tests.rs"]
mod tests;
