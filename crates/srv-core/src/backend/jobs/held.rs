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

use super::definition::trigger_kind;
use super::{RunLedger, CATCH_UP_LATEST, SOURCE_CRON, TRIGGER_MANUAL};
use crate::backend::storage::cron::CronJob;
use crate::backend::storage::StoreError;

/// Set in a run's links when its message went from the hold: its Drone run only held it, and says nothing of how it went.
pub const SENT_FROM_HOLD: &str = "sent_from_hold";
use crate::backend::storage::jekt_seen::HeldFate;
use crate::backend::storage::job_runs::{reason, state, JobRun};

/// Set in a run's links while its message is kept until the agent acts on it: `since_ms`, when this send began.
pub const KEPT: &str = "kept";

/// Whether `run` is running with a kept message that has not landed: nothing follows its turn yet.
pub(super) fn with_agent(run: &JobRun) -> bool {
    run.state == state::RUNNING
        && run.ended_at_ms.is_none()
        && run.links.get(KEPT).is_some()
        && run.links.get(SENT_FROM_HOLD).is_none()
}

/// How long before a landing is heard of its turn may have opened, when the delivery's start isn't known.
const TURN_MAY_PRECEDE_MS: i64 = 2_000;

/// Runs start and end their wait one at a time: a job keeps one waiting copy, and each wait is ended once.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

impl RunLedger {
    /// Run `run_id`, when its end is its held message's: it waits for it, or is running with it not landed.
    fn held_run(&self, run_id: &str) -> Option<JobRun> {
        let run = self.store.job_run_get(run_id).ok().flatten()?;
        let waits = run.state == state::PENDING && run.reason == reason::HELD && run.ended_at_ms.is_none();
        (waits || with_agent(&run)).then_some(run)
    }

    /// Whether the message of run `run_id`, now written or queued for its agent, is to be kept: a job's run, and no
    /// other run of the job waits with its message (a job keeps one copy).
    pub fn may_keep_message(&self, run_id: &str) -> bool {
        let Some(run) = self.store.job_run_get(run_id).ok().flatten() else { return false };
        if run.job_source != SOURCE_CRON || !run.is_open() {
            return false;
        }
        run.links.get(KEPT).is_some()
            || run.trigger == TRIGGER_MANUAL
            || !self.store.job_run_held_waiting(&run.job_id).unwrap_or(true)
    }

    /// Run `run_id`'s message is written or queued for its agent, and kept: the run runs, followed only once it lands.
    /// `replayed_at_ms`: when the hold took it to send it again; the first send began with the run. `false` when the run
    /// is over or can't be written: the copy is then taken back. Never under the delivery's lock.
    pub fn message_kept(&self, run_id: &str, replayed_at_ms: Option<i64>) -> bool {
        let Ok(Some(run)) = self.store.job_run_get(run_id) else { return false };
        if run.job_source != SOURCE_CRON {
            return false;
        }
        match self.store.job_run_set_kept(run_id, replayed_at_ms.unwrap_or(run.started_at_ms)) {
            Ok(true) => {
                self.changed(&run.job_id);
                true
            }
            Ok(false) => false,
            Err(e) => {
                tracing::warn!(run_id, error = %e, "jobs: couldn't note a kept message");
                false
            }
        }
    }

    /// Whether run `run_id`'s message was kept: what happens to it from then is the hold's to say.
    pub fn keeps_message(&self, run_id: &str) -> bool {
        match self.store.job_run_get(run_id) {
            Ok(run) => run.is_some_and(|run| run.links.get(KEPT).is_some()),
            Err(e) => {
                tracing::warn!(run_id, error = %e, "jobs: couldn't read whether a run's message is kept");
                false
            }
        }
    }

    /// Whether run `run_id` is running with a kept message that has not landed.
    pub fn message_with_agent(&self, run_id: &str) -> bool {
        self.store.job_run_get(run_id).ok().flatten().is_some_and(|run| with_agent(&run))
    }

    /// This channel's runs whose kept message is with their agent.
    pub fn with_agent_here(&self) -> Vec<JobRun> {
        let running = self.store.job_runs_open_recorded_by(&self.channel, SOURCE_CRON, &[state::RUNNING]).unwrap_or_default();
        running.into_iter().filter(with_agent).collect()
    }

    /// No queue has run `run_id`'s kept message any more: the run waits for the hold to send it again, as any held one
    /// does. Nothing for a run that isn't running with it.
    pub fn message_returned(&self, run_id: &str) {
        let Ok(Some(run)) = self.store.job_run_get(run_id) else { return };
        if !with_agent(&run) {
            return;
        }
        if let Err(e) = self.record_held(run_id, now_ms()) {
            tracing::warn!(run_id, error = %e, "jobs: couldn't record a run as waiting for its message");
        }
        self.changed(&run.job_id);
    }

    /// The agent run `run_id`'s held message waits for was stopped before it could be started: the copy goes, and the run
    /// stands as a fire to a stopped agent does. Answers the run as it waited.
    pub fn held_target_stopped(&self, run_id: &str) -> Option<JobRun> {
        let _one_at_a_time = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        let run = self.held_run(run_id).filter(|run| run.reason == reason::HELD)?;
        if let Some(Err(e)) = self.mstore.as_ref().map(|m| m.jekt_held_delete_unread(run_id)) {
            tracing::warn!(run_id, error = %e, "jobs: couldn't withdraw a held message");
        }
        let waits = run.trigger != TRIGGER_MANUAL
            && self.job(&run.job_id).is_some_and(|job| job.catch_up == CATCH_UP_LATEST || job.trigger_kind == trigger_kind::ONCE);
        let stands = if waits { state::PENDING } else { state::MISSED };
        if let Err(e) = self.store.job_run_set_undelivered(run_id, stands, reason::TARGET_STOPPED, now_ms()) {
            tracing::warn!(run_id, error = %e, "jobs: couldn't record a run as missed for a stopped agent");
        }
        self.run_changed(run_id);
        Some(run)
    }

    /// A person stopped the turn run `run_id`'s kept message was in.
    pub fn message_stopped(&self, run_id: &str) {
        let _one_at_a_time = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        let Some(run) = self.held_run(run_id) else { return };
        if let Err(e) = self.store.job_run_set_undelivered(run_id, state::MISSED, reason::STOPPED, now_ms()) {
            tracing::warn!(run_id, error = %e, "jobs: couldn't record a stopped message");
        }
        self.changed(&run.job_id);
    }

    /// After a restart: a run whose message is still in the hold, which sends it, waits for that whatever it was doing.
    /// `false` when that can't be recorded: the run is interrupted, and an ended run's copy is not sent.
    pub(super) fn waits_for_kept(&self, run: &JobRun, now: i64) -> bool {
        let fate = self.mstore.as_ref().map(|m| m.jekt_held_fate(&run.id, now_secs()));
        if run.job_source != SOURCE_CRON || !matches!(fate, Some(Ok(HeldFate::Waiting))) {
            return false;
        }
        self.record_held(&run.id, now)
            .inspect_err(|e| tracing::warn!(run_id = %run.id, error = %e, "jobs: couldn't record a run as still waiting"))
            .is_ok()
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
    pub fn held_withdraw(&self, run_id: &str, why: &str) {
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
                // A kept message's claim is renewed while it waits, so its run has the send's own start.
                let sent_at = run.links[KEPT]["since_ms"].as_i64().unwrap_or(delivery_started_ms);
                let from = if sent_at > 0 { sent_at } else { now_ms() - TURN_MAY_PRECEDE_MS };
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
