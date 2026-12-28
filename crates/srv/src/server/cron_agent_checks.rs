// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What an agent's scheduled job that fires a drone has to pass when it is made, edited or turned on.

use super::*;

/// The job-creation refusal. An existing trigger is already saved: the person presses Resume on it.
const ASK_TO_CREATE: &str = "ask the operator to create it from the drone's When to run editor";
const ASK_TO_RESUME: &str = "ask the operator to press Resume on this trigger";

fn for_an_existing_trigger(why: String) -> String {
    why.replace(ASK_TO_CREATE, ASK_TO_RESUME)
}

fn say_resume((status, Json(mut body)): Answer) -> Answer {
    let next = body.get("error").and_then(Value::as_str).map(|error| for_an_existing_trigger(error.to_string()));
    if let Some(next) = next {
        body["error"] = Value::String(next);
    }
    (status, Json(body))
}

/// Refuse a drone job an agent makes or enables when its drone could not run: the drone must be there, start nothing
/// that spends (no Agent or spawn step), and pass the same check an agent's `Drone fire` does. The operator's jobs are
/// unchanged (its turn-on prompt and caps apply). `answered`: someone has already said yes to what its agents cost,
/// because it is on, or the person is the one turning it on. `existing`: the trigger is already saved, so a refusal
/// names Resume rather than creating it again.
pub(super) fn check_agent_drone_job(state: &AppState, who: (&str, &str), def: &JobDefinition, answered: bool, existing: bool) -> Result<(), String> {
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
        Some(why) => {
            let why = if existing { for_an_existing_trigger(why) } else { why };
            Err(format!("{why}. Or leave it off"))
        }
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
        return check_agent_drone_job(state, (job.created_by_uid.as_str(), job.created_by.as_str()), def, answered, true);
    }
    let Action::Drone { drone_id, .. } = &def.action else { return Ok(()) };
    if answered {
        return Ok(());
    }
    let drone = state.id_store.drone_get(drone_id).map_err(|e| format!("the drone could not be read: {e}"))?;
    match drone.and_then(|d| job_caps::no_cost_refusal(state, def, &d.graph, None)) {
        Some(why) => Err(format!("{}. Or leave it off", for_an_existing_trigger(why))),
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
        check_agent_drone_job(state, who, def, job.enabled, true).map_err(|why| bad_request(why))?;
    }
    // A drone's trigger saved off was weighed for nobody, and a one-step drone's edit reads as its step's message, to an
    // agent the job already names. The trigger already exists: the person presses Resume on it.
    if !job.enabled && def.enabled && matches!(JobDefinition::from_job(job).action, Action::Drone { .. }) {
        job_caps::apply_rules(state, &mut def.clone(), None, origin).map_err(say_resume)?;
    }
    Ok(())
}
