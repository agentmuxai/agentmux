// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! Drone triggers: the drone's "When to run" is saved with the drone (its `triggers` list), and the scheduler's
//! `db_jobs` row per trigger is reconciled from it on every save. A job that only sends a prompt, files a task or
//! starts a worker becomes a one-step drone with one trigger
//! (docs/specs/SPEC_DRONES_OWN_TRIGGERS_RUNS_2026_12_20.md §3 and §5).

use std::collections::HashSet;

use agentmux_common::time::now_ms;

use crate::backend::storage::cron::CronJob;
use crate::backend::storage::drone_store::DroneStore;
use crate::drone::types::{one_step_graph, DroneDefinition, DroneTrigger};
use crate::server::AppState;

/// What the scheduler row and the drone say for a trigger's `enabled` / `paused_reason`.
fn kind_label(kind: &str) -> &str {
    match kind {
        "cron" => "on a schedule",
        "every" => "every interval",
        "once" => "once",
        "manual" => "by hand",
        "event" => "on an event",
        other => other,
    }
}

/// Who is saving, as `(slug, uid)`, for the authorship a trigger does not name. Authorship defaults come from who is
/// saving, never from nothing: an agent is its slug and uid; the operator has neither (a person-made drone or trigger
/// has no owner).
fn saving_agent(state: &AppState, saved_by: &str) -> (String, String) {
    let actor_raw = saved_by.strip_prefix("agent:").unwrap_or(saved_by.trim());
    let actor_is_agent = saved_by.starts_with("agent:")
        || (!actor_raw.is_empty() && !actor_raw.eq_ignore_ascii_case("operator") && !actor_raw.eq_ignore_ascii_case("scheduler"));
    let actor_slug = if actor_is_agent && !actor_raw.is_empty() { actor_raw.to_string() } else { String::new() };
    let actor_uid = if actor_slug.is_empty() {
        String::new()
    } else {
        state
            .mstore
            .agent_def_list()
            .ok()
            .and_then(|defs| defs.into_iter().find(|d| d.slug.eq_ignore_ascii_case(&actor_slug)).map(|d| d.id))
            .unwrap_or_default()
    };
    (actor_slug, actor_uid)
}

/// Fill in ids, names and authorship on `cmd.triggers` and check them, before the drone is stored. `None` triggers
/// (an old caller that did not send the list) keeps the stored triggers. A trigger copied in from another drone (its id
/// already exists elsewhere on a new drone) gets a new id and starts paused, so two drones do not fire the same schedule
/// by accident.
pub(crate) fn normalize(state: &AppState, cmd: &mut DroneDefinition, saved_by: &str) -> Result<(), String> {
    // A person's window is the operator: its display label is never an agent's name or a trigger's creator.
    let saved_by = if saved_by.trim().starts_with("person:") { "operator" } else { saved_by };
    let existing = if cmd.id.is_empty() { None } else { state.id_store.drone_get(&cmd.id).ok().flatten() };
    let existing_triggers: Vec<DroneTrigger> = existing.as_ref().map(|d| d.triggers().to_vec()).unwrap_or_default();
    let mut triggers = match cmd.triggers.take() {
        Some(list) => list,
        None => existing_triggers.clone(),
    };
    let now = now_ms();
    let fresh_drone = existing.is_none();
    let default_timeout = super::job_caps::no_cost_timeout(state, &cmd.graph);
    let (actor_slug, actor_uid) = saving_agent(state, saved_by);
    let mut used_by_other: HashSet<String> = HashSet::new();
    if let Ok(drones) = state.id_store.drone_list() {
        for d in drones {
            if d.id != cmd.id {
                for t in d.triggers() {
                    used_by_other.insert(t.id.clone());
                }
            }
        }
    }
    // Engine rows are not consulted: a row being converted to a one-step drone carries that drone's new trigger id, and
    // the drones' own trigger lists are the ids that must stay unique.
    let mut seen: HashSet<String> = HashSet::new();
    let previous: std::collections::HashMap<&str, &DroneTrigger> =
        existing_triggers.iter().map(|t| (t.id.as_str(), t)).collect();
    for t in triggers.iter_mut() {
        let copied = fresh_drone && !t.id.is_empty() && used_by_other.contains(&t.id);
        if t.id.trim().is_empty() || copied {
            t.id = DroneTrigger::new_id();
        }
        if !seen.insert(t.id.clone()) {
            return Err(format!("INVALID_ARG: two triggers have the same id {:?}", t.id));
        }
        if used_by_other.contains(&t.id) {
            return Err(format!("INVALID_ARG: trigger id {:?} is already used by another drone", t.id));
        }
        if t.name.trim().is_empty() {
            t.name = format!("{} {}", cmd.name.trim(), kind_label(t.kind.as_str()));
        }
        if copied {
            t.enabled = false;
            if t.paused_reason.trim().is_empty() {
                t.paused_reason = "copied (paused)".to_string();
            }
        }
        let was = previous.get(t.id.as_str()).copied();
        fill_authorship(t, was.is_none(), saved_by, (&actor_slug, &actor_uid));
        if t.tz.trim().is_empty() {
            // A trigger that was already there keeps the zone it ran in; a new one that names none runs in the person's.
            t.tz = match was.map(|w| w.tz.trim()) {
                Some("") => "UTC",
                Some(zone) => zone,
                None => crate::backend::person_zone::schedule_zone_name(),
            }
            .to_string();
        }
        let same_definition = fill_timeout(t, was, default_timeout);
        let fresh = was.is_none() || !same_definition;
        // Operational state is not the definition, and a save does not move it in two cases: a trigger sent back as it
        // was, and one that is off and sent as on, however it was edited. Switching a trigger on has its own action,
        // so a draft read before a pause does not undo it.
        if same_definition || (t.enabled && was.is_some_and(|w| !w.enabled)) {
            if let Some(w) = was {
                t.enabled = w.enabled;
                t.paused_reason = w.paused_reason.clone();
            }
        }
        if fresh && was.is_some() {
            t.last_written_by = saved_by.to_string();
        }
        t.validate(&cmd.id, fresh, now)?;
    }
    cmd.triggers = Some(triggers);
    Ok(())
}

/// Who made and last wrote `t`. Authorship is filled in for a trigger that is new here. A stored one keeps what it has:
/// empty is how a person's trigger is recorded, and saving it does not make the saver its owner.
fn fill_authorship(t: &mut DroneTrigger, new_here: bool, saved_by: &str, (actor_slug, actor_uid): (&str, &str)) {
    if t.created_by.trim().starts_with("person:") {
        t.created_by = "operator".to_string();
    }
    if new_here {
        if t.created_by.trim().is_empty() {
            t.created_by = if actor_slug.is_empty() { saved_by.trim().to_string() } else { actor_slug.to_string() };
        }
        if t.created_by_uid.trim().is_empty() && !actor_uid.is_empty() {
            t.created_by_uid = actor_uid.to_string();
        }
        if t.owner.trim().is_empty() && !actor_uid.is_empty() {
            t.owner = actor_uid.to_string();
        }
    }
    if t.last_written_by.trim().starts_with("person:") || t.last_written_by.trim().is_empty() {
        t.last_written_by = saved_by.to_string();
    }
}

/// Gives `t` the drone's default timeout when it names none (`job_caps::no_cost_timeout`), and says whether its
/// definition is the one `was` stored. The stored one is compared with the default too, so filling it in is not a change.
fn fill_timeout(t: &mut DroneTrigger, was: Option<&DroneTrigger>, default_minutes: Option<u32>) -> bool {
    let fill = |t: &mut DroneTrigger| {
        if let Some(minutes) = default_minutes {
            t.policy.timeout_minutes.get_or_insert(minutes);
        }
    };
    fill(t);
    was.is_some_and(|w| {
        let mut w = w.clone();
        fill(&mut w);
        w.revision_value() == t.revision_value()
    })
}

/// The one-step drone of a job that did not run a drone: its first action that is message, task or spawn. The job's row
/// stays as the scheduler row of the new trigger (the trigger id is the old job id), now pointing at the new drone.
pub(crate) fn make_one_step_from_job(state: &AppState, job: &CronJob, saved_by: &str) -> Result<String, String> {
    let graph = one_step_graph(job);
    let now = now_ms();
    let mut trigger = DroneTrigger::from_job(job);
    trigger.name = job.name.clone();
    let drone = DroneDefinition {
        id: String::new(),
        name: job.name.clone(),
        description: String::new(),
        graph,
        viewport: Default::default(),
        triggers: Some(vec![trigger]),
        created_at: now,
        updated_at: now,
    };
    let saved = super::drone_handlers::upsert_drone_as(state, drone, saved_by)?;
    Ok(saved.id)
}

/// Add (or replace) one trigger on a drone from a scheduler row, saving the drone and syncing the row.
pub(crate) fn attach_job_trigger(state: &AppState, drone_id: &str, job: &CronJob) -> Result<(), String> {
    let Some(mut drone) = state.id_store.drone_get(drone_id).map_err(|e| format!("drone: {e}"))? else {
        return Ok(());
    };
    let mut triggers = drone.triggers().to_vec();
    let trigger = DroneTrigger::from_job(job);
    match triggers.iter_mut().find(|t| t.id == trigger.id) {
        Some(t) => *t = trigger,
        None => triggers.push(trigger),
    }
    drone.triggers = Some(triggers);
    let saved_by = if job.last_written_by.trim().is_empty() {
        if job.created_by.trim().is_empty() { "operator" } else { job.created_by.as_str() }
    } else {
        job.last_written_by.as_str()
    };
    super::drone_handlers::upsert_drone_as(state, drone, saved_by)?;
    Ok(())
}

/// The stored trigger of scheduler row `job` now matches the row (an edit through the old job route), or is removed when
/// the row no longer runs a drone. Keeps `db_jobs` and the drone's trigger list in step.
pub(crate) fn sync_row_to_drone(state: &AppState, job: &CronJob) -> Result<(), String> {
    let Some(drone_id) = action_drone_id(job) else { return Ok(()) };
    let Some(mut drone) = state.id_store.drone_get(&drone_id).map_err(|e| format!("drone: {e}"))? else {
        return Ok(());
    };
    let mut triggers = drone.triggers().to_vec();
    let trigger = DroneTrigger::from_job(job);
    match triggers.iter_mut().find(|t| t.id == job.id) {
        Some(t) => *t = trigger,
        None => triggers.push(trigger),
    }
    drone.triggers = Some(triggers);
    super::drone_handlers::upsert_drone_as(state, drone, &job.last_written_by)?;
    Ok(())
}

/// Remove scheduler row `job`'s trigger from its drone, after the row itself was deleted.
pub(crate) fn detach_row_from_drone(state: &AppState, job: &CronJob) -> Result<(), String> {
    let Some(drone_id) = action_drone_id(job) else { return Ok(()) };
    let Some(mut drone) = state.id_store.drone_get(&drone_id).map_err(|e| format!("drone: {e}"))? else {
        return Ok(());
    };
    let before = drone.triggers().len();
    let triggers: Vec<DroneTrigger> = drone.triggers().iter().filter(|t| t.id != job.id).cloned().collect();
    if triggers.len() == before {
        return Ok(());
    }
    drone.triggers = Some(triggers);
    super::drone_handlers::upsert_drone_as(state, drone, &job.last_written_by)?;
    Ok(())
}

fn action_drone_id(job: &CronJob) -> Option<String> {
    if job.action_kind != crate::backend::jobs::definition::action_kind::DRONE {
        return None;
    }
    job.action
        .get("drone_id")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// Write a trigger's operational state (`enabled`, `paused_reason`) into its drone's stored triggers, without a new
/// version: pausing or resuming is not a graph edit.
pub(crate) fn set_trigger_enabled(state: &AppState, trigger_id: &str, enabled: bool, paused_reason: &str) {
    let Some(store) = crate::server::cron::jobs_store(state) else { return };
    let Ok(Some(job)) = store.cron_get(trigger_id) else { return };
    let Some(drone_id) = action_drone_id(&job) else { return };
    if let Err(e) = state.id_store.drone_set_trigger_enabled(&drone_id, trigger_id, enabled, paused_reason) {
        tracing::warn!(trigger_id, drone_id, error = %e, "drone triggers: couldn't record the trigger's enabled state");
    }
}

/// Reconcile the scheduler's `db_jobs` rows with the drone's triggers: one row per trigger (id = trigger id), the
/// runtime state kept, rows that are no longer triggers removed and their schedules cancelled.
pub(crate) fn sync(state: &AppState, drone: &DroneDefinition) -> Result<(), String> {
    let Some(store) = crate::server::cron::jobs_store(state) else { return Ok(()) };
    let existing = store.cron_list().map_err(|e| format!("drone triggers: {e}"))?;
    let now = now_ms();
    let want: HashSet<String> = drone.triggers().iter().map(|t| t.id.clone()).collect();
    let mut changed = false;
    for t in drone.triggers() {
        let found = existing.iter().find(|j| j.id == t.id);
        let job = t.to_cron_job(&drone.id, found, now);
        let mut reschedule = false;
        match found {
            Some(prev) => {
                if prev.name != job.name
                    || prev.expression != job.expression
                    || prev.tz != job.tz
                    || prev.trigger_kind != job.trigger_kind
                    || prev.action_kind != job.action_kind
                    || prev.action != job.action
                    || prev.enabled != job.enabled
                    || prev.paused_reason != job.paused_reason
                    || prev.policy != job.policy
                    || prev.trigger_event != job.trigger_event
                    || prev.every_secs != job.every_secs
                    || prev.once_at_ms != job.once_at_ms
                    || prev.max_fires != job.max_fires
                    || prev.max_age_secs != job.max_age_secs
                    || prev.catch_up != job.catch_up
                    || prev.owner != job.owner
                    || prev.template != job.template
                    || prev.params != job.params
                    || prev.outputs != job.outputs
                    || prev.secrets != job.secrets
                {
                    store.cron_update_definition(&job).map_err(|e| format!("drone triggers: {e}"))?;
                    changed = true;
                    reschedule = true;
                }
                if prev.enabled && !job.enabled {
                    super::cron::end_waiting_on_pause(state, &job);
                }
            }
            None => {
                store.cron_create(&job).map_err(|e| format!("drone triggers: {e}"))?;
                changed = true;
                reschedule = true;
            }
        }
        // Reschedule only a new/changed trigger or one with no live timer: rescheduling an unchanged trigger would
        // cancel a fire already sleeping through its jitter and drop that slot. A disabled trigger's timer is cancelled.
        if job.enabled {
            if reschedule || !state.cron_scheduler.is_scheduled(&job.id) {
                state.cron_scheduler.schedule_job(&job);
            }
        } else {
            state.cron_scheduler.cancel_job(&job.id);
        }
    }
    for job in existing.iter().filter(|j| action_drone_id(j).as_deref() == Some(drone.id.as_str())) {
        if !want.contains(&job.id) {
            store.cron_delete(&job.id).map_err(|e| format!("drone triggers: {e}"))?;
            state.cron_scheduler.cancel_job(&job.id);
            changed = true;
        }
    }
    if changed {
        publish_cron_changed(state);
    }
    Ok(())
}

/// A drone is gone: stop and delete its trigger rows (their runs stay in the ledger).
pub(crate) fn remove_for_drone(state: &AppState, drone_id: &str) {
    let Some(store) = crate::server::cron::jobs_store(state) else { return };
    let Ok(jobs) = store.cron_list() else { return };
    let mut changed = false;
    for job in jobs.into_iter().filter(|j| action_drone_id(j).as_deref() == Some(drone_id)) {
        state.cron_scheduler.cancel_job(&job.id);
        // Said on its open runs first: with the job's row gone, one waiting with its message would read as paused.
        if let Some(ledger) = state.cron_scheduler.runs() {
            let runs = ledger.store().job_runs_for_job(&job.id, 100, None).unwrap_or_default();
            for run in runs.iter().filter(|run| run.ended_at_ms.is_none()) {
                if let Err(e) = ledger.store().job_run_add_links(&run.id, &serde_json::json!({ "drone_deleted": true })) {
                    tracing::warn!(run_id = %run.id, error = %e, "drone triggers: couldn't note the deletion on a run");
                }
            }
        }
        match store.cron_delete(&job.id) {
            Ok(_) => changed = true,
            Err(e) => tracing::warn!(trigger_id = %job.id, error = %e, "drone triggers: couldn't remove a deleted drone's trigger row"),
        }
    }
    if changed {
        publish_cron_changed(state);
    }
}

/// The revision of a drone including its triggers (for callers that only hold the definition).
fn publish_cron_changed(state: &AppState) {
    state.broker.publish_event::<crate::backend::mps_events::CronChanged>(&(), vec![], 0);
}

#[cfg(test)]
#[path = "drone_triggers_tests.rs"]
mod tests;
