// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Mutex;

use super::*;
use crate::backend::cron::test_job;
use crate::backend::jobs::{RunLedger, CATCH_UP_LATEST, CATCH_UP_SKIP};
use crate::backend::mps::Broker;
use crate::backend::storage::job_runs::JobRun;
use crate::backend::storage::store::Store;

const MIN: i64 = 60_000;
const HOUR: i64 = 60 * MIN;
/// 2026-10-23T09:00:00Z.
const NINE: i64 = 1_792_746_000_000;

/// The computer sleeps through a slot: the wall clock moves on, the timer doesn't.
#[tokio::test(start_paused = true)]
async fn a_wait_ends_soon_after_waking_however_long_the_computer_slept() {
    let wall = AtomicI64::new(0);
    let looks = AtomicI64::new(0);
    let began = tokio::time::Instant::now();
    until(2 * HOUR, || {
        // Asleep for an hour and a half between the first look and the second.
        if looks.fetch_add(1, Ordering::SeqCst) == 1 {
            wall.store(90 * MIN, Ordering::SeqCst);
        }
        wall.load(Ordering::SeqCst) + began.elapsed().as_millis() as i64
    })
    .await;
    let awake = began.elapsed().as_millis() as i64;
    assert!((30 * MIN - STEP_MS..=30 * MIN + STEP_MS).contains(&awake), "waited {awake} ms awake");
}

/// The clock is set back while a schedule waits: the wait goes on to the slot's time, and ends once.
#[tokio::test(start_paused = true)]
async fn a_clock_set_back_during_the_wait_makes_it_longer() {
    let back = AtomicI64::new(0);
    let looks = AtomicI64::new(0);
    let began = tokio::time::Instant::now();
    until(HOUR, || {
        if looks.fetch_add(1, Ordering::SeqCst) == 10 {
            back.store(20 * MIN, Ordering::SeqCst);
        }
        began.elapsed().as_millis() as i64 - back.load(Ordering::SeqCst)
    })
    .await;
    assert_eq!(began.elapsed().as_millis() as i64, HOUR + 20 * MIN);
}

#[test]
fn a_clock_set_back_after_a_slot_fired_never_comes_to_that_slot_again() {
    let hourly = JobSchedule::cron("0 * * * *", "UTC").unwrap();
    for back in [1_000, 10 * MIN, 5 * HOUR] {
        let from = look_from(Some(NINE), NINE - back, 90_000);
        assert_eq!(hourly.next_after(from), Some(NINE + HOUR), "set back by {back} ms");
    }
}

#[test]
fn a_clock_that_was_days_ahead_does_not_stop_the_schedule_once_it_is_right_again() {
    let hourly = JobSchedule::cron("0 * * * *", "UTC").unwrap();
    let from = look_from(Some(NINE + 400 * 24 * HOUR), NINE + MIN, 90_000);
    assert_eq!(hourly.next_after(from), Some(NINE + HOUR));
}

#[test]
fn a_slot_a_little_late_fires_as_scheduled() {
    let hourly = JobSchedule::cron("0 * * * *", "UTC").unwrap();
    let on_time = Woke::Fire { slot_ms: NINE, earlier: None };
    assert_eq!(woke(&hourly, NINE, 10_000, NINE + 10_000), on_time);
    assert_eq!(woke(&hourly, NINE, 10_000, NINE + 10_000 + LATE_GRACE_MS), on_time);
    assert_eq!(woke(&hourly, NINE, 10_000, NINE + 10_001 + LATE_GRACE_MS), Woke::Missed(Missed { newest_ms: NINE, earlier: None }));
}

#[test]
fn a_slot_due_just_as_the_computer_wakes_fires_and_the_ones_before_it_were_missed() {
    let hourly = JobSchedule::cron("0 * * * *", "UTC").unwrap();
    assert_eq!(woke(&hourly, NINE, 0, NINE + 3 * HOUR + MIN), Woke::Fire { slot_ms: NINE + 3 * HOUR, earlier: Some((NINE, 3)) });
    assert_eq!(woke(&hourly, NINE, 0, NINE + 3 * HOUR + 30 * MIN), Woke::Missed(Missed { newest_ms: NINE + 3 * HOUR, earlier: Some((NINE, 3)) }));
}

#[test]
fn a_one_time_job_runs_when_the_computer_wakes_up_to_a_day_after_its_time() {
    let once = JobSchedule::Once { at_ms: NINE };
    assert_eq!(woke(&once, NINE, 0, NINE + 8 * HOUR), Woke::Fire { slot_ms: NINE, earlier: None });
    assert_eq!(woke(&once, NINE, 0, NINE + ONCE_LATE_LIMIT_MS), Woke::Fire { slot_ms: NINE, earlier: None });
    assert_eq!(woke(&once, NINE, 0, NINE + ONCE_LATE_LIMIT_MS + 1), Woke::Missed(Missed { newest_ms: NINE, earlier: None }));
}

struct Rig {
    _dir: tempfile::TempDir,
    store: Arc<Store>,
    sched: Arc<CronScheduler>,
    job: CronJob,
    delivered: Arc<Mutex<usize>>,
}

/// An hourly job with the given policy, on a scheduler whose deliveries all arrive.
fn rig(catch_up: &str, max_age_secs: Option<i64>) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open_identity_store(&dir.path().join("identity-store.db")).unwrap());
    let broker = Arc::new(Broker::new());
    let sched = CronScheduler::new(Some(store.clone()), reqwest::Client::new(), String::new(), String::new(), broker.clone());
    let ledger = RunLedger::new(store.clone(), None, broker);
    ledger.install_jobs(store.clone());
    sched.install_runs(ledger);
    let delivered: Arc<Mutex<usize>> = Arc::default();
    let count = delivered.clone();
    sched.install_delivery(Arc::new(move |_, _| {
        *count.lock().unwrap() += 1;
        Box::pin(async { serde_json::json!({ "success": true, "block_id": "b1" }) })
    }));
    let mut job = test_job("j", "check the build", "AgentY", "uid-y", "uid-creator");
    job.expression = "0 * * * *".to_string();
    job.catch_up = catch_up.to_string();
    job.created_at = NINE / 1000 - 86_400;
    job.max_age_secs = max_age_secs;
    store.cron_create(&job).unwrap();
    Rig { _dir: dir, store, sched, job, delivered }
}

impl Rig {
    /// The wait for the 09:00 slot ended at `now`.
    async fn wakes_at(&self, now: i64) -> (i64, bool) {
        let schedule = JobSchedule::of(&self.job).unwrap();
        self.sched.fire_after_wait(&self.job, &schedule, NINE, 0, now).await
    }

    fn delivered(&self) -> usize {
        *self.delivered.lock().unwrap()
    }

    fn runs(&self) -> Vec<JobRun> {
        self.store.job_runs_for_job("j", 100, None).unwrap()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_skip_job_records_the_slots_it_slept_through_and_does_not_run() {
    let rig = rig(CATCH_UP_SKIP, None);
    assert_eq!(rig.wakes_at(NINE + 2 * HOUR + 30 * MIN).await, (NINE + 2 * HOUR, false));
    assert_eq!(rig.delivered(), 0);
    let runs = rig.runs();
    assert_eq!(runs.len(), 1, "one collapsed row: {runs:?}");
    assert_eq!((runs[0].reason.as_str(), runs[0].skip_count), (reason::COMPUTER_ASLEEP, 3));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_latest_job_runs_once_on_waking_as_a_catch_up() {
    let rig = rig(CATCH_UP_LATEST, None);
    assert_eq!(rig.wakes_at(NINE + 2 * HOUR + 30 * MIN).await, (NINE + 2 * HOUR, true));
    assert_eq!(rig.delivered(), 1);
    let runs = rig.runs();
    let caught = runs.iter().find(|r| r.trigger == jobs::TRIGGER_CATCH_UP).expect("the catch-up run");
    assert_eq!(caught.scheduled_for_ms, Some(NINE + 2 * HOUR));
    assert_eq!(runs.iter().find(|r| r.reason == reason::COMPUTER_ASLEEP).map(|r| r.skip_count), Some(2));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_job_that_expired_while_the_computer_slept_does_not_run() {
    let rig = rig(CATCH_UP_LATEST, Some(86_400 + 3_600));
    assert_eq!(rig.wakes_at(NINE + 2 * HOUR + 30 * MIN).await, (NINE + 2 * HOUR, false));
    assert_eq!(rig.delivered(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_slot_on_time_runs_as_scheduled_whatever_the_policy() {
    for policy in [CATCH_UP_SKIP, CATCH_UP_LATEST] {
        let rig = rig(policy, None);
        assert_eq!(rig.wakes_at(NINE + 5_000).await, (NINE, true));
        assert_eq!(rig.delivered(), 1);
        assert_eq!(rig.runs()[0].trigger, jobs::TRIGGER_SCHEDULE);
    }
}
