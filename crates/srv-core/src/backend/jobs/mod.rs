// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! Jobs: things that run by themselves, and the one run ledger under them
//! (docs/specs/SPEC_JOBS_AND_TEMPLATES_2026_10_24.md §3).
//!
//! [`RunLedger`] writes `db_job_runs` rows (`storage::job_runs`) for cron
//! fires and Drone runs, follows a delivered fire's turn to its end
//! ([`follower`]), and on startup closes the runs a restart interrupted.
//! After each change it nudges [`incidents`], which opens one incident per
//! failing job (§3.4).
//! Cron fires are never held for a stopped agent: an undelivered fire is
//! `missed`, or, under catch-up `latest`, the job's one `pending` fire (§3.2,
//! §5.2), which the scheduler delivers when the agent is back.

pub mod admission;
pub mod agent_capacity;
mod answer;
pub mod app_events;
pub mod cap_alert;
pub mod caps;
pub mod cloud_events;
pub mod cloud_hub;
pub mod definition;
pub mod expect;
pub mod file_watch;
pub mod follower;
pub mod from_template;
pub mod held;
pub mod incidents;
pub mod paused;
pub mod peer_presence;
pub mod policy;
pub mod poll;
pub mod remote;
pub mod reporters;
pub mod reservation;
pub mod verdict;
pub mod webhook_local;
pub mod watchdog;

use std::sync::Arc;

use agentmux_common::time::now_ms;
use serde_json::{json, Value};

use crate::backend::cron::{FireOutcome, MissReason};
use crate::backend::mps::Broker;
use crate::backend::storage::job_runs::{infra, reason, state, JobFlag, JobRun, RunCost};
use crate::backend::storage::store::Store;
use crate::backend::storage::drone_store::DroneStore;

/// Job kinds in `job_source` (§3.1).
pub const SOURCE_CRON: &str = "cron";
pub const SOURCE_DRONE: &str = "drone";
pub const SOURCE_CLOUD: &str = "cloud";

/// Run triggers in `trigger` (§3.1).
pub const TRIGGER_SCHEDULE: &str = "schedule";
pub const TRIGGER_CATCH_UP: &str = "catch_up";
pub const TRIGGER_MANUAL: &str = "manual";
pub const TRIGGER_RETRY: &str = "retry";
pub const TRIGGER_EVENT: &str = "event";

/// `triggered_by` for runs the scheduler starts, and for the operator.
pub const BY_SCHEDULER: &str = "scheduler";
pub const BY_OPERATOR: &str = "operator";
/// `triggered_by` for an event's run is this, then `:` and the source (`event:app_event`).
pub const BY_EVENT: &str = "event";

/// A cron job's catch-up policy (§5.2): what an undelivered fire leaves.
pub const CATCH_UP_SKIP: &str = "skip";
pub const CATCH_UP_LATEST: &str = "latest";

/// The identity-store switch Pause all sets (§3.3): while it is on, every
/// scheduled fire is a collapsed `skipped (paused_all)` row and Run now is
/// refused. Only the operator turns it on or off.
pub const FLAG_PAUSED_ALL: &str = "jobs:paused_all";

/// What a Run now gets while the job's previous run is still going and its
/// policy `overlap` is `skip`.
pub const OVERLAP_REFUSAL: &str = "this job's previous run is still running (policy overlap: skip)";

/// What a Run now gets while Pause all is on.
pub const PAUSED_ALL_REFUSAL: &str =
    "the operator has paused every job (Pause all); Run now is off until they resume them";

/// The status a Drone run left `running` by a restart gets in
/// `db_drone_runs` (§3.2). An open string there, like every other status.
pub const DRONE_STATUS_INTERRUPTED: &str = "interrupted";

/// Woken whenever an agent registers (`reactive::registered`), so a pending
/// fire reaches its agent as soon as it is back.
pub fn pending_wake() -> &'static tokio::sync::Notify {
    static WAKE: std::sync::LazyLock<tokio::sync::Notify> = std::sync::LazyLock::new(tokio::sync::Notify::new);
    &WAKE
}

/// The line a fire's prompt ends with: the run id, and how to report (§3.2).
/// A late fire (a catch-up, a pending fire delivered when its agent came
/// back) also says which slot it was for and when it started, so the agent
/// can tell its work is late. Plain text: srv rewrites `[AgentMux]` markers
/// in anything forwarded.
pub fn brief_line(run_id: &str, late_for_ms: Option<i64>, now_ms: i64) -> String {
    let late = late_for_ms
        .and_then(|slot| {
            let slot = chrono::DateTime::from_timestamp_millis(slot)?;
            let now = chrono::DateTime::from_timestamp_millis(now_ms)?;
            Some(format!(
                " It was due {} and started {} (late).",
                slot.format("%Y-%m-%d %H:%M UTC"),
                now.format("%Y-%m-%d %H:%M UTC")
            ))
        })
        .unwrap_or_default();
    format!(
        "(Scheduled run {run_id}.{late} When it is done, say how it went: Schedule action report with run_id \
         \"{run_id}\", outcome ok, findings or failed, and a one-line summary.)"
    )
}

/// Something done to a pane, by its block id: interrupting its turn, stopping a worker.
pub type BlockHook = Arc<dyn Fn(&str) + Send + Sync>;

/// What [`RunLedger::pane`] reads from a pane's meta.
#[derive(Debug, Default)]
struct Pane {
    /// The block is in this channel's store.
    found: bool,
    agent_uid: String,
    account: String,
    provider: String,
}

/// Whether an agent is registered in `block_id` on this instance.
fn registered_here(block_id: &str) -> bool {
    crate::backend::reactive::get_global_handler().list_agents().iter().any(|r| r.block_id == block_id)
}

/// The UID the agent registered in `block_id` gave, if any.
fn registered_uid(block_id: &str) -> Option<String> {
    if block_id.is_empty() {
        return None;
    }
    crate::backend::reactive::get_global_handler()
        .list_agents()
        .into_iter()
        .find(|r| r.block_id == block_id)
        .and_then(|r| r.uid)
        .filter(|u| !u.is_empty())
}

/// What inserting a cron slot's row answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Begin {
    /// The slot is ours; this is its run id.
    Run(String),
    /// Another scheduler sharing the job has this slot: don't fire.
    SlotTaken,
    /// The row couldn't be written (logged): fire anyway, unrecorded.
    Unrecorded,
}

/// The run ledger, shared by the cron scheduler, the Drone handlers and the
/// Schedule routes.
pub struct RunLedger {
    store: Arc<Store>,
    /// The channel's object store: a pane's meta (its account) and agent
    /// definitions. `None` in tests that don't need them.
    mstore: Option<Arc<Store>>,
    /// This instance's channel (`registry::local_channel_id`).
    channel: String,
    /// The channel and version that write rows here, `<channel>@<version>`.
    /// Startup cleanup and the pending-fire delivery only touch rows their
    /// own channel wrote: the ledger is shared by every instance on the
    /// computer.
    recorded_by: String,
    follower: follower::Follower,
    /// Where `JobsChanged` goes after each write, so the Jobs tab refreshes.
    broker: Arc<Broker>,
    /// Failure incidents (§3.4), once [`Self::install_incidents`] ran.
    incidents: std::sync::OnceLock<Arc<incidents::Incidents>>,
    /// Where jobs are, for policy (`admission.rs`).
    jobs: std::sync::OnceLock<Arc<Store>>,
    /// Pending fires that were told to start and are being delivered: run id to
    /// job id. A pending row doesn't occupy a place in the ledger, so until the
    /// delivery lands these count as running.
    pending_claims: std::sync::Mutex<std::collections::HashMap<String, String>>,
    interrupt: std::sync::OnceLock<BlockHook>,
    /// Takes back a run's kept message, by run id, before it has landed (`install_call_back`).
    call_back: std::sync::OnceLock<BlockHook>,
    worker_stop: std::sync::OnceLock<BlockHook>,
    /// How to ask another channel's instance to stop a run it follows (`remote.rs`).
    remote_stop: std::sync::OnceLock<remote::RemoteStopHook>,
    /// Spending caps: Settings' figures and where a run would go
    /// (`reservation.rs`).
    caps: std::sync::OnceLock<reservation::CapSources>,
    /// Agent slots held by Drone runs' Agent and Spawn blocks, shared across
    /// runs so the fleet limit counts other jobs and these together (`agent_capacity.rs`).
    agent_capacity: Arc<agent_capacity::AgentCapacity>,
    /// Tests: the start of the day, as a fixed clock gives it.
    #[cfg(any(test, feature = "test-support"))]
    day_start: std::sync::Mutex<Option<Arc<dyn Fn(i64) -> i64 + Send + Sync>>>,
    /// Tests: the cap alerts raised, as `(job id, reason)`.
    #[cfg(any(test, feature = "test-support"))]
    cap_alerts: std::sync::Mutex<Vec<(String, String)>>,
    /// Tests: the runs that asked for an answer, as `(run id, the notification's text)`.
    #[cfg(any(test, feature = "test-support"))]
    asked: std::sync::Mutex<Vec<(String, String)>>,
}

impl RunLedger {
    /// A ledger over `store` (the work store), following turns on
    /// `broker`. Needs a tokio runtime (the follower's task).
    pub fn new(store: Arc<Store>, mstore: Option<Arc<Store>>, broker: Arc<Broker>) -> Arc<Self> {
        Self::new_in(store, mstore, broker, &crate::backend::reactive::registry::local_channel_id())
    }

    /// [`Self::new`] as the instance of `channel`: tests run two channels'
    /// ledgers in one process.
    pub fn new_in(store: Arc<Store>, mstore: Option<Arc<Store>>, broker: Arc<Broker>, channel: &str) -> Arc<Self> {
        if let Err(e) = store.job_runs_ensure_schema() {
            tracing::warn!(error = %e, "jobs: couldn't create the run ledger table");
        }
        Arc::new_cyclic(|weak: &std::sync::Weak<RunLedger>| {
            let weak_for_capacity = weak.clone();
            let occupied: agent_capacity::Occupied = Arc::new(move |held| {
                weak_for_capacity
                    .upgrade()
                    .map_or(0, |ledger| ledger.agents_running_given(held))
            });
            RunLedger {
                store: store.clone(),
                mstore,
                channel: channel.to_string(),
                recorded_by: format!("{channel}@{}", env!("CARGO_PKG_VERSION")),
                follower: follower::Follower::start(weak.clone(), broker.clone()),
                broker,
                incidents: std::sync::OnceLock::new(),
                jobs: std::sync::OnceLock::new(),
                pending_claims: std::sync::Mutex::default(),
                interrupt: std::sync::OnceLock::new(),
                call_back: std::sync::OnceLock::new(),
                worker_stop: std::sync::OnceLock::new(),
                remote_stop: std::sync::OnceLock::new(),
                caps: std::sync::OnceLock::new(),
                agent_capacity: agent_capacity::AgentCapacity::new(policy::GLOBAL_LIMIT, occupied),
                #[cfg(any(test, feature = "test-support"))]
                day_start: std::sync::Mutex::new(None),
                #[cfg(any(test, feature = "test-support"))]
                cap_alerts: std::sync::Mutex::new(Vec::new()),
                #[cfg(any(test, feature = "test-support"))]
                asked: std::sync::Mutex::new(Vec::new()),
            }
        })
    }

    pub fn store(&self) -> &Arc<Store> {
        &self.store
    }

    /// The shared agent capacity Drone runs reserve from, counting this ledger's other jobs.
    pub fn agent_capacity(&self) -> Arc<agent_capacity::AgentCapacity> {
        self.agent_capacity.clone()
    }

    /// Open an incident when a job fails, from now on (§3.4). `jobs` is
    /// where cron jobs are, for a job's owner.
    pub fn install_incidents(&self, jobs: Option<Arc<Store>>) {
        if let Some(jobs) = &jobs {
            self.install_jobs(jobs.clone());
        }
        let keeper = incidents::Incidents::new(self.store.clone(), self.mstore.clone(), jobs, self.broker.clone());
        if self.incidents.set(keeper.clone()).is_ok() {
            keeper.start();
        }
    }

    /// Tell the Jobs tab job `job_id`'s runs changed (`JobsChanged`); `""`
    /// for a change to every job. A job's change is also looked at for an
    /// incident.
    pub fn changed(&self, job_id: &str) {
        // A Drone run waiting for an agent slot may now get one (a run started or ended).
        self.agent_capacity.wake();
        let event = crate::backend::mps_events::JobsChangedEvent { job_id: job_id.to_string() };
        self.broker.publish_event::<crate::backend::mps_events::JobsChanged>(&event, vec![], 0);
        if !job_id.is_empty() {
            if let Some(keeper) = self.incidents.get() {
                keeper.nudge(job_id);
            }
        }
    }

    /// [`Self::changed`] for the job run `run_id` belongs to.
    pub(crate) fn run_changed(&self, run_id: &str) {
        let job_id = self.store.job_run_get(run_id).ok().flatten().map(|r| r.job_id).unwrap_or_default();
        self.changed(&job_id);
    }

    /// Pause all, when the operator has it on: since when, and by whom.
    pub fn paused_all(&self) -> Option<JobFlag> {
        self.store.job_flag_get(FLAG_PAUSED_ALL).unwrap_or_else(|e| {
            tracing::warn!(error = %e, "jobs: couldn't read Pause all");
            None
        })
    }

    /// Turn Pause all on or off. The caller has checked that the operator
    /// asked: agents can't (§7).
    pub fn set_paused_all(&self, on: bool, by: &str) -> Result<(), crate::backend::storage::StoreError> {
        if on {
            self.store.job_flag_set(FLAG_PAUSED_ALL, "1", by, now_ms())?;
        } else {
            self.store.job_flag_clear(FLAG_PAUSED_ALL)?;
        }
        self.changed("");
        Ok(())
    }

    /// A slot of `job` that didn't fire because the job, or every job, was
    /// paused (`reason`): counted into the job's newest row when that is the
    /// same skip, else a new `skipped` row; either way the slot keeps its own
    /// leased row, so no scheduler fires it later (§3.1, §3.3).
    pub fn record_skip_slot(&self, job: &crate::backend::storage::cron::CronJob, slot_ms: i64, why: &str) {
        let now = now_ms();
        let mut run = self.row(&job.id, SOURCE_CRON, &job.name, TRIGGER_SCHEDULE, now);
        run.state = state::SKIPPED.to_string();
        run.reason = why.to_string();
        run.scheduled_for_ms = Some(slot_ms);
        run.triggered_by = BY_SCHEDULER.to_string();
        run.target_agent_uid = job.target_uid.clone();
        run.skip_count = 1;
        run.last_skip_at_ms = Some(slot_ms);
        run.ended_at_ms = Some(now);
        match self.store.job_run_record_skip_slot(&run) {
            Ok(()) => self.changed(&job.id),
            Err(e) => tracing::warn!(job_id = %job.id, error = %e, "jobs: couldn't record a paused slot"),
        }
    }

    pub(crate) fn row(&self, job_id: &str, job_source: &str, job_name: &str, trigger: &str, now: i64) -> JobRun {
        let mut run =
            JobRun::new(&uuid::Uuid::new_v4().to_string(), job_id, job_source, job_name, trigger, state::SCHEDULED, now);
        run.recorded_by = self.recorded_by.clone();
        run
    }

    /// Insert the `scheduled` row of a cron fire before firing it. For a
    /// slot, that insert is the lease (§3.1): a second scheduler sharing
    /// the job finds the slot taken.
    pub fn begin_cron(
        &self,
        job: &crate::backend::storage::cron::CronJob,
        trigger: &str,
        scheduled_for_ms: Option<i64>,
        triggered_by: &str,
    ) -> Begin {
        let mut run = self.row(&job.id, SOURCE_CRON, &job.name, trigger, now_ms());
        run.scheduled_for_ms = scheduled_for_ms;
        run.triggered_by = triggered_by.to_string();
        run.target_agent_uid = job.target_uid.clone();
        match self.store.job_run_insert(&run) {
            Ok(true) => Begin::Run(run.id),
            Ok(false) => Begin::SlotTaken,
            Err(e) => {
                tracing::warn!(job_id = %job.id, error = %e, "jobs: couldn't record a cron run");
                Begin::Unrecorded
            }
        }
    }

    /// Record what a cron fire's delivery decided for run `run_id` of
    /// `job`. `delivery_started_ms` is when the delivery began: delivery can
    /// wait for the turn it starts, so that turn may begin, or even end,
    /// before the answer. A scheduled fire also ends the job's older pending
    /// fire: it is superseded when this one is pending in its place, else
    /// expired (its next fire time came).
    pub fn record_delivery(
        &self,
        run_id: &str,
        job: &crate::backend::storage::cron::CronJob,
        outcome: &FireOutcome,
        scheduled: bool,
        delivery_started_ms: i64,
    ) {
        let now = now_ms();
        // A one-time job has no later slot to make up for one its agent was away for: it waits, as `latest` does.
        let latest = job.catch_up == CATCH_UP_LATEST || job.trigger_kind == definition::trigger_kind::ONCE;
        let result = match outcome {
            // Its message is kept: only the hold says how it goes, whatever the delivery answered. It was recorded as
            // waiting when it was kept, and it may have landed since.
            _ if self.keeps_message(run_id) => Ok(()),
            FireOutcome::Delivered { block_id } => {
                self.mark_running(run_id, &job.target_uid, block_id.as_deref().unwrap_or(""), delivery_started_ms);
                Ok(())
            }
            FireOutcome::Missed { reason: MissReason::TargetStopped } => {
                let st = if latest && scheduled { state::PENDING } else { state::MISSED };
                self.store.job_run_set_undelivered(run_id, st, reason::TARGET_STOPPED, now).map(drop)
            }
            FireOutcome::Missed { reason: MissReason::TargetMissing } => {
                self.store.job_run_skip(run_id, reason::TARGET_MISSING, 1, now).map(drop)
            }
            // Not over: no retry, which would send a second copy.
            FireOutcome::Held => self.record_held(run_id, now),
            // No retry, which would send a second copy.
            FireOutcome::PassedOn => self.close_passed_on(run_id, now),
            FireOutcome::Failed { error } => {
                let finished = self.store.job_run_finish(run_id, infra::ERROR, None, error, now);
                self.maybe_retry(run_id);
                self.reap_worker(run_id);
                finished.map(drop)
            }
        };
        if let Err(e) = result {
            tracing::warn!(run_id, error = %e, "jobs: couldn't record a fire's delivery");
        }
        self.changed(&job.id);
        if scheduled {
            let now_pending = self.store.job_run_get(run_id).ok().flatten().is_some_and(|r| r.state == state::PENDING && r.ended_at_ms.is_none());
            let why = if now_pending { reason::SUPERSEDED } else { reason::EXPIRED };
            if let Err(e) = self.store.job_runs_end_pending(&job.id, run_id, why, now) {
                tracing::warn!(job_id = %job.id, error = %e, "jobs: couldn't end an older pending fire");
            }
        }
    }

    /// A pending fire was delivered, or failed for good, when its agent came
    /// back (`CronScheduler::deliver_pending`, which expires it first once
    /// its next fire time has passed). Still missing, or a failure the
    /// held-jekt replay also retries (the agent still starting, a rate
    /// limit, a full queue, not signed in yet), keeps it pending for the
    /// next wake or sweep. `delivery_started_ms` as for [`Self::record_delivery`].
    pub fn record_pending_delivery(&self, run: &JobRun, outcome: &FireOutcome, delivery_started_ms: i64) {
        let now = now_ms();
        let result = match outcome {
            _ if self.keeps_message(&run.id) => Ok(()),
            FireOutcome::Delivered { block_id } => {
                self.mark_running(&run.id, &run.target_agent_uid, block_id.as_deref().unwrap_or(""), delivery_started_ms);
                Ok(())
            }
            FireOutcome::Missed { .. } => self.wait_again(&run.id, now),
            FireOutcome::Held => self.record_held(&run.id, now),
            FireOutcome::PassedOn => self.close_passed_on(&run.id, now),
            FireOutcome::Failed { error } if retry_later(error) => self.wait_again(&run.id, now),
            FireOutcome::Failed { error } => self.store.job_run_finish(&run.id, infra::ERROR, None, error, now).map(drop),
        };
        if let Err(e) = result {
            tracing::warn!(run_id = %run.id, error = %e, "jobs: couldn't record a pending fire's delivery");
        }
        self.changed(&run.job_id);
    }

    /// End a run whose message another computer holds ([`reason::PASSED_ON`]).
    fn close_passed_on(&self, run_id: &str, now: i64) -> Result<(), crate::backend::storage::StoreError> {
        self.store.job_run_set_undelivered(run_id, state::PENDING, reason::PASSED_ON, now)?;
        self.store.job_run_end_one_pending(run_id, reason::PASSED_ON, now).map(drop)
    }

    /// Put a retried pending fire that reached no one back to waiting: a `drone` retry marks its row running when the
    /// drone run attaches.
    fn wait_again(&self, run_id: &str, now: i64) -> Result<(), crate::backend::storage::StoreError> {
        if self.store.job_run_get(run_id)?.is_some_and(|r| r.state != state::PENDING) {
            self.store.job_run_set_undelivered(run_id, state::PENDING, reason::TARGET_STOPPED, now)?;
        }
        Ok(())
    }

    /// End a pending fire whose next fire time passed, or whose job is gone.
    pub fn expire_pending(&self, run_id: &str) {
        if let Err(e) = self.store.job_run_end_one_pending(run_id, reason::EXPIRED, now_ms()) {
            tracing::warn!(run_id, error = %e, "jobs: couldn't expire a pending fire");
        }
        self.run_changed(run_id);
    }

    /// This channel's pending fires still waiting for their agent.
    pub fn waiting_here(&self) -> Vec<JobRun> {
        self.store
            .job_runs_open_recorded_by(&self.channel, SOURCE_CRON, &[state::PENDING])
            .unwrap_or_default()
            .into_iter()
            .filter(|r| r.ended_at_ms.is_none())
            .collect()
    }

    /// A run reached its agent: running from now, with the pane's account,
    /// and its turn followed to the end. `target_agent_uid` becomes the UID
    /// of the agent whose pane took it (a job created by name records none),
    /// so that agent can report the run.
    ///
    /// A pane on another instance (another channel took it) sends its turn
    /// events to that instance's broker, so that instance follows the run
    /// ([`Self::follow_forwarded`], #1988). This one only watches the row:
    /// a receiver too old to follow is closed after the no-turn timeout.
    pub(crate) fn mark_running(&self, run_id: &str, target_uid: &str, block_id: &str, now: i64) {
        let pane = self.pane(block_id);
        let remote = !block_id.is_empty() && self.mstore.is_some() && !pane.found && !registered_here(block_id);
        if remote && self.followed_elsewhere(run_id) {
            // The receiver marked it running with its pane's account.
            self.follower.watch(run_id, now);
            return;
        }
        let receiver = [pane.agent_uid.as_str(), registered_uid(block_id).as_deref().unwrap_or(""), target_uid]
            .into_iter()
            .find(|u| !u.is_empty())
            .unwrap_or("")
            .to_string();
        let (account, provider) = (pane.account, pane.provider);
        if let Err(e) = self.store.job_run_mark_running(run_id, &receiver, block_id, &account, &provider, now) {
            tracing::warn!(run_id, error = %e, "jobs: couldn't mark a run running");
            return;
        }
        if block_id.is_empty() {
            // Delivered with no pane to follow (a relay answer names none):
            // nothing would ever close it, and a restart would call it
            // interrupted. It ran as far as AgentMux can tell (#5390).
            self.turn_finished(run_id, infra::OK, None, "delivered; AgentMux can't follow this run's turn");
            return;
        }
        if remote {
            // No transcript link: it wouldn't resolve here.
            self.follower.watch(run_id, now);
            return;
        }
        let _ = self.store.job_run_add_links(run_id, &json!({ "transcript": { "block_id": block_id } }));
        self.follower.arm(block_id, run_id, now, self.stop_at_usd(run_id, &provider));
    }

    /// Who a pane belongs to (its `agentId`, the agent's UID), the account
    /// it runs on (`agent:run_account`) and its provider.
    fn pane(&self, block_id: &str) -> Pane {
        let Some(mstore) = &self.mstore else { return Pane::default() };
        if block_id.is_empty() {
            return Pane::default();
        }
        let Ok(Some(block)) = mstore.get::<crate::backend::obj::Block>(block_id) else {
            return Pane::default();
        };
        let account = crate::backend::obj::meta_get_string(
            &block.meta,
            crate::backend::agent_state::RUN_ACCOUNT_META_KEY,
            "",
        );
        let agent_uid = crate::backend::obj::meta_get_string(&block.meta, "agentId", "");
        let provider = match mstore.agent_def_get(&agent_uid) {
            Ok(Some(def)) if !agent_uid.is_empty() => crate::backend::providers::resolve_provider_alias(&def.provider).to_string(),
            _ => String::new(),
        };
        Pane { found: true, agent_uid, account, provider }
    }

    /// Write the collapsed skip for slots missed while AgentMux was off or the
    /// computer slept (`why`, §3.2): `count` slots from `first_slot_ms`.
    pub fn record_missed(&self, job: &crate::backend::storage::cron::CronJob, first_slot_ms: i64, count: i64, why: &str) {
        if count <= 0 {
            return;
        }
        let Begin::Run(id) = self.begin_cron(job, TRIGGER_SCHEDULE, Some(first_slot_ms), BY_SCHEDULER) else {
            return;
        };
        if let Err(e) = self.store.job_run_skip(&id, why, count, now_ms()) {
            tracing::warn!(job_id = %job.id, error = %e, "jobs: couldn't record missed slots");
        }
        self.changed(&job.id);
    }

    /// A person pressed Stop on the agent in `block_id`, which holds the messages of the `held` runs. Said before the
    /// process is touched, so the turn end finds it.
    pub fn person_stopped(&self, block_id: &str, held: &[String]) {
        if let Err(e) = self.store.job_runs_note_stopped(block_id, held) {
            tracing::warn!(block_id, error = %e, "jobs: couldn't record a person's stop on its runs");
        }
    }

    /// The followed turn was refused for `why`: said on the run before it is closed.
    pub fn turn_refused(&self, run_id: &str, why: &str) {
        if let Err(e) = self.store.job_run_note_refused(run_id, why, &format!("{}{why}", policy::NOT_FINISHED)) {
            tracing::warn!(run_id, error = %e, "jobs: couldn't record a refused turn");
        }
    }

    /// The followed turn ended (or never showed up).
    pub fn turn_finished(&self, run_id: &str, infra_status: &str, cost: Option<RunCost>, summary: &str) {
        self.close_run(run_id, infra_status, cost, summary, None);
    }

    /// A run with no separate report (a Drone run): closes the row, decides retries as before, then records its
    /// outcome. The outcome is written after `maybe_retry` so a transient infrastructure failure can still be
    /// retried before the run is marked `failed`.
    pub fn turn_finished_with_outcome(
        &self,
        run_id: &str,
        infra_status: &str,
        cost: Option<RunCost>,
        summary: &str,
        outcome: &str,
    ) {
        self.close_run(run_id, infra_status, cost, summary, Some(outcome));
    }

    fn close_run(&self, run_id: &str, infra_status: &str, cost: Option<RunCost>, summary: &str, outcome: Option<&str>) {
        // Only the call that closes the row retries and reaps: a run stopped on
        // purpose (overlap, timeout) is already closed, and its turn ending later
        // must not file a retry of a run nobody wants again.
        match self.store.job_run_finish(run_id, infra_status, cost, summary, now_ms()) {
            Ok(true) => {
                self.maybe_retry(run_id);
                self.reap_worker(run_id);
                if let Some(outcome) = outcome {
                    if let Err(e) = self.store.job_run_report(run_id, outcome, summary, &Value::Null) {
                        tracing::warn!(run_id, error = %e, "jobs: couldn't record a run's outcome");
                    }
                }
            }
            // Closed already (a stop): the money was spent all the same, and the daily caps count it.
            Ok(false) => self.late_cost(run_id, cost),
            Err(e) => tracing::warn!(run_id, error = %e, "jobs: couldn't close a run"),
        }
        self.run_changed(run_id);
        pending_wake().notify_one();
    }

    fn late_cost(&self, run_id: &str, cost: Option<RunCost>) {
        let Some(cost) = cost else { return };
        if let Err(e) = self.store.job_run_late_cost(run_id, cost) {
            tracing::warn!(run_id, error = %e, "jobs: couldn't record a stopped run's cost");
        }
    }

    /// A Drone run ended and no step of it could have spent anything.
    pub fn drone_spent_nothing(&self, run_id: &str) {
        if let Err(e) = self.store.job_run_cost_is_nothing(run_id) {
            tracing::warn!(run_id, error = %e, "jobs: couldn't record that a run cost nothing");
        }
        self.run_changed(run_id);
    }

    pub(crate) fn turn_bound(&self, run_id: &str, turn_id: i64, partial: bool) {
        if let Err(e) = self.store.job_run_bind_turn(run_id, turn_id, partial) {
            tracing::warn!(run_id, error = %e, "jobs: couldn't record a run's turn");
        }
    }

    /// A Drone run started: its `manual` row, running, linked to the run.
    pub fn drone_started(
        &self,
        drone_run_id: &str,
        drone_id: &str,
        drone_name: &str,
        started_at_ms: i64,
        trigger: &Value,
    ) -> Option<String> {
        self.drone_started_by(drone_run_id, drone_id, drone_name, started_at_ms, trigger, BY_OPERATOR)
    }

    /// [`Self::drone_started`] for a run somebody other than the operator started: `triggered_by` is
    /// the agent's id (an agent that fires a drone with `Drone` is recorded as itself).
    pub fn drone_started_by(
        &self,
        drone_run_id: &str,
        drone_id: &str,
        drone_name: &str,
        started_at_ms: i64,
        trigger: &Value,
        triggered_by: &str,
    ) -> Option<String> {
        let mut run = self.row(drone_id, SOURCE_DRONE, drone_name, TRIGGER_MANUAL, started_at_ms);
        run.state = state::RUNNING.to_string();
        run.triggered_by = triggered_by.to_string();
        run.links = json!({
            "drone_run_id": drone_run_id,
            "channel": crate::backend::reactive::registry::local_channel_id(),
        });
        add_trigger_digest(&mut run.links, trigger);
        match self.store.job_run_insert(&run) {
            Ok(true) => {
                self.changed(drone_id);
                Some(run.id)
            }
            Ok(false) => None,
            Err(e) => {
                tracing::warn!(drone_id, error = %e, "jobs: couldn't record a Drone run");
                None
            }
        }
    }

    /// A job's `drone` action started Drone run `drone_run_id`: the job's
    /// own row (made when the fire began) runs from now and links to it, and
    /// `drone_finished` closes it. No transcript: the run is the Drone's.
    pub fn drone_attached(&self, run_id: &str, drone_run_id: &str, trigger: &Value, now: i64) {
        if let Err(e) = self.store.job_run_mark_running(run_id, "", "", "", "", now) {
            tracing::warn!(run_id, error = %e, "jobs: couldn't mark a Drone run running");
            return;
        }
        let mut links = json!({
            "drone_run_id": drone_run_id,
            "channel": crate::backend::reactive::registry::local_channel_id(),
        });
        add_trigger_digest(&mut links, trigger);
        if let Err(e) = self.store.job_run_add_links(run_id, &links) {
            tracing::warn!(run_id, error = %e, "jobs: couldn't link a Drone run");
        }
        self.run_changed(run_id);
    }

    /// A one-step Message drone delivered to a pane: follow the receiver's turn to finish the job's ledger row, as the
    /// old message action did, recording the receiver so it can report the run and counting the turn's cost on it.
    pub fn follow_message_delivery(&self, run_id: &str, target_uid: &str, block_id: &str, now: i64) {
        self.mark_running(run_id, target_uid, block_id, now);
        self.run_changed(run_id);
    }

    /// Note the worker a Drone run's Spawn step opened, so closing the run reaps it unless it is kept.
    pub fn note_worker(&self, run_id: &str, block_id: &str, def_id: &str, keep: bool) {
        if block_id.is_empty() {
            return;
        }
        if let Err(e) = self.store.job_run_add_links(
            run_id,
            &json!({ "worker": { "block_id": block_id, "def_id": def_id, "keep": keep } }),
        ) {
            tracing::warn!(run_id, error = %e, "jobs: couldn't note a Drone run's worker");
        }
    }

    /// A job's `drone` action with `run_on` started a run on another machine: the job's row runs from `now` (so its timeout
    /// applies) and links to the remote run. The row is closed by whoever follows that run.
    pub fn run_on_attached(&self, run_id: &str, host: &str, remote_run: &str, now: i64) {
        if let Err(e) = self.store.job_run_mark_running(run_id, "", "", "", "", now) {
            tracing::warn!(run_id, error = %e, "jobs: couldn't mark a run_on run running");
            return;
        }
        if let Err(e) = self.store.job_run_add_links(run_id, &json!({ "run_on": { "host": host, "run_id": remote_run } })) {
            tracing::warn!(run_id, error = %e, "jobs: couldn't link a run_on run");
        }
        self.run_changed(run_id);
    }

    /// Whether the job's row `run_id` is still open (not ended). A row that can't be read counts as open.
    pub fn run_is_open(&self, run_id: &str) -> bool {
        !matches!(self.store.job_run_get(run_id), Ok(Some(r)) if r.ended_at_ms.is_some())
    }

    /// A Drone run ended: `ok` and the summed cost of its Agent blocks, or
    /// `error` with its message. Its ledger row concludes `ok` or `failed`
    /// because no separate report sets a Drone run's outcome.
    pub fn drone_finished(
        &self,
        run_id: &str,
        ok: bool,
        block_states: &std::collections::HashMap<String, crate::backend::storage::drone_types::BlockState>,
        error: &str,
    ) {
        let infra_status = if ok { infra::OK } else { infra::ERROR };
        let outcome = if ok { "ok" } else { "failed" };
        self.turn_finished_with_outcome(run_id, infra_status, Some(drone_cost(block_states)), error, outcome);
    }

    /// A Drone run was cancelled: its row closes `interrupted` with the reason,
    /// unless whoever stopped it (a timeout, `cancel_other`) closed it already.
    pub fn drone_stopped(
        &self,
        run_id: &str,
        block_states: &std::collections::HashMap<String, crate::backend::storage::drone_types::BlockState>,
        reason: &str,
    ) {
        self.turn_finished(run_id, infra::INTERRUPTED, Some(drone_cost(block_states)), reason);
    }

    /// After a restart: close what this channel left open (§3.2). Cron runs
    /// still `scheduled` or `running`, and Drone runs still `running`, were
    /// interrupted, in the ledger and in `db_drone_runs`; so were the runs
    /// it followed for another channel (#1988). A run another channel
    /// follows goes on there, and is watched again from here. Pending fires
    /// stay: they wait for their agent across a restart. Call before the
    /// scheduler starts.
    pub fn recover_after_restart(&self) -> usize {
        self.recover_after_restart_except(&std::collections::HashSet::new())
    }

    /// The open ledger row of Drone run `drone_run_id`, written by this channel:
    /// the one a run taken up again after a restart goes on under.
    pub fn open_run_of_drone(&self, drone_run_id: &str) -> Option<String> {
        let sources: [(&str, &[&str]); 2] = [(SOURCE_CRON, &[state::SCHEDULED, state::RUNNING]), (SOURCE_DRONE, &[state::RUNNING])];
        sources
            .into_iter()
            .flat_map(|(source, states)| self.store.job_runs_open_recorded_by(&self.channel, source, states).unwrap_or_default())
            .find(|r| r.links["drone_run_id"].as_str() == Some(drone_run_id))
            .map(|r| r.id)
    }

    /// The ledger row of Drone run `drone_run_id` when it has ended, whichever version of AgentMux ended it.
    pub fn ended_run_of_drone(&self, drone_run_id: &str) -> Option<JobRun> {
        self.store.job_run_ended_for_drone(drone_run_id).unwrap_or_else(|e| {
            tracing::warn!(drone_run_id, error = %e, "jobs: couldn't ask whether a Drone run ended");
            None
        })
    }

    /// [`recover_after_restart`](Self::recover_after_restart), except that the
    /// Drone runs in `resuming` (by Drone run id) are being taken up again from
    /// their checkpoints: their rows stay open, in the ledger and in
    /// `db_drone_runs`, and they finish as any run does.
    pub fn recover_after_restart_except(&self, resuming: &std::collections::HashSet<String>) -> usize {
        let now = now_ms();
        let is_resuming = |r: &JobRun| r.links["drone_run_id"].as_str().is_some_and(|d| resuming.contains(d));
        let open = |source: &str, states: &[&str]| {
            self.store.job_runs_open_recorded_by(&self.channel, source, states).unwrap_or_else(|e| {
                tracing::warn!(error = %e, "jobs: couldn't read open runs");
                Vec::new()
            })
        };
        let mut closed = 0;
        let followed_here = self.store.job_runs_open_followed_by(&self.channel).unwrap_or_else(|e| {
            tracing::warn!(error = %e, "jobs: couldn't read followed runs");
            Vec::new()
        });
        // A run waiting for a place (overlap, group, the global limit, a retry's
        // backoff) never started: it stays open for the scheduler to start.
        let (ours, followed_elsewhere): (Vec<JobRun>, Vec<JobRun>) = open(SOURCE_CRON, &[state::SCHEDULED, state::RUNNING])
            .into_iter()
            .filter(|r| !(r.state == state::SCHEDULED && reason::WAITING.contains(&r.reason.as_str())))
            .partition(|r| remote::followed_by(r).is_none_or(|f| f.channel == self.channel));
        for run in &followed_elsewhere {
            self.follower.watch(&run.id, now);
        }
        let stale = ours.into_iter().chain(open(SOURCE_DRONE, &[state::RUNNING])).chain(followed_here).filter(|r| !is_resuming(r));
        let mut jobs = std::collections::BTreeSet::new();
        for run in stale {
            if self.waits_for_kept(&run, now) {
                jobs.insert(run.job_id);
                continue;
            }
            if self.store.job_run_finish(&run.id, infra::INTERRUPTED, None, "AgentMux restarted during this run", now).unwrap_or(false) {
                closed += 1;
                // It had started and said no cost: with a retry to follow, its cap counts toward the day.
                if run.state == state::RUNNING {
                    let _ = self.store.job_run_add_links(&run.id, &json!({ "cut_by_restart": true }));
                }
                // A crash is the infrastructure's failure, which is what a job's retries are for.
                self.maybe_retry(&run.id);
                jobs.insert(run.job_id);
            }
        }
        if let Some(mstore) = &self.mstore {
            let except: Vec<String> = resuming.iter().cloned().collect();
            match mstore.drone_runs_mark_interrupted(DRONE_STATUS_INTERRUPTED, now, &except) {
                Ok(n) if n > 0 => tracing::info!(count = n, "jobs: Drone runs interrupted by the restart marked"),
                Ok(_) => {}
                Err(e) => tracing::warn!(error = %e, "jobs: couldn't mark interrupted Drone runs"),
            }
        }
        if closed > 0 {
            tracing::info!(count = closed, "jobs: closed runs left open by the restart");
        }
        if !jobs.is_empty() {
            self.changed("");
            for job_id in jobs {
                self.changed(&job_id);
            }
        }
        closed
    }
}

/// Whether a pending fire's failed delivery is retried at the next wake or
/// sweep rather than closing the run: the same classification as the
/// held-jekt replay (`server::jekt_held`), plus an account out of quota
/// (`HoldReason::Limited`), which clears at its reset.
fn retry_later(error: &str) -> bool {
    crate::backend::reactive::is_transient_delivery_error(error)
        || crate::backend::reactive::is_spawn_gate_refusal(error)
        || error.contains(crate::identity::resolver::MODEL_ROUTE_UNUSABLE_MARK)
        || crate::backend::reactive::is_unavailable_refusal(error)
        || error.contains("out of quota")
        || error.contains("usage limit")
}

/// Note what started a Drone run without keeping it: its size and SHA-256,
/// so the ledger shows that two runs had the same input (the body can hold
/// text nobody should keep; real-world jobs spec D11). `Null` is no input.
fn add_trigger_digest(links: &mut Value, trigger: &Value) {
    use sha2::{Digest, Sha256};
    if trigger.is_null() {
        return;
    }
    let body = trigger.to_string();
    links["trigger"] = json!({ "sha256": hex::encode(Sha256::digest(body.as_bytes())), "bytes": body.len() });
}

/// The summed `cost_usd` of a Drone run's blocks: only Agent blocks report
/// one, in their output (`drone/executor/blocks/agent.rs`). Known only when
/// at least one block reported a cost.
pub fn drone_cost(block_states: &std::collections::HashMap<String, crate::backend::storage::drone_types::BlockState>) -> RunCost {
    let mut cost = RunCost::default();
    let mut unknown = false;
    for b in block_states.values() {
        let Some(out) = &b.output else { continue };
        match out.get("cost_usd") {
            Some(said) if said.is_null() => unknown = true,
            Some(said) => {
                if let Some(usd) = said.as_f64() {
                    cost.cost_usd += usd;
                    cost.cost_known = true;
                }
            }
            None => {}
        }
        // What the block's earlier runs in this run cost (a loop, a for-each): its state holds the last one.
        if let Some(usd) = out.get("earlier_cost_usd").and_then(|v| v.as_f64()) {
            cost.cost_usd += usd;
            cost.cost_known = true;
        }
        if let Some(t) = out.pointer("/tokens/output").and_then(|v| v.as_i64()) {
            cost.output_tokens += t;
        }
    }
    cost.cost_known &= !unknown;
    cost
}

/// Missed slots of a job's `schedule` after `base_ms` and before `now_ms`:
/// the newest, and the earlier ones as `(first, count)`. The newest is the
/// schedule's last slot before now, found directly, so it is right after any
/// downtime; only the count of earlier ones stops at `cap`, so a one-minute
/// job off for a year costs bounded work.
pub fn missed_slots(
    schedule: &crate::backend::cron::schedule::JobSchedule,
    base_ms: i64,
    now_ms: i64,
    cap: usize,
) -> Option<(i64, Option<(i64, i64)>)> {
    let newest = schedule.prev_before(now_ms)?;
    if newest <= base_ms {
        return None;
    }
    let mut first = None;
    let mut count: i64 = 0;
    for ms in schedule.after(base_ms).take(cap) {
        if ms >= newest {
            break;
        }
        first.get_or_insert(ms);
        count += 1;
    }
    Some((newest, first.map(|f| (f, count))))
}

/// Whether the agent with `uid` is registered by another channel's
/// AgentMux on this computer and that process is alive: the cross-channel
/// tier the inject path forwards to (Tier 2b, the host-global shared
/// registry). A pending fire whose agent lives there is delivered through
/// it, rather than expiring here unseen.
pub fn registered_in_another_channel(shared_dir: &std::path::Path, uid: &str, channel: &str) -> bool {
    !uid.is_empty()
        && crate::backend::reactive::registry::list_all_shared(shared_dir)
            .iter()
            .any(|e| e.uid == uid && e.channel != channel && e.srv_alive())
}

/// The job's next fire time after `slot_ms`: when a pending fire for that
/// slot expires (§5.2). `None` for a job whose trigger has no later slot or
/// doesn't read.
pub fn next_slot_after(job: &crate::backend::storage::cron::CronJob, slot_ms: i64) -> Option<i64> {
    crate::backend::cron::schedule::JobSchedule::of(job).ok()?.next_after(slot_ms)
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
