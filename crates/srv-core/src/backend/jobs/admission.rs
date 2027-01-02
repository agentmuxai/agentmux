// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! Letting a run start under its job's policy
//! (docs/specs/SPEC_JOBS_AND_TEMPLATES_2026_10_24.md §5.1 "Policy"): overlap,
//! concurrency groups and the global limit when it wants to start, the
//! timeout while it runs, and the retry of an infrastructure failure when it
//! ends. The decisions are `policy.rs`; this reads who is running from the
//! ledger and writes the rows.
//!
//! One lock covers deciding and writing a run's row, so two fires in this
//! process can't both take the last place. Two instances sharing the ledger
//! can still both see room for one more for an instant; the limits are for
//! the providers' rate limits and for tidiness, not safety.

pub(super) mod events;

use std::sync::Arc;

use agentmux_common::time::now_ms;
use serde_json::json;

use super::caps::Refusal;
use super::definition::Overlap;
use super::policy::{self, Decision, Occupancy};
use super::{Begin, RunLedger, BY_SCHEDULER, SOURCE_CRON, TRIGGER_EVENT, TRIGGER_RETRY};
use crate::backend::storage::cron::CronJob;
use crate::backend::storage::job_runs::{infra, reason, state, JobRun};
use crate::backend::storage::store::Store;

/// The summary of a stopped run: a joined turn is said to be left running.
pub(super) fn stop_words(run: &JobRun, summary: &str) -> String {
    if run.cost_partial {
        format!("{summary}; its turn also held other work, so it was left running")
    } else {
        summary.to_string()
    }
}

/// Whether a disabled job is done rather than paused: a one-time job after its
/// time, or one that reached its fire count or age. Its last run may still be
/// waiting for a place, and must get one.
fn schedule_finished(job: &CronJob, now_ms: i64) -> bool {
    job.trigger_kind == "once"
        || job.max_fires.is_some_and(|max| job.fire_count >= max)
        || crate::backend::cron::is_expired_by_age(job.created_at, job.max_age_secs, now_ms / 1000)
}

/// What admitting a fire did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Admission {
    /// Start it: this is its run id.
    Run(String),
    /// Its row waits, for the reason.
    Waiting(String, &'static str),
    /// The slot is skipped (`overlap`) and has its row.
    Skipped,
    /// Run now, refused: the previous run is still going (policy `overlap`).
    Refused,
    /// Run now, refused: a spending cap leaves no room (§5.3).
    Capped(Refusal),
    /// Another scheduler has the slot.
    Taken,
    /// The row couldn't be written; fire anyway, unrecorded.
    Unrecorded,
}

/// A run another instance's scheduler might also be starting is only
/// started by whoever clears its waiting reason.
pub type Started = (JobRun, CronJob);

impl RunLedger {
    /// Where jobs are, for the policy of other jobs' runs.
    pub fn install_jobs(&self, jobs: Arc<Store>) {
        let _ = self.jobs.set(jobs);
    }

    /// Tests: how to interrupt the turn in a pane (a timeout, `cancel_other`).
    /// Otherwise the pane's controller is asked, as the Stop button does.
    #[cfg(any(test, feature = "test-support"))]
    pub fn install_interrupt(&self, interrupt: super::BlockHook) {
        let _ = self.interrupt.set(interrupt);
    }

    /// How to take back a run's kept message when the run is stopped before it lands. Given the run's id.
    pub fn install_call_back(&self, call_back: super::BlockHook) {
        let _ = self.call_back.set(call_back);
    }

    /// How to stop a worker a `spawn` job started, once its run ended.
    pub fn install_worker_stop(&self, stop: super::BlockHook) {
        let _ = self.worker_stop.set(stop);
    }

    pub(super) fn job(&self, id: &str) -> Option<CronJob> {
        self.jobs.get()?.cron_get(id).ok().flatten()
    }

    pub fn interrupt_block(&self, block_id: &str) {
        if block_id.is_empty() {
            return;
        }
        match self.interrupt.get() {
            Some(f) => f(block_id),
            None => {
                let sigint = crate::backend::blockcontroller::BlockInputUnion::signal("SIGINT");
                if let Some(ctrl) = crate::backend::blockcontroller::get_controller(block_id) {
                    if let Err(e) = ctrl.send_input(sigint, None) {
                        tracing::warn!(block_id, error = %e, "jobs: couldn't interrupt a run's turn");
                    }
                }
            }
        }
    }

    fn pending_claims_snapshot(&self, occupying: &std::collections::HashSet<String>) -> Vec<(String, String)> {
        self.pending_claims
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .filter(|(run_id, _)| !occupying.contains(*run_id))
            .map(|(run_id, job_id)| (run_id.clone(), job_id.clone()))
            .collect()
    }

    /// Unattended agent slots occupied now, given the Drone runs' held reservations:
    /// a Drone run's row counts as its reservations, every other unattended job run
    /// (or pending fire) counts one, and reservations not tied to an occupying row (a
    /// run started by hand, or one whose row is not written yet) count too. A Drone
    /// run with no agent at work (none reserved, no turn followed) counts one as well,
    /// but at most `idle_limit` of those do.
    fn slots_occupied(
        &self,
        held: &std::collections::HashMap<String, usize>,
        rows: &[JobRun],
        pending: &[(String, String)],
        known: &mut std::collections::HashMap<String, Option<CronJob>>,
        idle_limit: usize,
    ) -> usize {
        let mut total = 0;
        let mut idle = 0;
        let mut matched: std::collections::HashSet<String> = std::collections::HashSet::new();
        for r in rows {
            let other = known.entry(r.job_id.clone()).or_insert_with(|| self.job(&r.job_id)).clone();
            if other.as_ref().is_none_or(policy::starts_an_agent) {
                let drone_run = r.links["drone_run_id"].as_str();
                let reserved = drone_run.and_then(|id| held.get(id).map(|count| (id, *count)));
                match reserved {
                    Some((id, count)) if count > 0 => {
                        matched.insert(id.to_string());
                        total += count;
                    }
                    _ if drone_run.is_some() && r.block_id.is_empty() => idle += 1,
                    _ => total += 1,
                }
            }
        }
        total += idle.min(idle_limit);
        for (_, job_id) in pending {
            let other = known.entry(job_id.clone()).or_insert_with(|| self.job(job_id)).clone();
            if other.as_ref().is_none_or(policy::starts_an_agent) {
                total += 1;
            }
        }
        for (owner, count) in held {
            if !matched.contains(owner) {
                total += *count;
            }
        }
        total
    }

    /// Slots occupied by other jobs and the held reservations, for the capacity check.
    /// Runs with no agent at work leave one slot free, so they can't keep every run
    /// that is ready to start its agent waiting (itself among them).
    pub(super) fn agents_running_given(&self, held: &std::collections::HashMap<String, usize>) -> usize {
        let rows = self.store.job_runs_occupying().unwrap_or_default();
        let occupying: std::collections::HashSet<String> = rows.iter().map(|r| r.id.clone()).collect();
        let pending = self.pending_claims_snapshot(&occupying);
        let mut known = std::collections::HashMap::new();
        self.slots_occupied(held, &rows, &pending, &mut known, policy::GLOBAL_LIMIT - 1)
    }

    /// Who is running, for the next run of `job`.
    fn occupancy(&self, job: &CronJob) -> Occupancy {
        let mut occ = Occupancy::default();
        let group = policy::group_of(job);
        let mut known: std::collections::HashMap<String, Option<CronJob>> = std::collections::HashMap::new();
        let rows = self.store.job_runs_occupying().unwrap_or_default();
        let occupying: std::collections::HashSet<String> = rows.iter().map(|r| r.id.clone()).collect();
        for r in &rows {
            let other = known.entry(r.job_id.clone()).or_insert_with(|| self.job(&r.job_id)).clone();
            if r.job_id == job.id {
                occ.job_running += 1;
                let elsewhere = r.state == state::RUNNING && self.run_followed_elsewhere(r);
                occ.job_started += usize::from(r.state == state::RUNNING && !elsewhere);
                occ.job_remote += usize::from(elsewhere);
            }
            if group.is_some() && other.as_ref().and_then(policy::group_of) == group {
                occ.group_running += 1;
            }
        }
        // A pending fire being delivered holds its place until the delivery's
        // row says so.
        let pending = self.pending_claims_snapshot(&occupying);
        for (_, job_id) in &pending {
            let other = known.entry(job_id.clone()).or_insert_with(|| self.job(job_id)).clone();
            if job_id == &job.id {
                occ.job_running += 1;
            }
            if group.is_some() && other.as_ref().and_then(policy::group_of) == group {
                occ.group_running += 1;
            }
        }
        let held = self.agent_capacity.held();
        occ.agents_running = self.slots_occupied(&held, &rows, &pending, &mut known, usize::MAX);
        let waiting = self.store.job_runs_waiting().unwrap_or_default();
        let own = || waiting.iter().filter(|r| r.job_id == job.id);
        occ.job_buffered = own().filter(|r| r.reason == reason::OVERLAP).count();
        occ.job_blocked = own().filter(|r| r.reason == reason::GROUP_BUSY || r.reason == reason::GLOBAL_LIMIT).count();
        occ
    }

    /// Insert the row of a cron fire and decide whether it starts (see the
    /// module doc). A scheduled slot that policy skips is a collapsed
    /// `skipped (overlap)` row; Run now is refused.
    pub fn admit_cron(&self, job: &CronJob, trigger: &str, scheduled_for_ms: Option<i64>, triggered_by: &str) -> Admission {
        let _one_at_a_time = self.agent_capacity.lock_admission();
        if scheduled_for_ms.is_some() {
            self.withdraw_retimed(job);
        }
        // A job has one message waiting in the hold at most: a slot that comes due meanwhile sends nothing.
        let copy_waits = scheduled_for_ms.is_some() && self.store.job_run_held_waiting(&job.id).unwrap_or(false);
        let decision = if copy_waits { Decision::SkipOverlap } else { self.decide(job, false) };
        if decision == Decision::SkipOverlap {
            return match scheduled_for_ms {
                Some(slot) => {
                    self.record_skip_slot(job, slot, reason::OVERLAP);
                    Admission::Skipped
                }
                None => Admission::Refused,
            };
        }
        // A run that would start now weighs on the caps first (§5.3): a slot
        // they refuse is a collapsed skip, Run now is refused.
        let mut account = String::new();
        if matches!(decision, Decision::Start | Decision::CancelThenStart) {
            let gate = self.cap_gate(job);
            if let Some(refusal) = gate.refusal {
                return match scheduled_for_ms {
                    Some(slot) => {
                        self.skip_slot_for_cap(job, slot, refusal);
                        Admission::Skipped
                    }
                    None => Admission::Capped(refusal),
                };
            }
            account = gate.account;
        }
        let id = match self.begin_cron(job, trigger, scheduled_for_ms, triggered_by) {
            Begin::Run(id) => id,
            Begin::SlotTaken => return Admission::Taken,
            Begin::Unrecorded => return Admission::Unrecorded,
        };
        self.note_account(&id, &account);
        match decision {
            Decision::Wait(why) => {
                if let Err(e) = self.store.job_run_set_wait(&id, why) {
                    tracing::warn!(run_id = %id, error = %e, "jobs: couldn't make a run wait");
                }
                self.changed(&job.id);
                self.ask_remote_stops(job, decision);
                Admission::Waiting(id, why)
            }
            Decision::CancelThenStart => {
                self.cancel_started(job);
                Admission::Run(id)
            }
            Decision::Start | Decision::SkipOverlap => Admission::Run(id),
        }
    }

    /// `cancel_other`: stop the job's own running runs, interrupting their
    /// turns.
    fn cancel_started(&self, job: &CronJob) {
        for r in self.store.job_runs_occupying().unwrap_or_default() {
            if r.job_id == job.id && r.state == state::RUNNING {
                self.stop_run(&r, infra::INTERRUPTED, reason::OVERLAP, "stopped: the job's next run started (overlap: cancel_other)");
            }
        }
    }

    /// Close a running run that was stopped on purpose, and interrupt its
    /// turn. `false` when it had ended already. A run another channel's
    /// instance follows isn't closed here: that instance is asked to stop it
    /// (`remote.rs`), so the row closes only once its agent's turn is
    /// interrupted. `false` for it too.
    pub fn stop_run(&self, run: &JobRun, infra_status: &str, why: &str, summary: &str) -> bool {
        if self.run_followed_elsewhere(run) {
            self.request_remote_stop(run, infra_status, why, summary);
            return false;
        }
        match self.store.job_run_stop(&run.id, infra_status, why, &stop_words(run, summary), now_ms()) {
            Ok(true) => {
                self.interrupt_run(run);
                if let Some(drone_run) = run.links["drone_run_id"].as_str() {
                    crate::backend::drone_cancel::cancel_run(drone_run, summary);
                }
                self.reap_worker(&run.id);
                self.run_changed(&run.id);
                super::pending_wake().notify_one();
                true
            }
            Ok(false) => false,
            Err(e) => {
                tracing::warn!(run_id = %run.id, error = %e, "jobs: couldn't stop a run");
                false
            }
        }
    }

    /// Interrupt `run`'s turn, unless the run only joined it: the turn also holds other work (a person's, say), which a
    /// job's limit must not stop.
    pub(super) fn interrupt_run(&self, run: &JobRun) {
        // A kept message that has not landed: the run has no pane yet, and whoever keeps the copy knows where it is.
        if super::held::with_agent(run) {
            self.call_back.get().iter().for_each(|call_back| call_back(&run.id));
        } else if !run.cost_partial {
            self.interrupt_block(&run.block_id);
        }
    }

    /// Stop this channel's runs that ran past their job's `timeout_minutes`, and
    /// the ones that waited a day for an answer nobody gave (`answer.rs`), both
    /// as infra `timeout`. Returns how many.
    pub fn enforce_timeouts(&self) -> usize {
        let now = now_ms();
        let mut stopped = 0;
        for r in self.store.job_runs_occupying().unwrap_or_default() {
            if r.state != state::RUNNING || !self.recorded_here(&r) {
                continue;
            }
            let timed_out = self
                .job(&r.job_id)
                .and_then(|j| j.policy.timeout_minutes)
                .filter(|minutes| now - r.started_at_ms >= i64::from(*minutes) * 60_000)
                .map(|minutes| format!("stopped after {minutes} minutes (timeout_minutes)"));
            let unanswered = || super::answer::unanswered_too_long(&r, now).then(|| super::answer::UNANSWERED.to_string());
            let Some(summary) = timed_out.or_else(unanswered) else { continue };
            stopped += usize::from(self.stop_run(&r, infra::TIMEOUT, reason::TIMEOUT, &summary));
        }
        stopped
    }

    /// A Drone run a restart left open, that a job started and whose job's
    /// `timeout_minutes` ran out while AgentMux was down: close it as timed out
    /// (the way the timeout pass does) and say so, so it is not taken up again
    /// and able to act before the first pass. `false` for a run with no such
    /// timeout, or one that has time left.
    pub fn close_if_past_timeout(&self, drone_run_id: &str) -> bool {
        let Some(run) = self.open_run_of_drone(drone_run_id).and_then(|id| self.store.job_run_get(&id).ok().flatten()) else { return false };
        let Some(minutes) = self.job(&run.job_id).and_then(|j| j.policy.timeout_minutes) else { return false };
        now_ms() - run.started_at_ms >= i64::from(minutes) * 60_000
            && self.stop_run(&run, infra::TIMEOUT, reason::TIMEOUT, &format!("stopped after {minutes} minutes (timeout_minutes)"))
    }

    /// [`policy::decide`] for `job` now.
    fn decide(&self, job: &CronJob, waiting: bool) -> Decision {
        policy::decide(job, &self.occupancy(job), waiting)
    }

    /// A `cancel_other` job whose previous run is in another channel waits
    /// for that run (`overlap`): ask the follower to stop it. Called once the
    /// waiting run has its row (a slot another scheduler fired must not cost
    /// the run already going), and again while it waits; the replacement does
    /// not start before the stop has landed, or the interrupt could hit the
    /// new run's turn.
    fn ask_remote_stops(&self, job: &CronJob, decision: Decision) {
        if decision != Decision::Wait(reason::OVERLAP) || job.policy.overlap != Overlap::CancelOther {
            return;
        }
        // A replacement a cap would refuse isn't worth the run going now, as a
        // local `cancel_other` leaves the old run alone when the caps refuse the new one.
        if self.cap_gate(job).refusal.is_some() {
            return;
        }
        for r in self.store.job_runs_occupying().unwrap_or_default() {
            if r.job_id == job.id && r.state == state::RUNNING && self.run_followed_elsewhere(&r) {
                self.request_remote_stop(&r, infra::INTERRUPTED, reason::OVERLAP, "stopped: the job's next run started (overlap: cancel_other)");
            }
        }
    }

    /// Whether another channel's instance follows `run`: its agent is there,
    /// so this process can't interrupt it. Closing the row from here would free
    /// its place while the agent goes on working, so its follower is asked to
    /// stop it ([`Self::stop_run`]) and the row stays open until it has.
    fn run_followed_elsewhere(&self, run: &JobRun) -> bool {
        super::remote::followed_by(run).is_some_and(|f| f.channel != self.channel)
    }

    fn recorded_here(&self, run: &JobRun) -> bool {
        run.recorded_by == self.recorded_by || run.recorded_by.starts_with(&format!("{}@", self.channel))
    }

    /// Start the waiting runs that policy now lets start, oldest first, each
    /// against what is running after the ones before it. Runs of a job that
    /// is gone or paused end; a retry waits out its backoff first. The
    /// caller starts the returned runs.
    pub fn start_waiting(&self) -> Vec<Started> {
        let _one_at_a_time = self.agent_capacity.lock_admission();
        if self.paused_all().is_some() {
            return Vec::new();
        }
        let now = now_ms();
        let mut out = Vec::new();
        // How many of each job's fires this pass has started: none is counted on the job until it has.
        let mut picked: std::collections::HashMap<String, i64> = Default::default();
        for run in self.store.job_runs_waiting().unwrap_or_default() {
            // The ledger is shared by every instance, the jobs store is not: a
            // run another instance recorded is its to start or end.
            if !self.recorded_here(&run) {
                continue;
            }
            let Some(job) = self.job(&run.job_id) else {
                let _ = self.store.job_run_skip(&run.id, reason::TARGET_MISSING, 1, now);
                self.run_changed(&run.id);
                continue;
            };
            // Events that came in before the first of them ran all wait: only as many start as the maximum allows. A
            // Run now and a retry aren't fires. Reaching the maximum also switches the job off, so this is asked first.
            let is_fire = run.trigger != super::TRIGGER_MANUAL && run.trigger != TRIGGER_RETRY;
            if is_fire && job.max_fires.is_some_and(|max| job.fire_count >= max) {
                let _ = self.store.job_run_skip(&run.id, reason::MAX_FIRES, 1, now);
                self.changed(&job.id);
                continue;
            }
            // A one-time job given another time: this run was for the old one.
            if is_fire && policy::once_retimed(&job, run.scheduled_for_ms) {
                let _ = self.store.job_run_skip(&run.id, reason::EXPIRED, 1, now);
                self.changed(&job.id);
                continue;
            }
            // A paused job's scheduled runs end; a Run now, asked for by a person, and
            // the last run of a job whose schedule is done still get their place.
            if !job.enabled && run.trigger != super::TRIGGER_MANUAL && !schedule_finished(&job, now) {
                let _ = self.store.job_run_skip(&run.id, reason::PAUSED, 1, now);
                self.changed(&job.id);
                continue;
            }
            if run.reason == reason::RETRY_WAIT && run.links["retry_at_ms"].as_i64().unwrap_or(0) > now {
                continue;
            }
            // An event's run held back by the trigger's `delay` is not due yet.
            if run.reason == reason::DELAY_WAIT && run.links["due_at_ms"].as_i64().unwrap_or(0) > now {
                continue;
            }
            // The runs this pass started aren't counted on the job until they have: one more waits to see whether they do.
            let started = picked.get(&job.id).copied().unwrap_or(0);
            if is_fire && job.max_fires.is_some_and(|max| job.fire_count + started >= max) {
                continue;
            }
            let decision = self.decide(&job, true);
            self.ask_remote_stops(&job, decision);
            match decision {
                Decision::Start | Decision::CancelThenStart => {
                    let gate = self.cap_gate(&job);
                    if let Some(refusal) = gate.refusal {
                        self.skip_run_for_cap(&run.id, &job, refusal);
                    } else if self.store.job_run_admit(&run.id, &run.reason, now).unwrap_or(false) {
                        self.note_account(&run.id, &gate.account);
                        self.cancel_started(&job);
                        if is_fire {
                            *picked.entry(job.id.clone()).or_default() += 1;
                        }
                        out.push((run, job));
                    }
                }
                Decision::Wait(why) if why != run.reason => {
                    let _ = self.store.job_run_set_wait(&run.id, why);
                }
                Decision::Wait(_) | Decision::SkipOverlap => {}
            }
        }
        out
    }

    /// Somebody paused `job`. A one-time job that has fired is switched off already, so the sweeps can't tell its pause
    /// from that: the pause itself ends the run waiting for its agent and one waiting for its place. A Run now stays.
    pub fn end_waiting_on_pause(&self, job: &CronJob) {
        if job.trigger_kind != "once" {
            return;
        }
        let now = now_ms();
        // First the ones being delivered: such a run would start to wait only after this pause has looked.
        if let Err(e) = self.store.job_runs_call_off(&job.id) {
            tracing::warn!(job_id = %job.id, error = %e, "jobs: couldn't call off a paused job's run in delivery");
        }
        // Whichever instance recorded them: a job two of them share is paused for both.
        match self.store.job_runs_end_pending(&job.id, "", reason::PAUSED, now) {
            // A run among them may have its message held: it goes with its run.
            Ok(ended) => {
                for id in ended {
                    if let Some(Err(e)) = self.mstore.as_ref().map(|m| m.jekt_held_delete_unread(&id)) {
                        tracing::warn!(run_id = %id, error = %e, "jobs: couldn't withdraw a paused job's message");
                    }
                }
            }
            Err(e) => tracing::warn!(job_id = %job.id, error = %e, "jobs: couldn't end a paused job's pending fire"),
        }
        let waiting = self.store.job_runs_waiting().unwrap_or_default();
        for run in waiting.iter().filter(|r| r.job_id == job.id && r.trigger != super::TRIGGER_MANUAL) {
            if let Err(e) = self.store.job_run_skip_waiting(&run.id, reason::PAUSED, now) {
                tracing::warn!(run_id = %run.id, error = %e, "jobs: couldn't end a paused job's waiting run");
            }
        }
        self.changed(&job.id);
    }

    /// Whether a pending catch-up delivery of `job` may start now: the same
    /// answer a waiting run gets (overlap, group, the global limit). A job that
    /// would cancel its own running run does so here, as a new slot would.
    pub fn pending_may_start(&self, job: &CronJob, run_id: &str) -> bool {
        let _one_at_a_time = self.agent_capacity.lock_admission();
        let decision = self.decide(job, true);
        self.ask_remote_stops(job, decision);
        let start = match decision {
            Decision::Start | Decision::CancelThenStart => {
                // Caps weigh the runs still going, so they are asked once policy
                // says it may start, as for a waiting run (§5.3).
                let gate = self.cap_gate(job);
                if let Some(refusal) = gate.refusal {
                    self.skip_run_for_cap(run_id, job, refusal);
                    return false;
                }
                self.note_account(run_id, &gate.account);
                self.cancel_started(job);
                true
            }
            Decision::Wait(_) | Decision::SkipOverlap => false,
        };
        if start {
            // Hold its place while the delivery runs: the row is still pending.
            self.pending_claims.lock().unwrap_or_else(|e| e.into_inner()).insert(run_id.to_string(), job.id.clone());
        }
        start
    }

    /// The delivery of a pending fire ended (it started, or stays pending to
    /// be retried): its place is the ledger's again.
    pub fn pending_delivery_done(&self, run_id: &str) {
        self.pending_claims.lock().unwrap_or_else(|e| e.into_inner()).remove(run_id);
        self.agent_capacity.wake();
    }

    /// A run ended: if it failed in the infrastructure and its job has
    /// retries left, file the next attempt, waiting out the backoff (1, 5,
    /// then 15 minutes). The failed run is marked `retried_by`, so it isn't
    /// an incident of its own; the last attempt decides.
    pub(super) fn maybe_retry(&self, run_id: &str) {
        match self.file_retry(run_id) {
            // The next attempt reads the same event the first one did; a run that is over for good has no more use for it.
            Some(next) => self.carry_event_input(run_id, &next),
            None => self.drop_event_input(run_id),
        }
    }

    /// The retry of `run_id`, filed if it has one coming: its id.
    fn file_retry(&self, run_id: &str) -> Option<String> {
        let run = self.store.job_run_get(run_id).ok().flatten()?;
        if run.job_source != SOURCE_CRON || !policy::infra_retryable(&run) || !run.links["retried_by"].is_null() {
            return None;
        }
        // Paused while it was being delivered.
        if run.links["called_off"] == json!(true) {
            return None;
        }
        let job = self.job(&run.job_id)?;
        if run.attempt > i64::from(job.policy.retries) {
            return None;
        }
        let now = now_ms();
        let mut next = self.row(&job.id, SOURCE_CRON, &job.name, TRIGGER_RETRY, now);
        next.attempt = run.attempt + 1;
        next.state = state::SCHEDULED.to_string();
        next.reason = reason::RETRY_WAIT.to_string();
        next.triggered_by = BY_SCHEDULER.to_string();
        next.target_agent_uid = run.target_agent_uid.clone();
        next.links = json!({ "retry_of": run.id, "retry_at_ms": now + policy::retry_delay_ms(run.attempt) });
        // A retry of an event's run reads the event too, and must not start without it.
        if run.trigger == TRIGGER_EVENT || run.links["from_event"] == json!(true) {
            next.links["from_event"] = json!(true);
        }
        match self.store.job_run_insert(&next) {
            Ok(true) => {
                let _ = self.store.job_run_add_links(&run.id, &json!({ "retried_by": next.id }));
                tracing::info!(job_id = %job.id, attempt = next.attempt, "jobs: an infrastructure failure will be retried");
                Some(next.id)
            }
            Ok(false) => None,
            Err(e) => {
                tracing::warn!(run_id, error = %e, "jobs: couldn't file a retry");
                None
            }
        }
    }

    /// A `task` run filed its task: the run is done, outcome `ok`, linked to
    /// the task (`links.kanban_task`, with its queue id).
    pub fn task_filed(&self, run_id: &str, job_name: &str, work_id: &str, num: i64) {
        let _ = self.store.job_run_add_links(run_id, &json!({ "kanban_task": num, "work_id": work_id }));
        let summary = format!("filed task #{num} for \"{job_name}\"");
        if let Err(e) = self.store.job_run_conclude(run_id, "ok", &summary, now_ms()) {
            tracing::warn!(run_id, error = %e, "jobs: couldn't close a task run");
        }
        self.run_changed(run_id);
    }

    /// A `spawn` run ended: stop its worker, unless the job keeps it.
    pub(crate) fn reap_worker(&self, run_id: &str) {
        self.stop_worker(run_id, false);
    }

    /// Note the account a run will use, before it is delivered.
    fn note_account(&self, run_id: &str, account: &str) {
        if !account.is_empty() {
            if let Err(e) = self.store.job_run_set_account(run_id, account) {
                tracing::warn!(run_id, error = %e, "jobs: couldn't note a run's account");
            }
        }
    }

    /// Stop the worker a `spawn` run started. A job that keeps its worker
    /// keeps it, unless `force` (the run was stopped at its spending cap).
    pub(super) fn stop_worker(&self, run_id: &str, force: bool) {
        let Some(run) = self.store.job_run_get(run_id).ok().flatten() else { return };
        let worker = &run.links["worker"];
        let block_id = worker["block_id"].as_str().unwrap_or("");
        if block_id.is_empty() || (worker["keep"].as_bool().unwrap_or(false) && !force) {
            return;
        }
        if let Some(stop) = self.worker_stop.get() {
            stop(block_id);
        }
    }
}
