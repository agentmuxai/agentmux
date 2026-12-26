// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What an agent's scheduled job that fires a drone has to pass when it is made, edited or turned on.

use super::*;

/// Refuse a drone job an agent makes or enables when its drone could not run: the drone must be there, start nothing
/// that spends (no Agent or spawn step), and pass the same check an agent's `Drone fire` does. The operator's jobs are
/// unchanged (its turn-on prompt and caps apply). `answered`: someone has already said yes to what its agents cost,
/// because it is on, or the person is the one turning it on.
pub(super) fn check_agent_drone_job(state: &AppState, who: (&str, &str), def: &JobDefinition, answered: bool) -> Result<(), String> {
    use crate::backend::storage::drone_store::DroneStore;
    if !def.enabled {
        return Ok(());
    }
    let Action::Drone { drone_id, .. } = &def.action else { return Ok(()) };
    let drone = state
        .id_store
        .drone_get(drone_id)
        .map_err(|e| format!("the drone could not be read: {e}"))?
        .ok_or_else(|| format!("no drone {drone_id:?} on this computer (Drone list gives the ids)"))?;
    if let Some(why) = crate::server::drone_agent::job_check(state, who, &drone) {
        return Err(why);
    }
    // Turning it on needs the person when a step's agent reports no cost.
    match (!answered).then(|| job_caps::no_cost_refusal(state, def, &drone.graph, None)).flatten() {
        Some(why) => Err(format!("{why}. Or leave it off")),
        None => Ok(()),
    }
}

/// What a Resume of `job` has to pass. An agent-made drone job passes the whole of [`check_agent_drone_job`]. For a drone
/// job anyone else made, an agent turning on one that is off is still asked what its agents cost. The person's own Resume
/// is the yes a trigger on such a provider waits for.
pub(super) fn check_turn_on(state: &AppState, job: &CronJob, def: &JobDefinition, origin: Origin) -> Result<(), String> {
    use crate::backend::storage::drone_store::DroneStore;
    let answered = job.enabled || origin.from_host;
    if !crate::server::job_actions::operator_made(job) {
        return check_agent_drone_job(state, (job.created_by_uid.as_str(), job.created_by.as_str()), def, answered);
    }
    let Action::Drone { drone_id, .. } = &def.action else { return Ok(()) };
    if answered {
        return Ok(());
    }
    let drone = state.id_store.drone_get(drone_id).map_err(|e| format!("the drone could not be read: {e}"))?;
    match drone.and_then(|d| job_caps::no_cost_refusal(state, def, &d.graph, None)) {
        Some(why) => Err(format!("{why}. Or leave it off")),
        None => Ok(()),
    }
}

/// What an agent's edit of `job` into `def` has to pass when it changes what the job does or turns it on.
pub(super) fn check_agents_edit(
    state: &AppState,
    who: (&str, &str),
    job: &CronJob,
    def: &JobDefinition,
    fields: &serde_json::Map<String, Value>,
    origin: Origin,
) -> Result<(), Answer> {
    if fields.contains_key("action") || fields.contains_key("trigger") || fields.get("enabled").and_then(Value::as_bool) == Some(true) {
        check_agent_drone_job(state, who, def, job.enabled).map_err(|why| bad_request(why))?;
    }
    // A drone's trigger saved off was weighed for nobody, and a one-step drone's edit reads as its step's message, to an
    // agent the job already names: turning it on is asked as for a new job.
    if !job.enabled && def.enabled && matches!(JobDefinition::from_job(job).action, Action::Drone { .. }) {
        job_caps::apply_rules(state, &mut def.clone(), None, origin)?;
    }
    Ok(())
}
