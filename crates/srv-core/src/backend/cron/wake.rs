// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A schedule's wait, and what becomes of the slots the computer slept through.
//!
//! A tokio timer stands still while the computer sleeps, so one long sleep to the next slot ends late by the time
//! asleep. The wait goes in short steps against the wall clock instead.
//!
//! A slot that passed meanwhile is a missed one, as if AgentMux had been off: the job's catch-up policy decides
//! (docs/specs/SPEC_JOBS_AND_TEMPLATES_2026_10_24.md §3.2).

use std::sync::Arc;
use std::time::Duration;

use agentmux_common::time::now_ms;

use super::schedule::JobSchedule;
use super::{is_expired_by_age, CronScheduler, Missed, Slot, MISSED_SLOTS_CAP, ONCE_LATE_LIMIT_MS};
use crate::backend::jobs::{self, definition::trigger_kind};
use crate::backend::storage::cron::CronJob;
use crate::backend::storage::job_runs::reason;

/// The longest a wait goes without a look at the wall clock.
const STEP_MS: i64 = 30_000;

/// A slot this late still fires as scheduled: a busy computer or a short sleep, not a missed run.
const LATE_GRACE_MS: i64 = 3 * 60_000;

/// How far ahead of now the last slot may be and still count: a clock set back by more had been wrong, and holding on
/// would stop the schedule until that time comes round again.
const SET_BACK_MAX_MS: i64 = 24 * 60 * 60_000;

/// Where to look for the next slot from. After `last_slot`, so a clock set back doesn't come to it twice, and no
/// further back than `jitter`, so slots that passed during a long fire don't follow in a burst.
pub(super) fn look_from(last_slot: Option<i64>, now_ms: i64, jitter: i64) -> i64 {
    match last_slot.filter(|l| l - now_ms <= SET_BACK_MAX_MS) {
        Some(last) => last.max(now_ms - jitter),
        None => now_ms,
    }
}

/// Wait until `clock` (ms epoch) reads `due_ms`.
pub(super) async fn until(due_ms: i64, clock: impl Fn() -> i64) {
    loop {
        let left = due_ms - clock();
        if left <= 0 {
            return;
        }
        tokio::time::sleep(Duration::from_millis(left.min(STEP_MS) as u64)).await;
    }
}

/// What a wait for a slot found when it ended.
#[derive(Debug, PartialEq, Eq)]
enum Woke {
    /// `slot_ms` fires as scheduled; `earlier`, as `(first, count)`, were slept through before it.
    Fire { slot_ms: i64, earlier: Option<(i64, i64)> },
    /// Every slot up to now was slept through.
    Missed(Missed),
}

/// The wait for `slot_ms` (fired `jitter` ms after it) ended at `now_ms`.
fn woke(schedule: &JobSchedule, slot_ms: i64, jitter: i64, now_ms: i64) -> Woke {
    let in_time = |slot: i64| now_ms - (slot + jitter) <= LATE_GRACE_MS;
    // A one-time job has no later slot to run at: it runs late, as after a start of AgentMux, if it was due within the last day.
    let once_late = matches!(schedule, JobSchedule::Once { .. }) && now_ms - slot_ms <= ONCE_LATE_LIMIT_MS;
    if in_time(slot_ms) || once_late {
        return Woke::Fire { slot_ms, earlier: None };
    }
    match jobs::missed_slots(schedule, slot_ms - 1, now_ms, MISSED_SLOTS_CAP) {
        Some((newest_ms, earlier)) if in_time(newest_ms) => Woke::Fire { slot_ms: newest_ms, earlier },
        Some((newest_ms, earlier)) => Woke::Missed(Missed { newest_ms, earlier }),
        None => Woke::Fire { slot_ms, earlier: None },
    }
}

impl CronScheduler {
    /// Apply `job`'s catch-up policy to missed slots: `latest` fires the newest one now, `skip` leaves every one in the
    /// collapsed skip row, with `why` they were missed. A one-time job has no later slot to make up for a missed one: it runs
    /// late, if it was due within the last day. Past its age limit a job runs nothing: its newest missed slot is counted with
    /// the others. True when a fire was delivered.
    pub(super) async fn catch_up(self: &Arc<Self>, job: &CronJob, missed: Missed, why: &'static str) -> bool {
        let once_late = job.trigger_kind == trigger_kind::ONCE && now_ms() - missed.newest_ms <= ONCE_LATE_LIMIT_MS;
        let expired = is_expired_by_age(job.created_at, job.max_age_secs, now_ms().div_euclid(1000));
        let latest = (job.catch_up == jobs::CATCH_UP_LATEST || once_late) && !expired;
        let skipped = match (latest, missed.earlier) {
            (true, earlier) => earlier,
            (false, Some((first, n))) => Some((first, n + 1)),
            (false, None) => Some((missed.newest_ms, 1)),
        };
        self.record_missed(job, skipped, why).await;
        // FIRE_ONCE_NOW, before the next sleep, so the catch-up counts toward max_fires only when it was delivered.
        latest && self.fire_whole(job, Slot::CatchUp(missed.newest_ms)).await.outcome.is_some_and(|o| o.delivered())
    }

    async fn record_missed(&self, job: &CronJob, slots: Option<(i64, i64)>, why: &'static str) {
        if let (Some(runs), Some((first, n))) = (self.runs(), slots) {
            let (runs, job) = (Arc::clone(runs), job.clone());
            let _ = tokio::task::spawn_blocking(move || runs.record_missed(&job, first, n, why)).await;
        }
    }

    /// The wait for `slot_ms` ended at `now`: fire it, or what the computer slept through as the job's policy says.
    /// Returns the last slot dealt with, and whether a fire was delivered.
    pub(super) async fn fire_after_wait(self: &Arc<Self>, job: &CronJob, schedule: &JobSchedule, slot_ms: i64, jitter: i64, now: i64) -> (i64, bool) {
        let expired_at = |ms: i64| is_expired_by_age(job.created_at, job.max_age_secs, ms.div_euclid(1000));
        let due = match woke(schedule, slot_ms, jitter, now) {
            // The scheduler disables an expired job when it looks for the next slot.
            Woke::Missed(m) => return (m.newest_ms, !expired_at(now) && self.catch_up(job, m, reason::COMPUTER_ASLEEP).await),
            Woke::Fire { slot_ms: due, earlier } => {
                self.record_missed(job, earlier, reason::COMPUTER_ASLEEP).await;
                due
            }
        };
        if due != slot_ms {
            if expired_at(due) {
                return (due, false);
            }
            until(due + jitter, now_ms).await;
        }
        (due, self.fire_whole(job, Slot::Scheduled(due)).await.outcome.is_some_and(|o| o.delivered()))
    }
}

#[cfg(test)]
#[path = "wake_tests.rs"]
mod tests;
