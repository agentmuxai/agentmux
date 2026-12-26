// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Who may stop a scheduled job whose agent is gone or is somebody else's (wish #139).
//!
//! An agent may change (pause, resume, delete) only a job it created or owns, or one aimed at it (`cron::may_change_job`).
//! That leaves two jobs nobody could touch: one whose creator and owner were deleted, and one an agent made that its
//! leader wants gone. Two more rules close them, and a third stops the job from outliving its agent:
//!
//! - **a job nobody owns any more** (its creator and its owner are both deleted agents) may be changed by any agent;
//! - **an agent's leader** (the agent named by its seat's `lead`, or that agent's lead, up the chain) may change its jobs,
//!   including a job aimed at an agent it leads;
//! - **a job whose owner or target is retired** may be changed by any agent;
//! - **deleting or retiring an agent pauses its jobs**: those it created, those it owns and those aimed at it, with the
//!   reason recorded on each job (`owner deleted`, `owner retired`). They are paused, not deleted: the person or the
//!   agent's leader decides whether to hand one to another agent or to remove it. Restoring an agent leaves its jobs
//!   paused.
//!
//! The person's own window and every request nothing identified were never refused (`cron::may_change_job`).

use crate::backend::storage::cron::CronJob;
use crate::server::caller::Caller;
use crate::server::AppState;

/// The most seats a lead chain is followed up. A loop in the seats ends here, not in a hang.
const LEAD_HOPS: usize = 6;

/// The rule, over what the store knows: does `exists` say an agent is still defined, `lead_of` names its lead, `retired`
/// says its retirement has finished, and `target_uid` is the resolved UID of the job's target (or `None` when it names no
/// agent on this machine).
pub(crate) fn may_change_by_authority(
    uid: &str,
    job: &CronJob,
    exists: &dyn Fn(&str) -> bool,
    lead_of: &dyn Fn(&str) -> Option<String>,
    retired: &dyn Fn(&str) -> bool,
    target_uid: Option<&str>,
) -> bool {
    if uid.is_empty() {
        return false;
    }
    let owner = job.owner_uid();
    let target = target_uid.map(str::trim).filter(|t| !t.is_empty());
    if (!owner.is_empty() && retired(owner)) || target.is_some_and(|t| retired(t)) {
        return true;
    }
    let mut owners: Vec<&str> = [job.created_by_uid.trim(), owner].into_iter().filter(|u| !u.is_empty()).collect();
    owners.dedup();
    if !owners.is_empty() && owners.iter().all(|u| !exists(u)) {
        return true;
    }
    let mut named = owners.clone();
    if let Some(target) = target {
        if !named.contains(&target) {
            named.push(target);
        }
    }
    named.iter().any(|start| {
        let mut current = (*start).to_string();
        for _ in 0..LEAD_HOPS {
            match lead_of(&current) {
                Some(lead) if lead == uid => return true,
                Some(lead) if !lead.is_empty() => current = lead,
                _ => return false,
            }
        }
        false
    })
}

/// [`may_change_by_authority`] for a request: the caller's agent token against the shared definitions.
pub(crate) fn may_change(state: &AppState, caller: Option<&Caller>, job: &CronJob) -> bool {
    let Some(uid) = caller.and_then(Caller::uid) else { return true };
    // A failed read of the shared definitions is not "deleted": it refuses (counts the agent as there), never opens the job.
    let exists = |u: &str| match state.mstore.agent_def_get_strict(u) {
        Ok(def) => def.is_some(),
        Err(e) => {
            tracing::warn!(agent = %u, error = %e, "a scheduled job's agent could not be looked up, so it counts as defined");
            true
        }
    };
    let lead_of = |u: &str| crate::backend::agent_seat::primary_lead_of(&state.mstore, u);
    let retired = |u: &str| matches!(
        state.id_store.retirement_latest(u),
        Ok(Some(r)) if r.state == crate::backend::storage::agent_retirements::state::RETIRED
    );
    let target = target_uid_of(state, job);
    may_change_by_authority(uid, job, &exists, &lead_of, &retired, target.as_deref())
}

/// The UID of the agent a job targets: carried at authoring time, else resolved by id, slug or name from the definitions.
fn target_uid_of(state: &AppState, job: &CronJob) -> Option<String> {
    let carried = job.target_uid.trim();
    if !carried.is_empty() {
        return Some(carried.to_string());
    }
    let target = job.target.trim();
    if target.is_empty() {
        return None;
    }
    if let Ok(Some(def)) = state.mstore.agent_def_get(target) {
        return Some(def.id);
    }
    state
        .mstore
        .agent_def_list()
        .ok()?
        .into_iter()
        .find(|d| d.slug.eq_ignore_ascii_case(target) || d.name.eq_ignore_ascii_case(target))
        .map(|d| d.id)
}

/// Pauses every enabled job of the agent (`uid`, and `slug` for a job aimed at it by name), recording `reason` on each.
/// Returns their names. Found by the jobs' own rows, so it works after the definition is gone (and runs only once the
/// delete has succeeded) and for a retired agent whose definition stays.
///
/// Not for a copy imported from another channel while the jobs are the machine's queue: they name the agent by its id,
/// which the copy shares with the original, so they are the original's too and keep running. A channel with a work store
/// of its own (a `task dev` build, or one bound to another gateway) has its own jobs, and a copy's are paused like any
/// agent's. Such a channel is handed that one store for both its work and its jobs (`open_work_store`); the machine's
/// queue is two files.
pub(crate) fn pause_jobs_of(state: &AppState, uid: &str, slug: &str, reason: &str) -> Vec<String> {
    let Some(store) = crate::server::cron::jobs_store(state) else { return Vec::new() };
    let machines_queue = !std::sync::Arc::ptr_eq(&store, &state.work_store);
    if machines_queue && state.mstore.agent_def_was_imported(uid) {
        tracing::info!(agent = %uid, "an imported copy's scheduled jobs are left to the original");
        return Vec::new();
    }
    let jobs = match store.cron_list() {
        Ok(jobs) => jobs,
        Err(e) => {
            tracing::warn!(agent = %uid, error = %e, "an agent's scheduled jobs could not be listed, so none was paused");
            return Vec::new();
        }
    };
    let mut paused = Vec::new();
    let mut changed = false;
    for job in jobs.iter().filter(|j| belongs_to(j, uid, slug)) {
        if !job.enabled && job.paused_reason == reason {
            continue;
        }
        match store.cron_pause_with_reason(&job.id, reason) {
            Ok(true) => {
                crate::server::drone_triggers::set_trigger_enabled(state, &job.id, false, reason);
                crate::server::cron::end_waiting_on_pause(state, job);
                if job.enabled {
                    state.cron_scheduler.cancel_job(&job.id);
                    paused.push(job.name.clone());
                }
                changed = true;
            }
            Ok(false) => {}
            Err(e) => tracing::warn!(agent = %uid, job = %job.id, error = %e, "a scheduled job could not be paused"),
        }
    }
    if changed {
        if !paused.is_empty() {
            tracing::info!(agent = %uid, jobs = paused.len(), reason = %reason, "an agent's scheduled jobs were paused");
        }
        crate::server::cron::publish_cron_changed(state);
    }
    paused
}

/// The agent's jobs paused with a reason on them, as `(id, name, reason)`: what a restore should say stays paused.
pub(crate) fn paused_jobs_of(state: &AppState, uid: &str, slug: &str) -> Vec<(String, String, String)> {
    let Some(store) = crate::server::cron::jobs_store(state) else { return Vec::new() };
    match store.cron_list() {
        Ok(jobs) => jobs
            .into_iter()
            .filter(|j| !j.enabled && !j.paused_reason.is_empty() && belongs_to(j, uid, slug))
            .map(|j| (j.id, j.name, j.paused_reason))
            .collect(),
        Err(e) => {
            tracing::warn!(agent = %uid, error = %e, "an agent's paused scheduled jobs could not be listed");
            Vec::new()
        }
    }
}

/// Does the job belong to the agent: it made it, owns it, or it is aimed at it?
fn belongs_to(job: &CronJob, uid: &str, slug: &str) -> bool {
    job.created_by_uid == uid
        || job.owner_uid() == uid
        || crate::server::agent_resources::cron_targets(&job.target, &job.target_uid, slug, Some(uid))
}

/// The refusal's wording, for the agent that is told no.
pub(crate) const REFUSED: &str =
    "an agent can change only a scheduled job it created or one aimed at it, or one of an agent it leads or that is retired, or one whose agents are all deleted";

#[cfg(test)]
#[path = "cron_authority_tests.rs"]
mod tests;
