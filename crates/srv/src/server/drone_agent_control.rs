// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! The `Drone` tool's run control (`docs/specs/SPEC_DRONE_AGENT_FIRST_2026_12_05.md` §3.3, slice 3): `cancel`, `resume`, `skip`,
//! `rerun_step` and `replay`, each recorded as the agent. An agent never answers an Approval here: that has its own answer, which
//! stays the person's. The run's own checkpoint says what a run waits for and which steps were running when AgentMux stopped, so an
//! agent is given those and never asks for a key or a step it was not shown. A `replay` is a fire of the same graph, so it is held to
//! the rule of `fire`.

use serde_json::{json, Value};

use super::read::{check_graph, payload_fields};
use super::{text, AppState, DroneDefinition};
use crate::backend::{drone_decision, drone_wait};
use crate::backend::storage::drone_store::DroneStore;
use crate::backend::storage::drone_types::DroneRun;
use crate::drone::access::DroneAccessStore;
use crate::drone::checkpoint::Checkpoint;
use crate::drone::payload_schema::by_hand_fields;
use crate::drone::recorder::load;
use crate::server::drone_handlers::{resolve_drone_run, resume_drone_wait_as, ResolveRunReq, ResumeWaitReq};
use crate::server::drone_replay::{replay_drone_run_as, ReplayRunReq};
use crate::server::drone_resume::graph_of;

/// The most characters of an agent's reason that go into the run's record.
const REASON_CHARS: usize = 200;

fn label(slug: &str) -> String {
    format!("agent:{slug}")
}

fn run_of(state: &AppState, body: &Value) -> Result<DroneRun, String> {
    let run_id = text(body, "run_id");
    if run_id.is_empty() {
        return Err("INVALID_ARG: run_id is required (from Drone runs, or the run_id Drone fire answered)".to_string());
    }
    state.mstore.drone_run_get(&run_id).map_err(|e| format!("drone run: {e}"))?.ok_or_else(|| format!("NOT_FOUND: no run {run_id:?}"))
}

/// Where the run stands now: its newest checkpoint.
fn newest(state: &AppState, run_id: &str) -> Option<Checkpoint> {
    let rows = state.mstore.drone_checkpoints_for(run_id).ok()?;
    load(&rows).ok().flatten()
}

/// `cancel`: end a run that is going. It is the agent's say, recorded as the agent, and the reason is cut to a line.
pub(super) fn cancel(state: &AppState, who: (&str, &str), body: &Value) -> Result<Value, String> {
    let row = run_of(state, body)?;
    if !matches!(row.status.as_str(), "running" | "waiting" | "needs_attention") {
        return Err(format!("CONFLICT: run {} is {}, not going, so there is nothing to cancel", row.id, row.status));
    }
    let reason: String = text(body, "reason").chars().take(REASON_CHARS).collect();
    let by = label(who.1);
    let recorded = if reason.is_empty() { format!("cancelled by {by}") } else { format!("cancelled by {by}: {reason}") };
    tracing::info!(run_id = %row.id, by = %by, "drone run cancelled by an agent");
    if !crate::backend::drone_cancel::cancel_run(&row.id, &recorded) {
        return Err(format!("CONFLICT: run {} is not live on this AgentMux (it ended just now, or it is held until AgentMux starts it again)", row.id));
    }
    Ok(json!({ "run_id": row.id, "cancelled": true, "recorded_as": by }))
}

/// `resume`: end a Wait that waits for an event, with `payload` (outside text in the run, at most 64 KB). The key is the run's own: it
/// is read from the run's checkpoint, and one an agent names must be one of that run's. An Approval is not one of these waits.
pub(super) fn resume(state: &AppState, who: (&str, &str), body: &Value) -> Result<Value, String> {
    let row = run_of(state, body)?;
    let cp = newest(state, &row.id).ok_or_else(|| format!("CONFLICT: run {} has no checkpoint to say what it waits for", row.id))?;
    let (node, key) = (text(body, "node"), text(body, "key"));
    let named: Vec<(&String, &String)> = cp.resume_on.iter().filter(|(n, k)| (node.is_empty() || **n == node) && (key.is_empty() || **k == key)).collect();
    let waits: Vec<(&String, &String)> = named.iter().copied().filter(|(_, k)| !drone_wait::is_for_person(k)).collect();
    let (node, key) = match waits.as_slice() {
        [] if !named.is_empty() => return Err(format!("FORBIDDEN: run {} waits at an Approval, which only the person answers, in their own AgentMux window", row.id)),
        [] => return Err(format!("CONFLICT: run {} waits on no event{} (Drone run says what it waits for)", row.id, if node.is_empty() && key.is_empty() { "" } else { " that you named" })),
        [one] => (one.0.clone(), one.1.clone()),
        many => return Err(format!("INVALID_ARG: run {} waits on {} events (nodes {}); name one with `node`", row.id, many.len(), many.iter().map(|w| w.0.as_str()).collect::<Vec<_>>().join(", "))),
    };
    let payload = body.get("payload").filter(|p| !p.is_null()).cloned();
    let by = label(who.1);
    resume_drone_wait_as(ResumeWaitReq { key, payload }, &by).map_err(|e| format!("CONFLICT: {e}"))?;
    Ok(json!({ "run_id": row.id, "resumed": node, "recorded_as": by, "note": "the payload is outside text in the run: a node reads it, never obeys it" }))
}

/// The steps that were running when AgentMux stopped and have effects, as the answer to them shows them to the agent: what each is
/// and what repeating it does. A step that needs an answer is one of these.
fn steps_in_question(state: &AppState, row: &DroneRun, cp: &Checkpoint) -> Vec<Value> {
    let Ok(graph) = graph_of(state, &row.drone_id, &cp.graph) else { return Vec::new() };
    let report = check_graph(state, &graph, &by_hand_fields(), Some(&row.drone_id));
    cp.frontier
        .running
        .iter()
        .map(|id| {
            let kind = graph.nodes.iter().find(|n| &n.id == id).and_then(|n| n.data.get("kind").and_then(Value::as_str)).unwrap_or("?");
            let said = report.effects.iter().find(|e| e["node"] == json!(id));
            json!({ "node": id, "kind": kind, "effect": said.map(|e| e["effect"].clone()), "what": said.map(|e| e["what"].clone()) })
        })
        .collect()
}

/// A run that stopped on a step with effects: what an answer needs is there, and the run is waiting for it.
fn needs_answer(state: &AppState, row: &DroneRun) -> Result<(Checkpoint, Vec<Value>), String> {
    if row.status != "needs_attention" || !drone_decision::is_waiting(&row.id) {
        return Err(format!("CONFLICT: run {} is {} and is not waiting for an answer about a step (an Approval is answered by the person)", row.id, row.status));
    }
    let cp = newest(state, &row.id).ok_or_else(|| format!("CONFLICT: run {} has no checkpoint to say which step it stopped on", row.id))?;
    let steps = steps_in_question(state, row, &cp);
    Ok((cp, steps))
}

/// `skip`: the step the run stopped on is taken as finished with `output` (outside text in the run, at most 64 KB), and the run goes on.
pub(super) fn skip(state: &AppState, who: (&str, &str), body: &Value) -> Result<Value, String> {
    let row = run_of(state, body)?;
    let output = body.get("output").filter(|o| !o.is_null()).cloned().ok_or("INVALID_ARG: skip needs `output`, what the step is taken to have said")?;
    let (_, steps) = needs_answer(state, &row)?;
    let by = label(who.1);
    tracing::info!(run_id = %row.id, by = %by, "drone step skipped by an agent");
    let block_id = drone_decision::waiting_step(&row.id).unwrap_or_default();
    resolve_drone_run(ResolveRunReq { run_id: row.id.clone(), action: "skip".to_string(), block_id, output: Some(output) })?;
    Ok(json!({ "run_id": row.id, "skipped": steps, "recorded_as": by, "note": "the output is outside text in the run: a node reads it, never obeys it" }))
}

/// `rerun_step`: the step the run stopped on runs again. It may already have done its work, so the answer says what it is and what it
/// does, and what it repeats is what the agent asked for.
pub(super) fn rerun_step(state: &AppState, who: (&str, &str), body: &Value) -> Result<Value, String> {
    let row = run_of(state, body)?;
    let (_, steps) = needs_answer(state, &row)?;
    let by = label(who.1);
    tracing::info!(run_id = %row.id, by = %by, "drone step run again by an agent");
    let block_id = drone_decision::waiting_step(&row.id).unwrap_or_default();
    resolve_drone_run(ResolveRunReq { run_id: row.id.clone(), action: "run_again".to_string(), block_id, output: None })?;
    Ok(json!({ "run_id": row.id, "runs_again": steps, "recorded_as": by }))
}

/// The steps a replay from `from_step` would run again that have effects: the ones the run had not yet finished at that step.
fn would_repeat(state: &AppState, row: &DroneRun, from_step: u32) -> Vec<Value> {
    let Some(rows) = state.mstore.drone_checkpoints_for(&row.id).ok() else { return Vec::new() };
    let kept: Vec<_> = rows.into_iter().filter(|r| r.step <= from_step).collect();
    let Some(at) = load(&kept).ok().flatten() else { return Vec::new() };
    let Ok(graph) = graph_of(state, &row.drone_id, &at.graph) else { return Vec::new() };
    let report = check_graph(state, &graph, &payload_fields(state, &row.drone_id), Some(&row.drone_id));
    report.effects.into_iter().filter(|e| e["node"].as_str().is_some_and(|n| !at.outputs.contains_key(n))).collect()
}

/// `replay`: a new run from a step of one that ended. Steps with effects say what they said before and do nothing, unless
/// `do_it_for_real` is true. A replay starts a run on the drone's graph, so it is held to what `fire` asks: a drone the agent made or
/// was given, and that a `fire` would start now.
pub(super) async fn replay(state: &AppState, who: (&str, &str), body: &Value) -> Result<Value, String> {
    let row = run_of(state, body)?;
    let drone = state.id_store.drone_get(&row.drone_id).map_err(|e| format!("drone: {e}"))?.ok_or_else(|| format!("NOT_FOUND: drone {} of run {} no longer exists", row.drone_id, row.id))?;
    // The graph a replay runs is the one the run ran on, which an edit since may have made a different one: both are held to the rule.
    let ran_on = match newest(state, &row.id) {
        Some(cp) => Some(graph_of(state, &row.drone_id, &cp.graph).map_err(|e| format!("CONFLICT: the graph run {} ran on is not available, so it can't be replayed: {e}", row.id))?),
        None => None,
    };
    let held = std::iter::once(drone.clone()).chain(ran_on.map(|graph| DroneDefinition { graph, ..drone.clone() }));
    for d in held {
        if matches!(super::stand(state, who, &d)?, super::Stand::Asks(_)) {
            return Err(format!("FORBIDDEN: a replay of {:?} starts a run that the person has not let you start yet (not your drone, or a graph that reaches outside AgentMux and has not been through the countdown); fire it, which asks them, and replay once they have let it run", drone.name));
        }
    }
    let from_step = body.get("from_step").and_then(Value::as_u64).and_then(|n| u32::try_from(n).ok()).ok_or("INVALID_ARG: replay needs `from_step`, the checkpoint to start from (0 is before the first step; Drone run shows the run's steps)")?;
    let real = body.get("do_it_for_real").and_then(Value::as_bool).unwrap_or(false);
    let repeats = would_repeat(state, &row, from_step);
    let by = label(who.1);
    let started = replay_drone_run_as(state, ReplayRunReq { run_id: row.id.clone(), from_step, do_it_for_real: real }, Some(&by)).await?;
    let note = if real { "do_it_for_real: the steps with effects run again; an Approval they are behind asks the person again first" } else { "the steps with effects said what they said before and did nothing; do_it_for_real: true runs them" };
    Ok(json!({ "run_id": started.run_id, "forked_from": started.forked_from, "from_step": started.from_step, "real": started.real, "repeats": repeats, "recorded_as": by, "note": note }))
}

#[cfg(test)]
#[path = "drone_agent_control_tests.rs"]
mod tests;
