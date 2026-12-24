// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Who may make, start and be let run a drone with a Run step on this computer (`drone::executor::blocks::run_host`).
//!
//! A native agent may, and the person's countdown lets the exact command through before it first runs. A container agent
//! may not: the step executes on the host. A drone that something outside this computer starts has none.

use std::collections::HashSet;

use serde_json::Value;

use crate::backend::job_templates::graph as templates;
use crate::backend::sensitive_ops::VALUE_MAX;
use crate::drone::access::DroneAccessStore;
use crate::drone::executor::blocks::run_host::{self, NOT_FOR_A_CONTAINER_AGENT, NOT_FROM_OUTSIDE};
use crate::drone::storage::DroneStore;
use crate::drone::types::{DroneDefinition, DroneGraph};
use crate::drone::versions::{graph_hash, DroneVersionStore};
use crate::server::AppState;

/// How deep the drones a drone calls are looked into.
const CALL_DEPTH: usize = 8;

/// Whether the agent `slug` runs in a container. One that can't be told is taken to.
pub(crate) fn is_container_agent(state: &AppState, slug: &str) -> bool {
    let Ok(defs) = state.mstore.agent_def_list() else { return true };
    defs.iter().find(|d| d.slug == slug).map_or(true, |d| d.runtime().is_container())
}

/// Whether the drone's graph has a step on this computer.
pub(crate) fn has_host_step(drone: &DroneDefinition) -> bool {
    run_host::host_steps(&drone.graph).next().is_some()
}

/// Whether a drone this graph calls, at any depth, has a step on this computer. A call that can't be read counts.
fn calls_a_host_step(state: &AppState, graph: &DroneGraph, depth: usize, seen: &mut HashSet<(String, Option<i64>)>) -> bool {
    for node in graph.nodes.iter().filter(|n| n.data.get("kind").and_then(Value::as_str) == Some("drone")) {
        let Some(id) = node.data.get("drone").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) else { continue };
        let version = node.data.get("version").and_then(Value::as_i64);
        if !seen.insert((id.to_string(), version)) {
            continue;
        }
        let called = match version {
            Some(v) => state.id_store.version_get(id, v).ok().flatten().map(|gv| gv.graph),
            None => state.id_store.drone_get(id).ok().flatten().map(|d| d.graph),
        };
        // A drone that isn't there runs nothing; the check says so.
        let Some(called) = called else { continue };
        if run_host::host_steps(&called).next().is_some() || depth == 0 || calls_a_host_step(state, &called, depth - 1, seen) {
            return true;
        }
    }
    false
}

/// Why a graph that calls a drone with a step on this computer is not saved, or `None`: the step would not run.
pub(crate) fn refusal_for_calls(state: &AppState, graph: &DroneGraph) -> Option<String> {
    calls_a_host_step(state, graph, CALL_DEPTH, &mut HashSet::new())
        .then(|| format!("it calls a drone with a step on this computer: {}", run_host::NOT_WHEN_CALLED))
}

/// Why `agent` may not start `drone` at all, or `None`.
pub(crate) fn refusal_for_start(state: &AppState, (uid, agent): (&str, &str), drone: &DroneDefinition) -> Option<String> {
    if calls_a_host_step(state, &drone.graph, CALL_DEPTH, &mut HashSet::new()) {
        return Some("it calls a drone with a step on this computer; fire that drone itself".to_string());
    }
    if !has_host_step(drone) {
        return None;
    }
    if uid.starts_with(crate::backend::sensitive_requests::REMOTE_OWNER_PREFIX) || run_host::started_from_outside(drone) {
        return Some(NOT_FROM_OUTSIDE.to_string());
    }
    if is_container_agent(state, agent) {
        return Some(NOT_FOR_A_CONTAINER_AGENT.to_string());
    }
    // A step that is not set rightly is the check's to say.
    run_host::host_steps(&drone.graph).filter_map(|n| run_host::parse(n).ok()).find_map(|spec| run_host::refuse_container_writable(state, &spec).err())
}

/// Why `agent` may not save this graph, or `None`. `outside`: something outside this computer starts the drone.
pub(crate) fn refusal_for_save(state: &AppState, agent: &str, graph: &DroneGraph, outside: bool) -> Option<String> {
    let nodes: Vec<&str> = run_host::host_steps(graph).map(|n| n.id.as_str()).collect();
    if nodes.is_empty() {
        return None;
    }
    let why = if is_container_agent(state, agent) {
        NOT_FOR_A_CONTAINER_AGENT
    } else if outside {
        NOT_FROM_OUTSIDE
    } else {
        return None;
    };
    Some(format!("node(s) {}: {why}", nodes.join(", ")))
}

/// A step on this computer with its program and files as they are at one moment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StepFiles {
    node: String,
    /// What the say-so is kept under.
    digest: String,
    /// Each file on its own (`run_host::record_of`).
    record: String,
}

/// Each step on this computer with its program and files as they are now.
pub(crate) fn files_now(drone: &DroneDefinition) -> Result<Vec<StepFiles>, String> {
    run_host::host_steps(&drone.graph)
        .map(|n| {
            let parts = run_host::parse(n).and_then(|spec| run_host::file_parts(&spec))?;
            Ok(StepFiles { node: n.id.clone(), digest: run_host::digest_of(&parts), record: run_host::record_of(&parts) })
        })
        .collect()
}

fn step_of(graph: &str, node: &str) -> String {
    format!("{graph}:{node}")
}

/// The files that differ from when this graph was last let run, by name; none when it never was, or nothing differs.
pub(crate) fn changed_since_let_run(state: &AppState, drone: &DroneDefinition) -> Vec<String> {
    let graph = graph_hash(&drone.graph);
    let mut changed = Vec::new();
    for node in run_host::host_steps(&drone.graph) {
        let Ok(spec) = run_host::parse(node) else { continue };
        let Ok(parts) = run_host::file_parts(&spec) else { continue };
        let key = run_host::allowance_key(&graph, &node.id, &run_host::digest_of(&parts));
        if state.id_store.host_allow_has(&drone.id, &key).unwrap_or(false) {
            continue;
        }
        if let Ok(Some(before)) = state.id_store.host_seen_get(&drone.id, &step_of(&graph, &node.id)) {
            for name in run_host::changed_since(&before, &spec, &parts) {
                if !changed.contains(&name) {
                    changed.push(name);
                }
            }
        }
    }
    changed
}

/// Whether every step on this computer has been let run as it and its files are now.
pub(crate) fn all_let_run(state: &AppState, drone: &DroneDefinition) -> bool {
    let graph = graph_hash(&drone.graph);
    files_now(drone).is_ok_and(|steps| {
        steps.iter().all(|s| state.id_store.host_allow_has(&drone.id, &run_host::allowance_key(&graph, &s.node, &s.digest)).unwrap_or(false))
    })
}

/// Keep the person's say-so for `steps` of the graph `graph`, given to the agent with uid `uid`.
pub(crate) fn let_run(state: &AppState, drone_id: &str, uid: &str, graph: &str, steps: &[StepFiles], now_ms: i64) -> Result<(), String> {
    for s in steps {
        state
            .id_store
            .host_allow_set(drone_id, uid, &run_host::allowance_key(graph, &s.node, &s.digest), now_ms)
            .and_then(|()| state.id_store.host_seen_set(drone_id, uid, &step_of(graph, &s.node), &s.record, now_ms))
            .map_err(|e| format!("drone: {e}"))?;
    }
    Ok(())
}

/// What else the graph does outside AgentMux, to be said after the commands: the card says nothing else of where it reaches.
fn also_outside(drone: &DroneDefinition) -> String {
    let mut also = String::new();
    let writes = templates::summarize(&drone.graph).writes_outside;
    if !writes.is_empty() {
        also.push_str(&format!("; it also writes outside AgentMux ({})", writes.join("; ")));
    }
    let credentials = templates::credentials(&drone.graph, None).len();
    if credentials > 0 {
        also.push_str(&format!("; it reads a Vault credential ({credentials} place(s))"));
    }
    if crate::server::drone_agent::kinds(drone).iter().any(|k| k == "drone") {
        also.push_str("; it calls another drone, whose steps are not in this graph");
    }
    also
}

/// The commands the person is shown before they are let run, whole, then what else the graph does outside AgentMux, or
/// `None` for a drone with no step on this computer. Too long to be shown whole is refused: what can't be read can't be
/// let run.
pub(crate) fn notice(drone: &DroneDefinition) -> Result<Option<String>, String> {
    let commands: Vec<String> = run_host::host_steps(&drone.graph)
        .map(|n| run_host::parse(n).map(|spec| format!("{} in {}", Value::from(spec.command), spec.cwd)))
        .collect::<Result<_, _>>()?;
    if commands.is_empty() {
        return Ok(None);
    }
    // The card puts "reaches" before this. A value that starts with "outside" also gets the longer countdown.
    let text = format!("outside AgentMux: this computer runs {}{}", commands.join("; "), also_outside(drone));
    if text.chars().count() > VALUE_MAX {
        return Err(format!(
            "INVALID_ARG: the command(s) on this computer, with what else the drone does outside AgentMux, are too long to be shown to the person whole (at most {VALUE_MAX} characters); put the work in a script and name it"
        ));
    }
    // The card shows the command exactly as it runs.
    if crate::backend::reactive::sanitize::quote_in_system_note(&text) != text {
        return Err(
            "INVALID_ARG: the command(s) on this computer, with what else the drone does outside AgentMux, can't be shown to the person exactly as written (two spaces in a row, or text that reads as an AgentMux marker); put the work in a script and name it"
                .to_string(),
        );
    }
    Ok(Some(text))
}
