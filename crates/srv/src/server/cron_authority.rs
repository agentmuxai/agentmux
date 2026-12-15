// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Who may stop a scheduled job whose agent is gone or is somebody else's (wish #139).
//!
//! An agent may change (pause, resume, delete) only a job it created or owns, or one aimed at it (`cron::may_change_job`).
//! That leaves two jobs nobody could touch: one whose creator and owner were deleted, and one an agent made that its
//! leader wants gone. Two more rules close them, and a third stops the job from outliving its agent:
//!
//! - **a job nobody owns any more** (its creator and its owner are both deleted agents) may be changed by any agent;
//! - **an agent's leader** (the agent named by its seat's `lead`, or that agent's lead, up the chain) may change its jobs;
//! - **deleting an agent pauses its jobs**: those it created, those it owns and those aimed at it. They are paused, not
//!   deleted: the person decides whether to hand one to another agent or to remove it.
//!
//! The person's own window and every request nothing identified were never refused (`cron::may_change_job`).

use crate::backend::storage::cron::CronJob;
use crate::server::caller::Caller;
use crate::server::AppState;

/// The most seats a lead chain is followed up. A loop in the seats ends here, not in a hang.
const LEAD_HOPS: usize = 6;

/// The rule, over what the store knows: does `exists` say an agent is still defined, and `lead_of` names its lead.
pub(crate) fn may_change_by_authority(uid: &str, job: &CronJob, exists: &dyn Fn(&str) -> bool, lead_of: &dyn Fn(&str) -> Option<String>) -> bool {
    if uid.is_empty() {
        return false;
    }
    let mut named: Vec<&str> = [job.created_by_uid.trim(), job.owner_uid()].into_iter().filter(|u| !u.is_empty()).collect();
    named.dedup();
    if !named.is_empty() && named.iter().all(|u| !exists(u)) {
        return true;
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
    let lead_of = |u: &str| state.mstore.agent_seat_get(u).and_then(|s| s.lead);
    may_change_by_authority(uid, job, &exists, &lead_of)
}

/// Pauses every enabled job of the agent (`uid`, and `slug` for a job aimed at it by name). Returns their names.
/// Found by the jobs' own rows, so it works after the definition is gone (and runs only once the delete has succeeded).
pub(crate) fn pause_jobs_of(state: &AppState, uid: &str, slug: &str) -> Vec<String> {
    let Some(store) = crate::server::cron::jobs_store(state) else { return Vec::new() };
    let jobs = match store.cron_list() {
        Ok(jobs) => jobs,
        Err(e) => {
            tracing::warn!(agent = %uid, error = %e, "deleting an agent: its scheduled jobs could not be listed, so none was paused");
            return Vec::new();
        }
    };
    let mut paused = Vec::new();
    for job in jobs.iter().filter(|j| j.enabled && belongs_to(j, uid, slug)) {
        match store.cron_set_enabled(&job.id, false) {
            Ok(true) => {
                state.cron_scheduler.cancel_job(&job.id);
                paused.push(job.name.clone());
            }
            Ok(false) => {}
            Err(e) => tracing::warn!(agent = %uid, job = %job.id, error = %e, "deleting an agent: a scheduled job could not be paused"),
        }
    }
    if !paused.is_empty() {
        tracing::info!(agent = %uid, jobs = paused.len(), "deleting an agent paused its scheduled jobs");
        crate::server::cron::publish_cron_changed(state);
    }
    paused
}

/// Does the job belong to the agent: it made it, owns it, or it is aimed at it?
fn belongs_to(job: &CronJob, uid: &str, slug: &str) -> bool {
    job.created_by_uid == uid
        || job.owner_uid() == uid
        || crate::server::agent_resources::cron_targets(&job.target, &job.target_uid, slug, Some(uid))
}

/// The refusal's wording, for the agent that is told no.
pub(crate) const REFUSED: &str =
    "an agent can change only a scheduled job it created or one aimed at it, or one of an agent it leads, or one whose agents are all deleted";

#[cfg(test)]
#[path = "cron_authority_tests.rs"]
mod tests;
