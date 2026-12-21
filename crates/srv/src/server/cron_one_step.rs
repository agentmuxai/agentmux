// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! Helpers for the Schedule entries that are one-step drones (a message, task or spawn action made into a drone).

use axum::http::StatusCode;
use axum::response::Json;
use serde_json::{json, Value};

use crate::backend::jobs::definition::JobDefinition;
use crate::backend::storage::cron::CronJob;
use crate::backend::storage::drone_store::DroneStore;

use super::AppState;

/// Whether `job` is a spawn job, or the one-step Spawn drone a spawn job became. It starts workers that spend, so the
/// host-only rules keep applying to the old Schedule id after the conversion.
pub(crate) fn one_step_spawn_job(state: &AppState, job: &CronJob) -> bool {
    if job.action_kind == "spawn" {
        return true;
    }
    let Some(id) = job.action.get("drone_id").and_then(Value::as_str).filter(|s| !s.is_empty()) else {
        return false;
    };
    state.id_store.drone_get(id).ok().flatten().is_some_and(|d| {
        d.graph.nodes.len() == 2
            && d.graph
                .nodes
                .iter()
                .any(|n| n.id == "act" && n.data.get("kind").and_then(Value::as_str) == Some("spawn"))
    })
}

/// A one-step prompt or task drone (the shape Schedule create makes for a message/task): a container agent may keep
/// scheduling it, as it did when those were message/task jobs; everything else with an action is host work.
pub(crate) fn one_step_prompt_or_task(state: &AppState, drone_id: &str) -> bool {
    let Some(drone) = state.id_store.drone_get(drone_id).ok().flatten() else { return false };
    let mut steps = drone.graph.nodes.iter().filter(|n| !matches!(n.data.get("kind").and_then(Value::as_str), Some("response" | "variables")));
    let first = steps.next().and_then(|n| n.data.get("kind").and_then(Value::as_str));
    matches!(first, Some("message" | "task")) && steps.next().is_none()
}

/// Whether a job is one a container agent can't run now or have scheduled: a spawn, or a Drone except the one-step
/// prompt/task drone a Schedule prompt or task create makes.
pub(crate) fn starts_on_the_host(state: &AppState, job: &CronJob) -> bool {
    match job.action_kind.as_str() {
        "spawn" => true,
        "drone" => !job
            .action
            .get("drone_id")
            .and_then(Value::as_str)
            .is_some_and(|id| one_step_prompt_or_task(state, id)),
        _ => false,
    }
}

pub(crate) fn patch_before_definition(state: &AppState, job: &CronJob, one_step: bool) -> JobDefinition {
    let mut before = JobDefinition::from_job(job);
    if one_step {
        before.action = super::job_caps::job_action(state, job);
    }
    before
}

pub(crate) fn patch_targets_one_step_drone(state: &AppState, job: &CronJob) -> Option<String> {
    (job.action_kind == crate::backend::jobs::definition::action_kind::DRONE)
        .then(|| job.action.get("drone_id").and_then(Value::as_str).unwrap_or("").to_string())
        .filter(|id| !id.is_empty() && one_step_prompt_or_task(state, id))
}

pub(crate) fn sync_patched_one_step_graph(
    state: &AppState,
    job: &CronJob,
    edited: &mut CronJob,
    drone_id: &str,
) -> Result<(), (StatusCode, Json<Value>)> {
    let Some(mut drone) = state.id_store.drone_get(drone_id).map_err(|e| format!("drone: {e}")).ok().flatten() else {
        return Err((StatusCode::BAD_REQUEST, Json(json!({"error": "this job's one-step drone is missing"}))));
    };
    drone.graph = crate::drone::types::one_step_graph(edited);
    if let Err(e) = crate::server::drone_handlers::upsert_drone_as(state, drone, &edited.last_written_by) {
        let (status, message) = match e.strip_prefix("FORBIDDEN: ") {
            Some(rest) => (StatusCode::FORBIDDEN, rest.to_string()),
            None => (StatusCode::BAD_REQUEST, e),
        };
        return Err((status, Json(json!({"error": message}))));
    }
    edited.action = job.action.clone();
    edited.action_kind = job.action_kind.clone();
    Ok(())
}
