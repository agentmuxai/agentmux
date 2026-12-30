// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What one pass over the pending fires makes of each: whether it is over, and whether a run waiting after a refused
//! turn (`jobs::refused`) is sent now.

use super::{is_expired_by_age, CronScheduler, ONCE_LATE_LIMIT_MS};
use crate::backend::jobs::refused::{not_finished, REFUSED_WAIT};
use crate::backend::jobs::{self, RunLedger};
use crate::backend::storage::cron::CronJob;
use crate::backend::storage::job_runs::JobRun;

impl CronScheduler {
    /// Whether a fire waiting for its agent is over: its time passed, or its job no longer wants it.
    pub(super) fn pending_fire_over(&self, job: Option<&CronJob>, scheduled_for_ms: Option<i64>, now: i64) -> bool {
        match (job, scheduled_for_ms) {
            // No later slot ends a one-time job's fire, and being switched off once fired isn't a pause: a day does,
            // or its age limit.
            (Some(job), Some(slot)) if job.trigger_kind == crate::backend::jobs::definition::trigger_kind::ONCE => {
                now - slot > ONCE_LATE_LIMIT_MS
                    || is_expired_by_age(job.created_at, job.max_age_secs, now / 1000)
                    || jobs::policy::once_retimed(job, Some(slot))
            }
            (Some(job), Some(slot)) => {
                // A pause ends it at once; an age bound only once passed;
                // max_fires reached means it may not fire at all.
                let stopped = !job.enabled && !self.within_age_bound(job, now);
                let at_max = job.max_fires.is_some_and(|max| job.fire_count >= max);
                stopped || at_max || jobs::next_slot_after(job, slot).is_none_or(|next| next <= now)
            }
            _ => true,
        }
    }

    /// `true` to send it now. One that can no longer be sent is ended, saying why.
    pub(super) fn refused_run_is_due(&self, runs: &RunLedger, job: Option<&CronJob>, run: &JobRun, now: i64) -> bool {
        let Some(job) = job else {
            runs.end_refused(&run.id, "not sent again: the schedule was deleted");
            return false;
        };
        let once = job.trigger_kind == jobs::definition::trigger_kind::ONCE;
        let next = run.scheduled_for_ms.and_then(|slot| jobs::next_slot_after(job, slot));
        // Whether a later fire will take this one's place: none after the last of a limited number, or when the age
        // limit comes first.
        let spent = job.max_fires.is_some_and(|max| job.fire_count >= max);
        let followed = !spent && next.is_some_and(|at| !is_expired_by_age(job.created_at, job.max_age_secs, at / 1000));
        // A run nothing replaces waits a day. Its schedule may be off for having no more to fire; a person's pause ends
        // it at the pause (`jobs::refused`).
        let alone = run.trigger == jobs::TRIGGER_MANUAL || once || !followed;
        let over = if once && is_expired_by_age(job.created_at, job.max_age_secs, now / 1000) {
            Some(not_finished(run))
        } else if !alone && !job.enabled && !self.within_age_bound(job, now) {
            Some("not sent again: the schedule is off".to_string())
        } else if jobs::policy::once_retimed(job, run.scheduled_for_ms) {
            Some("not sent again: the schedule was given another time".to_string())
        } else {
            let past = if alone {
                // From the first fire: each try starts the run anew.
                now - run.links["waited_since_ms"].as_i64().unwrap_or(run.started_at_ms) > ONCE_LATE_LIMIT_MS
            } else {
                next.is_some_and(|at| at <= now)
            };
            past.then(|| not_finished(run))
        };
        if let Some(why) = over {
            runs.end_refused(&run.id, &why);
            return false;
        }
        run.links[REFUSED_WAIT]["not_before_ms"].as_i64().is_none_or(|at| at <= now)
    }
}
