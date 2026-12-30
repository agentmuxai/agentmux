// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A run whose message is held for its agent, which can't take it now: its controller is not there yet, it is signed
//! out or out of quota, or its model API is offline. The run stays `pending` with reason `held` under the message's id,
//! which is its own. No later slot or event sends a copy while it waits (`admit_cron`, `admit_event`), and it ends with the message: `running`
//! when the message lands, `missed` when the hold drops it.
//!
//! The end is read from the store, so a run is not left waiting when AgentMux ends between a delivery and this record.

use std::sync::Mutex;

use agentmux_common::time::{now_ms, now_secs};

use super::RunLedger;
use crate::backend::storage::cron::CronJob;
use crate::backend::storage::StoreError;

/// Set in a run's links when its message went from the hold: its Drone run only held it, and says nothing of how it went.
pub const SENT_FROM_HOLD: &str = "sent_from_hold";
use crate::backend::storage::jekt_seen::HeldFate;
use crate::backend::storage::job_runs::{reason, state, JobRun};

/// How long before a landing is heard of its turn may have opened, when the delivery's start isn't known.
const TURN_MAY_PRECEDE_MS: i64 = 2_000;

/// Runs start and end their wait one at a time: a job keeps one waiting copy, and each wait is ended once.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

impl RunLedger {
    /// Run `run_id`, when it waits for its held message.
    fn held_run(&self, run_id: &str) -> Option<JobRun> {
        let run = self.store.job_run_get(run_id).ok().flatten()?;
        (run.state == state::PENDING && run.reason == reason::HELD && run.ended_at_ms.is_none()).then_some(run)
    }

    /// Record that run `run_id`'s message was held. A job keeps one copy waiting: while another of its runs waits,
    /// this one's message is taken back and the run is skipped (`overlap`), unless a person asked for it or it has
    /// landed already. Runs admitted before the first of them was held meet the rule here.
    pub(super) fn record_held(&self, run_id: &str, now: i64) -> Result<(), StoreError> {
        let _one_at_a_time = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        let Some(run) = self.store.job_run_get(run_id)? else { return Ok(()) };
        let extra = run.trigger != super::TRIGGER_MANUAL && self.store.job_run_held_waiting(&run.job_id)? && self.held_ended(&run) != Some(true);
        if !extra {
            return self.store.job_run_set_undelivered(run_id, state::PENDING, reason::HELD, now).map(drop);
        }
        if let Some(Err(e)) = self.mstore.as_ref().map(|m| m.jekt_held_delete_unread(run_id)) {
            tracing::warn!(run_id, error = %e, "jobs: couldn't take back a second held copy");
        }
        self.store.job_run_skip(run_id, reason::OVERLAP, 1, now).map(drop)
    }

    /// What became of the message `run` waits for. `None` while it is still held, or when that can't be read;
    /// otherwise whether it landed.
    pub fn held_ended(&self, run: &JobRun) -> Option<bool> {
        match self.mstore.as_ref()?.jekt_held_fate(&run.id, now_secs()) {
            Ok(HeldFate::Waiting) => None,
            Ok(HeldFate::Landed) => Some(true),
            Ok(HeldFate::Gone) => Some(false),
            Err(e) => {
                tracing::warn!(run_id = %run.id, error = %e, "jobs: couldn't read what became of a held message");
                None
            }
        }
    }

    /// Take back what `job` holds for a time it no longer has: a one-time job given another time would find its old
    /// message waiting, and send nothing at the new one.
    pub(super) fn withdraw_retimed(&self, job: &CronJob) {
        for run in self.waiting_here() {
            if run.job_id == job.id && run.reason == reason::HELD && super::policy::once_retimed(job, run.scheduled_for_ms) {
                self.held_withdraw(&run.id, reason::EXPIRED);
            }
        }
    }

    /// Take back the held message of run `run_id`: the run ends with `why`, neither sent nor counted as missed.
    pub(crate) fn held_withdraw(&self, run_id: &str, why: &str) {
        if let Some(Err(e)) = self.mstore.as_ref().map(|m| m.jekt_held_delete_unread(run_id)) {
            tracing::warn!(run_id, error = %e, "jobs: couldn't withdraw a held message");
        }
        if let Err(e) = self.store.job_run_end_one_pending(run_id, why, now_ms()) {
            tracing::warn!(run_id, error = %e, "jobs: couldn't end a withdrawn run");
        }
        self.run_changed(run_id);
    }

    /// End run `run_id`'s wait: its message reached the agent on the block named (empty when that isn't known), and the
    /// run is running from `delivery_started_ms` (0 when not known), so a turn that ended before the delivery isn't
    /// taken for its own; or `None`, the message was dropped. Answers the run as it waited, to the one caller that
    /// ended it.
    pub fn end_held(&self, run_id: &str, landed_on: Option<&str>, delivery_started_ms: i64) -> Option<JobRun> {
        let _one_at_a_time = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        let run = self.held_run(run_id)?;
        match landed_on {
            Some(block_id) => {
                if let Err(e) = self.store.job_run_add_links(&run.id, &serde_json::json!({ SENT_FROM_HOLD: true })) {
                    tracing::warn!(run_id = %run.id, error = %e, "jobs: couldn't mark a run as sent from the hold");
                }
                let from = if delivery_started_ms > 0 { delivery_started_ms } else { now_ms() - TURN_MAY_PRECEDE_MS };
                self.mark_running(&run.id, &run.target_agent_uid, block_id, from);
            }
            None => {
                if let Err(e) = self.store.job_run_set_undelivered(&run.id, state::MISSED, reason::EXPIRED, now_ms()) {
                    tracing::warn!(run_id = %run.id, error = %e, "jobs: couldn't record a held message that was dropped");
                }
            }
        }
        self.changed(&run.job_id);
        Some(run)
    }
}
