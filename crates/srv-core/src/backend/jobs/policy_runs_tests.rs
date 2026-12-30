// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! A job's policy at work through the scheduler and the ledger: overlap,
//! concurrency groups, the global limit, the timeout, retries, and the
//! `task` and `spawn` actions (SPEC_JOBS_AND_TEMPLATES_2026_10_24.md §5.1, §8).

use super::*;
use crate::backend::cron::ActionOutcome;
use crate::backend::jobs::definition::{CatchUp, Overlap};
use crate::backend::storage::cron::CronJob;
use crate::backend::storage::job_runs::reason;

/// The first slot of these tests: the next whole hour of the real clock. The scheduler reads that clock itself, and ends a
/// waiting run once its job's next slot has passed, so a fixed date would work only until that day.
static SLOT0: std::sync::LazyLock<i64> = std::sync::LazyLock::new(|| (agentmux_common::time::now_ms() / 3_600_000 + 1) * 3_600_000);

fn slot(n: i64) -> Slot {
    Slot::Scheduled(*SLOT0 + n * 60_000)
}

/// A job stored with `edit` applied.
fn make(rig: &Rig, id: &str, edit: impl FnOnce(&mut CronJob)) -> CronJob {
    let mut job = test_job(id, "check the build", "AgentY", "uid-y", "uid-creator");
    job.expression = "0 * * * *".to_string();
    edit(&mut job);
    rig.store.cron_create(&job).unwrap();
    job
}

fn states(rig: &Rig, job: &str) -> Vec<(String, String)> {
    let mut runs = rig.runs(job);
    runs.reverse();
    runs.into_iter().map(|r| (r.state, r.reason)).collect()
}

fn interrupts(rig: &Rig) -> Arc<Mutex<Vec<String>>> {
    let seen: Arc<Mutex<Vec<String>>> = Arc::default();
    let sink = seen.clone();
    rig.ledger.install_interrupt(Arc::new(move |block: &str| sink.lock().unwrap().push(block.to_string())));
    seen
}

fn end(rig: &Rig, run_id: &str) {
    rig.ledger.turn_finished(run_id, infra::OK, None, "");
}

/// A run the agent reported on before its turn was refused: still not run again, however its report reads.
#[tokio::test(flavor = "multi_thread")]
async fn a_report_does_not_make_a_refused_run_retryable() {
    let rig = rig();
    let job = make(&rig, "j-refused", |j| j.policy.retries = 2);
    let run = rig.sched.fire(&job, slot(0)).await.run_id.unwrap();
    rig.store.job_run_report(&run, "ok", "posted it, then hit a rate limit", &serde_json::Value::Null).unwrap();
    assert!(!rig.ledger.turn_refused(&run, "Usage limit reached", false));
    rig.ledger.turn_finished(&run, infra::ERROR, None, "not finished: Usage limit reached");

    assert_eq!(rig.runs("j-refused").len(), 1, "no retry");
    let summary = rig.store.job_run_get(&run).unwrap().unwrap().summary;
    assert_eq!(summary, "not finished: Usage limit reached. Reported first: posted it, then hit a rate limit");
}

// ── refused turns ───────────────────────────────────────────────────────

fn run_of(rig: &Rig, id: &str) -> crate::backend::storage::job_runs::JobRun {
    rig.store.job_run_get(id).unwrap().unwrap()
}

/// Fire `job` and have its turn refused before any work; the run is noted as one message.
async fn refused(rig: &Rig, job: &CronJob, at: Option<i64>) -> String {
    let id = match at {
        Some(n) => rig.sched.fire(job, slot(n)).await.run_id.unwrap(),
        None => rig.sched.run_now(job, "operator").await.run_id.unwrap(),
    };
    rig.store.job_run_add_links(&id, &serde_json::json!({ "send_again": { "owner": "" } })).unwrap();
    assert!(rig.ledger.turn_refused(&id, "Not signed in", true));
    id
}

fn due(rig: &Rig, id: &str) {
    let wait = serde_json::json!({ "refused_wait": { "why": "Not signed in", "not_before_ms": 0 } });
    rig.store.job_run_add_links(id, &wait).unwrap();
}

/// Refused before any work, the run waits and is then sent again, once, without counting as another fire.
#[tokio::test(flavor = "multi_thread")]
async fn a_run_refused_before_any_work_waits_and_is_sent_again() {
    let rig = rig();
    *rig.present.lock().unwrap() = true;
    let job = make(&rig, "j-wait", |j| j.policy.retries = 2);
    let id = refused(&rig, &job, Some(0)).await;
    let run = run_of(&rig, &id);
    assert_eq!((run.state.as_str(), run.reason.as_str(), run.ended_at_ms), (state::PENDING, reason::REFUSED, None));
    assert_eq!(rig.sched.deliver_pending().await, 0, "not at once");

    due(&rig, &id);
    rig.answer(DELIVERED);
    assert_eq!(rig.sched.deliver_pending().await, 1);
    assert_eq!(run_of(&rig, &id).state, state::RUNNING);
    assert_eq!(rig.runs("j-wait").len(), 1, "the same run, no retry");
    assert_eq!(rig.fire_count("j-wait"), 1);
}

/// A try that started the drone and reached nobody leaves the run waiting as refused: a Run now is not ended at once.
#[tokio::test(flavor = "multi_thread")]
async fn a_try_that_reaches_nobody_leaves_a_refused_run_waiting() {
    let rig = rig();
    *rig.present.lock().unwrap() = true;
    let job = make(&rig, "j-nobody", |_| {});
    let id = refused(&rig, &job, None).await;
    due(&rig, &id);
    let waiting = run_of(&rig, &id);
    // The try marks the run running as its drone starts, then fails.
    rig.store.job_run_mark_running(&id, "", "", "", "", *SLOT0).unwrap();
    let failed = crate::backend::cron::FireOutcome::Failed { error: "agent unavailable: signed out".to_string() };
    rig.ledger.record_pending_delivery(&waiting, &failed, 0);

    assert_eq!(rig.sched.deliver_pending().await, 0);
    let run = run_of(&rig, &id);
    assert_eq!((run.state.as_str(), run.reason.as_str(), run.ended_at_ms), (state::PENDING, reason::REFUSED, None));
    let next = run.links["refused_wait"]["not_before_ms"].as_i64().unwrap();
    assert!(next > agentmux_common::time::now_ms() + 4 * 60_000, "the next try is a full wait away");
}

/// The last run a schedule may have is still owed after a refusal, though the schedule is off.
#[tokio::test(flavor = "multi_thread")]
async fn the_last_allowed_run_is_still_sent_again() {
    let rig = rig();
    *rig.present.lock().unwrap() = true;
    let job = make(&rig, "j-last", |j| j.max_fires = Some(1));
    let id = refused(&rig, &job, Some(0)).await;
    due(&rig, &id);
    rig.answer(DELIVERED);
    assert_eq!(rig.sched.deliver_pending().await, 1, "{:?}", run_of(&rig, &id));
    assert_eq!(rig.sched.deliver_pending().await, 0, "once");
    assert_eq!(run_of(&rig, &id).state, state::RUNNING);
}

/// When the age limit comes before the next slot nothing replaces the run, though the schedule is off by then.
#[tokio::test(flavor = "multi_thread")]
async fn a_run_the_age_limit_leaves_alone_is_still_sent_again() {
    let rig = rig();
    *rig.present.lock().unwrap() = true;
    let mut job = make(&rig, "j-old", |_| {});
    let id = refused(&rig, &job, Some(0)).await;
    due(&rig, &id);
    job.max_age_secs = Some(1);
    rig.store.cron_update_definition(&job).unwrap();
    // As its own loop turns it off.
    rig.store.cron_set_enabled("j-old", false).unwrap();
    rig.answer(DELIVERED);
    assert_eq!(rig.sched.deliver_pending().await, 1, "{:?}", run_of(&rig, &id));
}

/// A person's pause ends the run at once, the last of its schedule too.
#[tokio::test(flavor = "multi_thread")]
async fn a_pause_ends_the_last_allowed_run() {
    let rig = rig();
    let job = make(&rig, "j-last-paused", |j| j.max_fires = Some(1));
    let id = refused(&rig, &job, Some(0)).await;
    rig.ledger.end_waiting_on_pause(&job);
    let run = run_of(&rig, &id);
    assert!(run.ended_at_ms.is_some());
    assert_eq!(run.summary, "not sent again: the schedule is paused");
}

/// What another channel noted to follow the refused try does not stay for the next.
#[tokio::test(flavor = "multi_thread")]
async fn a_waiting_run_is_followed_anew() {
    let rig = rig();
    let job = make(&rig, "j-followed", |_| {});
    let id = rig.sched.fire(&job, slot(0)).await.run_id.unwrap();
    let noted = serde_json::json!({ "send_again": { "owner": "" }, "followed_by_channel": "other", "followed_by_pid": 1 });
    rig.store.job_run_add_links(&id, &noted).unwrap();
    assert!(rig.ledger.turn_refused(&id, "Not signed in", true));
    let links = run_of(&rig, &id).links;
    assert!(links.get("followed_by_channel").is_none() && links.get("followed_by_pid").is_none(), "{links}");
}

/// A Run now refused at every try ends a day after its first fire, not after its latest.
#[tokio::test(flavor = "multi_thread")]
async fn a_day_runs_from_the_first_fire() {
    let rig = rig();
    *rig.present.lock().unwrap() = true;
    let job = make(&rig, "j-day", |_| {});
    let id = refused(&rig, &job, None).await;
    rig.store.job_run_mark_running(&id, "", "", "", "", agentmux_common::time::now_ms()).unwrap();
    assert!(rig.ledger.turn_refused(&id, "Not signed in", true));
    assert!(run_of(&rig, &id).links["waited_since_ms"].is_i64(), "the first fire's time is kept");

    let long_ago = agentmux_common::time::now_ms() - 25 * 3_600_000;
    rig.store.job_run_add_links(&id, &serde_json::json!({ "waited_since_ms": long_ago })).unwrap();
    assert_eq!(rig.sched.deliver_pending().await, 0);
    let run = run_of(&rig, &id);
    assert!(run.ended_at_ms.is_some());
    assert_eq!(run.summary, "not finished: Not signed in");
}

/// A one-time job past its age is over, refused or not.
#[tokio::test(flavor = "multi_thread")]
async fn a_one_time_job_past_its_age_sends_nothing_again() {
    let rig = rig();
    *rig.present.lock().unwrap() = true;
    let mut job = make(&rig, "j-aged", |j| {
        j.trigger_kind = "once".to_string();
        j.once_at_ms = Some(*SLOT0);
    });
    let id = refused(&rig, &job, Some(0)).await;
    due(&rig, &id);
    job.max_age_secs = Some(1);
    rig.store.cron_update_definition(&job).unwrap();

    assert_eq!(rig.sched.deliver_pending().await, 0);
    assert!(run_of(&rig, &id).ended_at_ms.is_some());
}

/// One run of a job waits, the newest; a Run now is not replaced.
#[tokio::test(flavor = "multi_thread")]
async fn only_the_newest_refused_run_waits() {
    let rig = rig();
    let job = make(&rig, "j-newest", |_| {});
    let first = refused(&rig, &job, Some(0)).await;
    let by_hand = refused(&rig, &job, None).await;
    let first = run_of(&rig, &first);
    assert_eq!((first.state.as_str(), first.reason.as_str()), (state::MISSED, reason::REFUSED));
    assert_eq!(first.summary, "not finished: Not signed in");

    let last = refused(&rig, &job, Some(1)).await;
    let by_hand = run_of(&rig, &by_hand);
    assert_eq!((by_hand.state.as_str(), by_hand.ended_at_ms), (state::PENDING, None), "never replaced");
    assert_eq!(run_of(&rig, &last).state, state::PENDING);
}

/// A schedule paused or deleted while a run waits: nothing is sent, and the run says so.
#[tokio::test(flavor = "multi_thread")]
async fn a_paused_or_deleted_schedule_sends_nothing_again() {
    let rig = rig();
    *rig.present.lock().unwrap() = true;
    let paused = make(&rig, "j-paused", |_| {});
    let deleted = make(&rig, "j-deleted", |_| {});
    let a = refused(&rig, &paused, Some(0)).await;
    let b = refused(&rig, &deleted, Some(0)).await;
    due(&rig, &a);
    due(&rig, &b);
    rig.store.cron_set_enabled("j-paused", false).unwrap();
    rig.store.cron_delete("j-deleted").unwrap();

    assert_eq!(rig.sched.deliver_pending().await, 0);
    assert_eq!(run_of(&rig, &a).summary, "not sent again: the schedule is off");
    assert_eq!(run_of(&rig, &b).summary, "not sent again: the schedule was deleted");
    assert!(run_of(&rig, &a).ended_at_ms.is_some() && run_of(&rig, &b).ended_at_ms.is_some());
}

/// A drone that does more than send one message is never run again.
#[tokio::test(flavor = "multi_thread")]
async fn a_run_not_noted_as_one_message_does_not_wait() {
    let rig = rig();
    let job = make(&rig, "j-not-noted", |_| {});
    let id = rig.sched.fire(&job, slot(0)).await.run_id.unwrap();
    assert!(!rig.ledger.turn_refused(&id, "Not signed in", true));
    assert_eq!(run_of(&rig, &id).state, state::RUNNING, "left to be finished");
}

// ── overlap ─────────────────────────────────────────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn overlap_skip_skips_the_slot_and_refuses_run_now() {
    let rig = rig();
    let job = make(&rig, "j-skip", |_| {});
    let first = rig.sched.fire(&job, slot(0)).await.run_id.unwrap();
    assert_eq!(rig.store.job_run_get(&first).unwrap().unwrap().state, state::RUNNING);

    let second = rig.sched.fire(&job, slot(1)).await;
    assert_eq!((second.run_id, second.outcome), (None, None));
    assert_eq!(states(&rig, "j-skip"), [("running".into(), "".into()), ("skipped".into(), "overlap".into())]);

    let now = rig.sched.run_now(&job, "operator").await;
    assert!(matches!(now.outcome, Some(crate::backend::cron::FireOutcome::Failed { ref error }) if error == OVERLAP_REFUSAL));
    assert_eq!(rig.runs("j-skip").len(), 2, "Run now leaves no row of its own");

    end(&rig, &first);
    let third = rig.sched.fire(&job, slot(2)).await;
    assert!(third.run_id.is_some(), "free again");
}

#[tokio::test(flavor = "multi_thread")]
async fn overlap_buffer_one_keeps_one_slot_and_starts_it_when_the_run_ends() {
    let rig = rig();
    let job = make(&rig, "j-buf", |j| j.policy.overlap = Overlap::BufferOne);
    let first = rig.sched.fire(&job, slot(0)).await.run_id.unwrap();

    let buffered = rig.sched.fire(&job, slot(1)).await;
    assert_eq!(buffered.waiting, Some(reason::OVERLAP));
    let skipped = rig.sched.fire(&job, slot(2)).await;
    assert_eq!((skipped.run_id, skipped.waiting), (None, None), "one place in the buffer");
    assert_eq!(
        states(&rig, "j-buf"),
        [("running".into(), "".into()), ("scheduled".into(), "overlap".into()), ("skipped".into(), "overlap".into())]
    );

    assert_eq!(rig.sched.run_policy_pass().await, 0, "the first is still running");
    end(&rig, &first);
    assert_eq!(rig.sched.run_policy_pass().await, 1);
    let second = rig.store.job_run_get(buffered.run_id.as_ref().unwrap()).unwrap().unwrap();
    assert_eq!((second.state.as_str(), second.reason.as_str()), (state::RUNNING, ""));
    assert_eq!(rig.seen.lock().unwrap().len(), 2, "delivered once each");
    assert!(
        rig.seen.lock().unwrap()[1].message.contains("(late)"),
        "a run that waited says when it was due"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn overlap_cancel_other_interrupts_the_old_run_and_starts_the_new_one() {
    let rig = rig();
    let stopped = interrupts(&rig);
    let job = make(&rig, "j-cancel", |j| j.policy.overlap = Overlap::CancelOther);
    let first = rig.sched.fire(&job, slot(0)).await.run_id.unwrap();
    let second = rig.sched.fire(&job, slot(1)).await.run_id.unwrap();

    let old = rig.store.job_run_get(&first).unwrap().unwrap();
    assert_eq!((old.state.as_str(), old.infra.as_str(), old.reason.as_str()), (state::FINISHED, infra::INTERRUPTED, reason::OVERLAP));
    assert_eq!(*stopped.lock().unwrap(), ["b1"], "the old run's turn was interrupted");
    assert_eq!(rig.store.job_run_get(&second).unwrap().unwrap().state, state::RUNNING);
}

/// A run stopped on purpose is closed already: its turn ending later files no
/// retry of it, however many retries the job has.
#[tokio::test(flavor = "multi_thread")]
async fn a_run_cancelled_on_purpose_is_not_retried_when_its_turn_ends() {
    let rig = rig();
    let _stopped = interrupts(&rig);
    let job = make(&rig, "j-cancel-retry", |j| {
        j.policy.overlap = Overlap::CancelOther;
        j.policy.retries = 2;
    });
    let first = rig.sched.fire(&job, slot(0)).await.run_id.unwrap();
    rig.sched.fire(&job, slot(1)).await.run_id.unwrap();

    rig.ledger.turn_finished(&first, infra::INTERRUPTED, None, "interrupted");
    rig.ledger.turn_finished(&first, infra::INTERRUPTED, None, "interrupted");
    let runs = rig.runs("j-cancel-retry");
    assert_eq!(runs.len(), 2, "no retry row: {:?}", states(&rig, "j-cancel-retry"));
    assert!(runs.iter().all(|r| r.links["retried_by"].is_null()));
}

/// The same retry is filed once, however often the end of its turn is seen.
#[tokio::test(flavor = "multi_thread")]
async fn a_failed_run_is_retried_once() {
    let rig = rig();
    let job = make(&rig, "j-once-retry", |j| j.policy.retries = 3);
    let first = rig.sched.fire(&job, slot(0)).await.run_id.unwrap();
    rig.ledger.turn_finished(&first, infra::INTERRUPTED, None, "process exited");
    rig.ledger.maybe_retry(&first);
    assert_eq!(rig.runs("j-once-retry").len(), 2, "{:?}", states(&rig, "j-once-retry"));
}

/// A job whose schedule is done (a one-time job after its time) is disabled,
/// not paused: its last run, if it was waiting for a place, still starts.
#[tokio::test(flavor = "multi_thread")]
async fn a_waiting_run_of_a_finished_one_time_job_still_starts() {
    let rig = rig();
    let a = make(&rig, "j-once-w1", |j| j.policy.group = Some("g".into()));
    let b = make(&rig, "j-once-w2", |j| {
        j.policy.group = Some("g".into());
        j.trigger_kind = "once".into();
    });
    let busy = rig.sched.fire(&a, slot(0)).await.run_id.unwrap();
    let waits = rig.sched.fire(&b, slot(0)).await.run_id.unwrap();
    rig.store.cron_set_enabled("j-once-w2", false).unwrap();
    end(&rig, &busy);
    rig.sched.run_policy_pass().await;
    let run = rig.store.job_run_get(&waits).unwrap().unwrap();
    assert_eq!(run.state, state::RUNNING, "it started: {:?}", states(&rig, "j-once-w2"));
}

/// A one-time job's run that waits for its place is called off by a pause, and by a new time.
#[tokio::test(flavor = "multi_thread")]
async fn a_one_time_jobs_run_waiting_for_a_place_ends_on_a_pause_or_a_new_time() {
    for paused in [true, false] {
        let rig = rig();
        let a = make(&rig, "j-off-a", |j| j.policy.group = Some("g".into()));
        let mut b = make(&rig, "j-off-b", |j| {
            j.policy.group = Some("g".into());
            j.trigger_kind = "once".into();
            j.once_at_ms = Some(*SLOT0);
        });
        let busy = rig.sched.fire(&a, slot(0)).await.run_id.unwrap();
        let waits = rig.sched.fire(&b, slot(0)).await.run_id.unwrap();
        if paused {
            rig.store.cron_set_enabled(&b.id, false).unwrap();
            rig.ledger.end_waiting_on_pause(&b);
        } else {
            b.once_at_ms = Some(*SLOT0 + 3_600_000);
            rig.store.cron_update_definition(&b).unwrap();
        }
        end(&rig, &busy);
        rig.sched.run_policy_pass().await;
        let run = rig.store.job_run_get(&waits).unwrap().unwrap();
        let why = if paused { reason::PAUSED } else { reason::EXPIRED };
        assert_eq!((run.state.as_str(), run.reason.as_str()), (state::SKIPPED, why), "paused: {paused}");
    }
}

/// AgentMux instances may share a job: a pause in one ends the runs another recorded, or that one still sends them.
#[tokio::test(flavor = "multi_thread")]
async fn a_pause_ends_a_one_time_jobs_runs_another_instance_recorded() {
    let rig = rig();
    let once = |j: &mut CronJob| {
        j.trigger_kind = "once".into();
        j.once_at_ms = Some(*SLOT0);
    };
    let busy = make(&rig, "j-two-a", |j| j.policy.group = Some("g".into()));
    let queued = make(&rig, "j-two-b", |j| {
        once(j);
        j.policy.group = Some("g".into());
    });
    let away = make(&rig, "j-two-c", once);
    rig.sched.fire(&busy, slot(0)).await;
    let waits = rig.sched.fire(&queued, slot(0)).await.run_id.unwrap();
    rig.answer(NOT_FOUND);
    let pending = rig.sched.fire(&away, slot(0)).await.run_id.unwrap();
    rig.store.conn().lock().unwrap().execute("UPDATE db_job_runs SET recorded_by = 'other@elsewhere'", []).unwrap();
    rig.ledger.end_waiting_on_pause(&queued);
    rig.ledger.end_waiting_on_pause(&away);
    for run_id in [waits, pending] {
        let run = rig.store.job_run_get(&run_id).unwrap().unwrap();
        assert_eq!((run.reason.as_str(), run.ended_at_ms.is_some()), (reason::PAUSED, true), "{run:?}");
    }
}

/// A job whose run waits for its group doesn't queue a second one for the next
/// slot: skip skips it, buffer_one keeps the one it has.
#[tokio::test(flavor = "multi_thread")]
async fn a_further_slot_of_a_job_already_waiting_for_a_place_is_skipped() {
    let rig = rig();
    let blocker = make(&rig, "j-block-a", |j| j.policy.group = Some("g".into()));
    let a = make(&rig, "j-block-b", |j| j.policy.group = Some("g".into()));
    let buf = make(&rig, "j-block-c", |j| {
        j.policy.group = Some("g".into());
        j.policy.overlap = Overlap::BufferOne;
    });
    rig.sched.fire(&blocker, slot(0)).await;
    for job in [&a, &buf] {
        rig.sched.fire(job, slot(0)).await.run_id.unwrap();
        let again = rig.sched.fire(job, slot(1)).await;
        assert_eq!((again.run_id, again.waiting), (None, None), "{}: the second slot is skipped", job.id);
        assert_eq!(rig.runs(&job.id).len(), 2, "{}: one waiting run and one skipped row", job.id);
    }
}

/// Run now on a paused job still gets its place when it has to wait.
#[tokio::test(flavor = "multi_thread")]
async fn a_run_now_waiting_for_a_place_on_a_paused_job_still_starts() {
    let rig = rig();
    let busy = make(&rig, "j-rn-a", |j| j.policy.group = Some("g".into()));
    let paused = make(&rig, "j-rn-b", |j| {
        j.policy.group = Some("g".into());
        j.enabled = false;
    });
    let first = rig.sched.fire(&busy, slot(0)).await.run_id.unwrap();
    let waits = rig.sched.run_now(&paused, "operator").await.run_id.unwrap();
    end(&rig, &first);
    rig.sched.run_policy_pass().await;
    assert_eq!(rig.store.job_run_get(&waits).unwrap().unwrap().state, state::RUNNING, "{:?}", states(&rig, "j-rn-b"));
}

/// A restart ends the runs that were running, not the ones still waiting for
/// a place or out their retry's backoff: those start afterwards.
#[tokio::test(flavor = "multi_thread")]
async fn a_restart_leaves_waiting_runs_waiting() {
    let rig = rig();
    let busy = make(&rig, "j-rs-a", |j| j.policy.group = Some("g".into()));
    let waiter = make(&rig, "j-rs-b", |j| j.policy.group = Some("g".into()));
    let running = rig.sched.fire(&busy, slot(0)).await.run_id.unwrap();
    let waits = rig.sched.fire(&waiter, slot(0)).await.run_id.unwrap();

    rig.ledger.recover_after_restart();
    let ended = rig.store.job_run_get(&running).unwrap().unwrap();
    assert_eq!((ended.state.as_str(), ended.infra.as_str()), (state::FINISHED, infra::INTERRUPTED));
    let still = rig.store.job_run_get(&waits).unwrap().unwrap();
    assert_eq!((still.state.as_str(), still.reason.as_str()), (state::SCHEDULED, reason::GROUP_BUSY));

    rig.sched.run_policy_pass().await;
    assert_eq!(rig.store.job_run_get(&waits).unwrap().unwrap().state, state::RUNNING, "it starts once the group is free");
}

/// A run the job cancels doesn't hold the job's group against its replacement.
#[tokio::test(flavor = "multi_thread")]
async fn cancel_other_works_inside_a_concurrency_group() {
    let rig = rig();
    let stopped = interrupts(&rig);
    let job = make(&rig, "j-cancel-g", |j| {
        j.policy.overlap = Overlap::CancelOther;
        j.policy.group = Some("g".into());
    });
    let first = rig.sched.fire(&job, slot(0)).await.run_id.unwrap();
    let second = rig.sched.fire(&job, slot(1)).await.run_id.unwrap();
    let old = rig.store.job_run_get(&first).unwrap().unwrap();
    assert_eq!((old.state.as_str(), old.infra.as_str()), (state::FINISHED, infra::INTERRUPTED));
    assert_eq!(stopped.lock().unwrap().len(), 1);
    assert_eq!(rig.store.job_run_get(&second).unwrap().unwrap().state, state::RUNNING);
}

/// Pending catch-up deliveries wait for their place like any other run: two
/// jobs of one group don't both start when their agents come back.
#[tokio::test(flavor = "multi_thread")]
async fn pending_deliveries_respect_the_concurrency_group() {
    let rig = rig();
    let a = make(&rig, "j-pend-a", |j| {
        j.policy.group = Some("g".into());
        j.catch_up = "latest".into();
    });
    let b = make(&rig, "j-pend-b", |j| {
        j.policy.group = Some("g".into());
        j.catch_up = "latest".into();
    });
    rig.answer(NOT_FOUND);
    rig.sched.fire(&a, slot(0)).await;
    rig.sched.fire(&b, slot(0)).await;

    *rig.present.lock().unwrap() = true;
    rig.answer(DELIVERED);
    assert_eq!(rig.sched.deliver_pending().await, 1, "one of the two starts");
    assert_eq!(rig.sched.deliver_pending().await, 0, "the other waits for the group");
}

/// The ledger is shared by every instance, the jobs store is not: a waiting
/// run another instance recorded is left alone, not closed as a deleted job.
#[tokio::test(flavor = "multi_thread")]
async fn a_waiting_run_another_instance_recorded_is_left_alone() {
    let rig = rig();
    let a = make(&rig, "j-foreign-a", |j| j.policy.group = Some("g".into()));
    let b = make(&rig, "j-foreign-b", |j| j.policy.group = Some("g".into()));
    rig.sched.fire(&a, slot(0)).await;
    let waits = rig.sched.fire(&b, slot(0)).await.run_id.unwrap();
    rig.store.conn().lock().unwrap().execute("UPDATE db_job_runs SET recorded_by = 'other@elsewhere' WHERE id = ?1", [&waits]).unwrap();
    rig.store.cron_delete("j-foreign-b").unwrap();
    rig.sched.run_policy_pass().await;
    let run = rig.store.job_run_get(&waits).unwrap().unwrap();
    assert_eq!((run.state.as_str(), run.reason.as_str()), (state::SCHEDULED, reason::GROUP_BUSY));
}

/// The stops asked of another channel's instance, as the server would send them.
fn remote_stops(rig: &Rig) -> Arc<Mutex<Vec<remote::RemoteStop>>> {
    let seen: Arc<Mutex<Vec<remote::RemoteStop>>> = Arc::default();
    let sink = seen.clone();
    rig.ledger.install_remote_stop(Arc::new(move |stop| sink.lock().unwrap().push(stop)));
    seen
}

/// `run_id` as another channel's instance follows it.
fn followed_elsewhere(rig: &Rig, run_id: &str) {
    rig.store.job_run_add_links(run_id, &json!({ "followed_by_channel": "elsewhere", "followed_by_pid": 1 })).unwrap();
}

/// A timeout can't interrupt a pane another channel holds, and closing the row
/// here would free its place while the agent goes on working: the follower is
/// asked to stop it, and the row stays open until it has.
#[tokio::test(flavor = "multi_thread")]
async fn a_timeout_of_a_run_another_channel_follows_is_asked_of_that_channel() {
    let rig = rig();
    let stopped = interrupts(&rig);
    let asked = remote_stops(&rig);
    let job = make(&rig, "j-remote", |j| j.policy.timeout_minutes = Some(1));
    let first = rig.sched.fire(&job, slot(0)).await.run_id.unwrap();
    followed_elsewhere(&rig, &first);
    rig.store.conn().lock().unwrap().execute("UPDATE db_job_runs SET started_at_ms = 1 WHERE id = ?1", [&first]).unwrap();

    assert_eq!(rig.ledger.enforce_timeouts(), 0, "not closed from here");
    let run = rig.store.job_run_get(&first).unwrap().unwrap();
    assert_eq!(run.state, state::RUNNING, "left open for the follower to close");
    assert!(stopped.lock().unwrap().is_empty(), "this process has no such pane to interrupt");
    let asked_now = asked.lock().unwrap().clone();
    assert_eq!(asked_now.len(), 1);
    assert_eq!((asked_now[0].run_id.as_str(), asked_now[0].block_id.as_str()), (first.as_str(), run.block_id.as_str()));
    assert_eq!((asked_now[0].infra.as_str(), asked_now[0].reason.as_str()), (infra::TIMEOUT, reason::TIMEOUT));
    assert!(asked_now[0].summary.contains("stopped after 1 minutes"), "{}", asked_now[0].summary);
    assert_eq!(run.links["stop_requested"]["attempts"], 1);

    assert_eq!(rig.ledger.enforce_timeouts(), 0);
    assert_eq!(asked.lock().unwrap().len(), 1, "the next pass doesn't ask again at once");
}

/// `cancel_other` against a run another channel follows: the new run waits (it
/// must not start before the stop lands, or the interrupt could hit its own
/// turn), the follower is asked, and the new run starts once the old one is closed.
#[tokio::test(flavor = "multi_thread")]
async fn cancel_other_asks_the_channel_that_follows_the_old_run_and_waits_for_it() {
    let rig = rig();
    let asked = remote_stops(&rig);
    let job = make(&rig, "j-cancel-remote", |j| j.policy.overlap = Overlap::CancelOther);
    let first = rig.sched.fire(&job, slot(0)).await.run_id.unwrap();
    followed_elsewhere(&rig, &first);

    let second = rig.sched.fire(&job, slot(1)).await;
    assert_eq!(second.waiting, Some(reason::OVERLAP), "waits for the old run");
    let waiting = second.run_id.unwrap();
    assert_eq!(rig.store.job_run_get(&first).unwrap().unwrap().state, state::RUNNING);
    {
        let asked = asked.lock().unwrap();
        assert_eq!(asked.len(), 1);
        assert_eq!((asked[0].run_id.as_str(), asked[0].infra.as_str(), asked[0].reason.as_str()), (first.as_str(), infra::INTERRUPTED, reason::OVERLAP));
    }
    assert_eq!(rig.sched.run_policy_pass().await, 0, "the old run is still open");

    // The follower closed it.
    assert!(rig.store.job_run_stop(&first, infra::INTERRUPTED, reason::OVERLAP, "stopped", agentmux_common::time::now_ms()).unwrap());
    assert_eq!(rig.sched.run_policy_pass().await, 1);
    assert_eq!(rig.store.job_run_get(&waiting).unwrap().unwrap().state, state::RUNNING);
}

/// Two schedulers sharing a job fire the same slot: the one that finds it taken
/// admits nothing, and so must not stop the run that is going (the slot lease
/// is what keeps a slot from firing twice).
#[tokio::test(flavor = "multi_thread")]
async fn a_slot_another_scheduler_took_does_not_stop_the_running_run() {
    let rig = rig();
    let asked = remote_stops(&rig);
    let job = make(&rig, "j-taken", |j| j.policy.overlap = Overlap::CancelOther);
    let first = rig.sched.fire(&job, slot(0)).await.run_id.unwrap();
    followed_elsewhere(&rig, &first);

    // The other scheduler's claim on the next slot.
    let next = *SLOT0 + 60_000;
    let claimed = rig.ledger.begin_cron(&job, TRIGGER_SCHEDULE, Some(next), BY_SCHEDULER);
    assert!(matches!(claimed, Begin::Run(_)));
    let fired = rig.sched.fire(&job, slot(1)).await;
    assert_eq!((fired.run_id, fired.waiting), (None, None), "the slot is taken");
    assert!(asked.lock().unwrap().is_empty(), "nothing was asked of the follower");
    assert_eq!(rig.store.job_run_get(&first).unwrap().unwrap().links.get("stop_requested"), None);
}

/// With no way to ask (an instance that can't reach the registry), the run is
/// left alone as before: it ends with its turn, and the slot is skipped.
#[tokio::test(flavor = "multi_thread")]
async fn a_run_another_channel_follows_is_left_open_when_nobody_can_be_asked() {
    let rig = rig();
    let stopped = interrupts(&rig);
    let job = make(&rig, "j-remote-unasked", |j| {
        j.policy.overlap = Overlap::Skip;
        j.policy.timeout_minutes = Some(1);
    });
    let first = rig.sched.fire(&job, slot(0)).await.run_id.unwrap();
    followed_elsewhere(&rig, &first);
    rig.store.conn().lock().unwrap().execute("UPDATE db_job_runs SET started_at_ms = 1 WHERE id = ?1", [&first]).unwrap();

    assert_eq!(rig.ledger.enforce_timeouts(), 0);
    let second = rig.sched.fire(&job, slot(1)).await;
    assert_eq!(second.run_id, None, "the slot is skipped");
    assert!(stopped.lock().unwrap().is_empty());
    let run = rig.store.job_run_get(&first).unwrap().unwrap();
    assert_eq!(run.state, state::RUNNING);
    assert!(run.links.get("stop_requested").is_none(), "nothing was asked");
}

/// A pending fire told to start holds its place while it is delivered, so a
/// fire that lands in between waits instead of taking the same place.
#[tokio::test(flavor = "multi_thread")]
async fn a_pending_fire_being_delivered_holds_its_place() {
    let rig = rig();
    let a = make(&rig, "j-claim-a", |j| {
        j.policy.group = Some("g".into());
        j.catch_up = "latest".into();
    });
    let b = make(&rig, "j-claim-b", |j| j.policy.group = Some("g".into()));
    rig.answer(NOT_FOUND);
    let pending = rig.sched.fire(&a, slot(0)).await.run_id.unwrap();

    assert!(rig.ledger.pending_may_start(&a, &pending), "the group is free");
    let fired = rig.sched.fire(&b, slot(0)).await;
    assert_eq!(fired.waiting, Some(reason::GROUP_BUSY), "its place is taken while it is delivered");
    rig.ledger.pending_delivery_done(&pending);
    assert!(rig.ledger.pending_may_start(&a, &pending), "released once the delivery is over");
}

/// A retry re-delivers a fire that was already counted: it doesn't count again,
/// so a job with `max_fires` and retries isn't stopped early.
#[tokio::test(flavor = "multi_thread")]
async fn a_retry_does_not_count_as_another_fire() {
    let rig = rig();
    let job = make(&rig, "j-retry-count", |j| j.policy.retries = 1);
    let first = rig.sched.fire(&job, slot(0)).await.run_id.unwrap();
    assert_eq!(rig.fire_count("j-retry-count"), 1);
    rig.ledger.turn_finished(&first, infra::INTERRUPTED, None, "process exited");
    let retry = rig.runs("j-retry-count").into_iter().find(|r| r.trigger == TRIGGER_RETRY).expect("a retry was filed");
    make_due(&rig, &retry.id);
    assert_eq!(rig.sched.run_policy_pass().await, 1);
    assert_eq!(rig.fire_count("j-retry-count"), 1, "the retry is not a second fire");
}

// ── groups and the global limit ─────────────────────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn a_concurrency_group_runs_one_at_a_time() {
    let rig = rig();
    let a = make(&rig, "j-g1", |j| j.policy.group = Some("builds".into()));
    let b = make(&rig, "j-g2", |j| j.policy.group = Some("builds".into()));
    let other = make(&rig, "j-g3", |_| {});
    let first = rig.sched.fire(&a, slot(0)).await.run_id.unwrap();

    let waits = rig.sched.fire(&b, slot(0)).await;
    assert_eq!(waits.waiting, Some(reason::GROUP_BUSY));
    assert!(rig.sched.fire(&other, slot(0)).await.waiting.is_none(), "another group isn't held");
    assert_eq!(rig.sched.run_policy_pass().await, 0);

    end(&rig, &first);
    assert_eq!(rig.sched.run_policy_pass().await, 1);
    let b_run = rig.store.job_run_get(waits.run_id.as_ref().unwrap()).unwrap().unwrap();
    assert_eq!(b_run.state, state::RUNNING);
}

/// Deploys are one built-in group: a job that declares a deploy output is in
/// it without saying so.
#[tokio::test(flavor = "multi_thread")]
async fn deploys_run_one_at_a_time() {
    let rig = rig();
    let a = make(&rig, "j-d1", |j| j.outputs = vec!["deploy:staging".into()]);
    let b = make(&rig, "j-d2", |j| j.policy.group = Some("deploy".into()));
    let first = rig.sched.fire(&a, slot(0)).await.run_id.unwrap();
    let second = rig.sched.fire(&b, slot(0)).await;
    assert_eq!(second.waiting, Some(reason::GROUP_BUSY));
    end(&rig, &first);
    assert_eq!(rig.sched.run_policy_pass().await, 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn at_most_three_unattended_agent_runs_at_once() {
    let rig = rig();
    let jobs: Vec<CronJob> = (0..4).map(|i| make(&rig, &format!("j-lim{i}"), |_| {})).collect();
    let task = make(&rig, "j-task", |j| j.action_kind = "task".into());
    let mut running = Vec::new();
    for job in &jobs[..3] {
        running.push(rig.sched.fire(job, slot(0)).await.run_id.unwrap());
    }
    let fourth = rig.sched.fire(&jobs[3], slot(0)).await;
    assert_eq!(fourth.waiting, Some(reason::GLOBAL_LIMIT));
    assert_eq!(rig.sched.run_policy_pass().await, 0);

    // A task starts no agent: the limit doesn't hold it.
    rig.sched.install_actions(Arc::new(|_, _| {
        Box::pin(async { ActionOutcome::Filed { work_id: "w".into(), num: 1 } })
    }));
    assert!(rig.sched.fire(&task, slot(0)).await.waiting.is_none());

    end(&rig, &running[0]);
    assert_eq!(rig.sched.run_policy_pass().await, 1);
    let started = rig.store.job_run_get(fourth.run_id.as_ref().unwrap()).unwrap().unwrap();
    assert_eq!(started.state, state::RUNNING);
}

/// A drone job's run counts as one agent until it reserves its agents: each reservation then counts
/// against the fleet limit with the other unattended jobs, and a released slot lets another job start.
#[tokio::test(flavor = "multi_thread")]
async fn drone_agents_reserve_shared_capacity_counting_other_unattended_jobs() {
    let rig = rig();
    let other = make(&rig, "j-other", |_| {});
    let other_run = rig.sched.fire(&other, slot(0)).await.run_id.unwrap();
    let drone = make(&rig, "j-drone", |j| j.action_kind = "drone".into());
    let drone_run = match rig.ledger.begin_cron(&drone, TRIGGER_MANUAL, None, BY_OPERATOR) {
        crate::backend::jobs::Begin::Run(id) => id,
        _ => panic!("a drone row"),
    };
    rig.ledger.drone_attached(&drone_run, "drone-1", &Value::Null, agentmux_common::time::now_ms());

    let capacity = rig.ledger.agent_capacity();
    let cancel = crate::backend::drone_cancel::Cancel::default();
    let a1 = capacity.acquire("drone-1", &cancel).await.expect("first slot");
    let a2 = capacity.acquire("drone-1", &cancel).await.expect("second slot");
    assert!(capacity.try_acquire("drone-1").is_none(), "the other unattended job fills the third place");

    let third = make(&rig, "j-third", |_| {});
    let blocked = rig.sched.fire(&third, slot(0)).await;
    assert_eq!(blocked.waiting, Some(reason::GLOBAL_LIMIT));
    let blocked_id = blocked.run_id.expect("the waiting run's id");

    drop(a1);
    drop(a2);
    assert_eq!(capacity.held().get("drone-1"), None, "all released");
    assert_eq!(rig.sched.run_policy_pass().await, 1, "a released reservation lets the waiting job start");
    assert_eq!(rig.store.job_run_get(&blocked_id).unwrap().unwrap().state, state::RUNNING);
    end(&rig, &other_run);
}

/// A drone job's run as it is while its graph runs: its row, linked to Drone run `drone_run`.
fn open_drone_job(rig: &Rig, job_id: &str, drone_run: &str) -> String {
    let job = make(rig, job_id, |j| j.action_kind = "drone".into());
    let crate::backend::jobs::Begin::Run(run) = rig.ledger.begin_cron(&job, TRIGGER_MANUAL, None, BY_OPERATOR) else {
        panic!("a drone row")
    };
    rig.ledger.drone_attached(&run, drone_run, &Value::Null, agentmux_common::time::now_ms());
    run
}

/// Runs with no agent at work (at a Wait, or asking what to do) can't hold every agent slot between them.
#[tokio::test(flavor = "multi_thread")]
async fn open_job_runs_with_no_agent_leave_a_slot_for_a_run_started_by_hand() {
    let rig = rig();
    for i in 0..3 {
        open_drone_job(&rig, &format!("j-idle{i}"), &format!("drone-{i}"));
    }
    rig.ledger.drone_started("by-hand", "d-hand", "By hand", agentmux_common::time::now_ms(), &Value::Null);
    let capacity = rig.ledger.agent_capacity();
    let held = capacity.try_acquire("by-hand");
    assert!(held.is_some(), "three runs that only wait don't take all three slots");
    // Admission still counts every open run: the next job waits.
    let next = make(&rig, "j-next", |_| {});
    assert_eq!(rig.sched.fire(&next, slot(0)).await.waiting, Some(reason::GLOBAL_LIMIT));
}

/// Admission can let one more in than the limit (two instances, one place left): one of them must still get a slot.
#[tokio::test(flavor = "multi_thread")]
async fn one_of_four_open_drone_runs_gets_an_agent_slot() {
    let rig = rig();
    for i in 0..4 {
        open_drone_job(&rig, &format!("j-four{i}"), &format!("drone-{i}"));
    }
    let capacity = rig.ledger.agent_capacity();
    assert!(capacity.try_acquire("drone-0").is_some(), "an open run that waits for its first agent gets one");
}

/// A run whose drone ended but whose message is still being worked on has an agent at work: it keeps its slot.
#[tokio::test(flavor = "multi_thread")]
async fn a_drone_run_that_follows_a_turn_keeps_its_slot() {
    let rig = rig();
    for i in 0..3 {
        let run = open_drone_job(&rig, &format!("j-turn{i}"), &format!("drone-{i}"));
        rig.ledger.follow_message_delivery(&run, "uid-y", &format!("block-{i}"), agentmux_common::time::now_ms());
    }
    let capacity = rig.ledger.agent_capacity();
    assert!(capacity.try_acquire("by-hand").is_none(), "three agents are working");
}

#[tokio::test(flavor = "multi_thread")]
async fn one_of_four_runs_started_by_hand_gets_an_agent_slot() {
    let rig = rig();
    for i in 0..4 {
        rig.ledger.drone_started(&format!("hand-{i}"), &format!("d-{i}"), "By hand", agentmux_common::time::now_ms(), &Value::Null);
    }
    let capacity = rig.ledger.agent_capacity();
    assert!(capacity.try_acquire("hand-0").is_some(), "a run started by hand holds no slot until its agent starts");
}

/// Two drone runs at once share the fleet's three agent slots: their reservations together stay at
/// the limit, and a run waiting for a slot gets it when another releases one.
#[tokio::test(flavor = "multi_thread")]
async fn two_drone_runs_at_once_share_the_fleet_agent_slots() {
    let rig = rig();
    for (job_id, drone_run) in [("j-da", "drone-a"), ("j-db", "drone-b")] {
        let job = make(&rig, job_id, |j| j.action_kind = "drone".into());
        let run = match rig.ledger.begin_cron(&job, TRIGGER_MANUAL, None, BY_OPERATOR) {
            crate::backend::jobs::Begin::Run(id) => id,
            _ => panic!("a drone row"),
        };
        rig.ledger.drone_attached(&run, drone_run, &Value::Null, agentmux_common::time::now_ms());
    }
    let capacity = rig.ledger.agent_capacity();
    let cancel = crate::backend::drone_cancel::Cancel::default();
    let a1 = capacity.acquire("drone-a", &cancel).await.expect("a's first");
    let b1 = capacity.acquire("drone-b", &cancel).await.expect("b's first");
    let a2 = capacity.acquire("drone-a", &cancel).await.expect("a's second");

    let waiting = {
        let capacity = capacity.clone();
        let cancel = cancel.clone();
        tokio::spawn(async move { capacity.acquire("drone-b", &cancel).await })
    };
    tokio::task::yield_now().await;
    assert!(!waiting.is_finished(), "the fleet's three slots are taken");
    // Three reservations across the two runs, so another unattended job waits.
    let extra = make(&rig, "j-extra", |_| {});
    assert_eq!(rig.sched.fire(&extra, slot(0)).await.waiting, Some(reason::GLOBAL_LIMIT));

    drop(a2);
    let b2 = tokio::time::timeout(std::time::Duration::from_secs(2), waiting)
        .await
        .expect("b is woken by the released slot")
        .expect("task")
        .expect("b's second");
    assert_eq!(capacity.held().get("drone-a"), Some(&1));
    assert_eq!(capacity.held().get("drone-b"), Some(&2));
    drop((a1, b1, b2));
    assert!(capacity.held().is_empty(), "all released on every path");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_waiting_run_of_a_paused_job_ends_as_paused() {
    let rig = rig();
    let a = make(&rig, "j-w1", |j| j.policy.group = Some("g".into()));
    let b = make(&rig, "j-w2", |j| j.policy.group = Some("g".into()));
    rig.sched.fire(&a, slot(0)).await;
    let waits = rig.sched.fire(&b, slot(0)).await.run_id.unwrap();
    rig.store.cron_set_enabled("j-w2", false).unwrap();
    rig.sched.run_policy_pass().await;
    let run = rig.store.job_run_get(&waits).unwrap().unwrap();
    assert_eq!((run.state.as_str(), run.reason.as_str()), (state::SKIPPED, reason::PAUSED));
}

// ── timeout ─────────────────────────────────────────────────────────────

/// A job without a timeout: its run waits for an answer, and after a day without one it ends, so the job's later slots run.
#[tokio::test(flavor = "multi_thread")]
async fn a_run_nobody_answers_for_a_day_ends_as_failed_and_lets_the_job_run_again() {
    let rig = rig();
    let now = agentmux_common::time::now_ms();
    let hour = 60 * 60_000;
    let asks = |id: &str, since: i64, asked: i64| {
        rig.store.job_run_add_links(id, &json!({ "needs_answer": { "since": now - since, "asked": now - asked } })).unwrap();
    };
    let stuck = make(&rig, "j-stuck", |_| {});
    let overdue = rig.sched.fire(&stuck, slot(0)).await.run_id.unwrap();
    asks(&overdue, 25 * hour, 24 * hour);
    let young = rig.sched.fire(&make(&rig, "j-young", |_| {}), slot(0)).await.run_id.unwrap();
    asks(&young, 23 * hour, 23 * hour);
    // Off for two days: it asked again a moment ago, so the person has a chance to see it.
    let back = rig.sched.fire(&make(&rig, "j-back", |_| {}), slot(0)).await.run_id.unwrap();
    asks(&back, 48 * hour, 60_000);

    assert!(rig.sched.fire(&stuck, slot(1)).await.run_id.is_none(), "its next slot is skipped while it waits");
    assert_eq!(rig.ledger.enforce_timeouts(), 1);
    let done = rig.store.job_run_get(&overdue).unwrap().unwrap();
    assert_eq!((done.state.as_str(), done.infra.as_str(), done.reason.as_str()), (state::FINISHED, infra::TIMEOUT, reason::TIMEOUT));
    assert!(done.summary.contains("nobody answered"), "{}", done.summary);
    for id in [&young, &back] {
        assert_eq!(rig.store.job_run_get(id).unwrap().unwrap().state, state::RUNNING);
    }
    assert!(rig.sched.fire(&stuck, slot(2)).await.run_id.is_some(), "and the job runs again");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_run_past_its_timeout_is_interrupted_and_ends_with_infra_timeout() {
    let rig = rig();
    let stopped = interrupts(&rig);
    let timed = make(&rig, "j-to", |j| j.policy.timeout_minutes = Some(30));
    let unlimited = make(&rig, "j-nolimit", |_| {});
    let young = make(&rig, "j-young", |j| j.policy.timeout_minutes = Some(30));
    let run = rig.sched.fire(&timed, slot(0)).await.run_id.unwrap();
    let no_limit = rig.sched.fire(&unlimited, slot(0)).await.run_id.unwrap();
    let recent = rig.sched.fire(&young, slot(0)).await.run_id.unwrap();
    let long_ago = agentmux_common::time::now_ms() - 31 * 60_000;
    for id in [&run, &no_limit] {
        rig.store
            .conn()
            .lock()
            .unwrap()
            .execute("UPDATE db_job_runs SET started_at_ms = ?2 WHERE id = ?1", rusqlite::params![id, long_ago])
            .unwrap();
    }

    assert_eq!(rig.ledger.enforce_timeouts(), 1);
    let done = rig.store.job_run_get(&run).unwrap().unwrap();
    assert_eq!((done.state.as_str(), done.infra.as_str(), done.reason.as_str()), (state::FINISHED, infra::TIMEOUT, reason::TIMEOUT));
    assert!(done.summary.contains("30 minutes"), "{}", done.summary);
    assert_eq!(*stopped.lock().unwrap(), ["b1"]);
    assert_eq!(rig.store.job_run_get(&no_limit).unwrap().unwrap().state, state::RUNNING);
    assert_eq!(rig.store.job_run_get(&recent).unwrap().unwrap().state, state::RUNNING);
    assert_eq!(rig.ledger.enforce_timeouts(), 0, "a stopped run isn't stopped twice");
    assert!(!super::policy::infra_retryable(&done), "its own timeout isn't retried");
}

/// A run whose message joined a turn already going is closed at its timeout without stopping that turn: the turn also
/// holds the other work.
#[tokio::test(flavor = "multi_thread")]
async fn a_run_that_only_joined_a_turn_is_closed_without_interrupting_it() {
    let rig = rig();
    let stopped = interrupts(&rig);
    let job = make(&rig, "j-joined", |j| j.policy.timeout_minutes = Some(30));
    let run = rig.sched.fire(&job, slot(0)).await.run_id.unwrap();
    assert!(rig.store.job_run_bind_turn(&run, 1, true).unwrap());
    rig.store
        .conn()
        .lock()
        .unwrap()
        .execute("UPDATE db_job_runs SET started_at_ms = ?2 WHERE id = ?1", rusqlite::params![run, agentmux_common::time::now_ms() - 31 * 60_000])
        .unwrap();

    assert_eq!(rig.ledger.enforce_timeouts(), 1);
    let done = rig.store.job_run_get(&run).unwrap().unwrap();
    assert_eq!((done.state.as_str(), done.infra.as_str()), (state::FINISHED, infra::TIMEOUT));
    assert!(done.summary.contains("left running"), "{}", done.summary);
    assert!(stopped.lock().unwrap().is_empty(), "the turn is not interrupted");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_drone_run_past_its_jobs_timeout_is_closed_instead_of_taken_up_after_a_restart() {
    let rig = rig();
    let _stopped = interrupts(&rig);
    let timed = make(&rig, "j-dr-to", |j| j.policy.timeout_minutes = Some(30));
    let young = make(&rig, "j-dr-young", |j| j.policy.timeout_minutes = Some(30));
    let unlimited = make(&rig, "j-dr-nolimit", |_| {});
    let old = rig.sched.fire(&timed, slot(0)).await.run_id.unwrap();
    let recent = rig.sched.fire(&young, slot(0)).await.run_id.unwrap();
    let no_limit = rig.sched.fire(&unlimited, slot(0)).await.run_id.unwrap();
    let long_ago = agentmux_common::time::now_ms() - 31 * 60_000;
    for (run, drone_run) in [(&old, "dr-old"), (&recent, "dr-recent"), (&no_limit, "dr-nolimit")] {
        rig.store.job_run_add_links(run, &serde_json::json!({ "drone_run_id": drone_run })).unwrap();
    }
    for id in [&old, &no_limit] {
        rig.store.conn().lock().unwrap().execute("UPDATE db_job_runs SET started_at_ms = ?2 WHERE id = ?1", rusqlite::params![id, long_ago]).unwrap();
    }

    assert!(rig.ledger.close_if_past_timeout("dr-old"));
    let done = rig.store.job_run_get(&old).unwrap().unwrap();
    assert_eq!((done.state.as_str(), done.infra.as_str()), (state::FINISHED, infra::TIMEOUT));
    assert!(!rig.ledger.close_if_past_timeout("dr-old"), "a closed run is not closed twice");
    assert!(!rig.ledger.close_if_past_timeout("dr-recent"), "a run with time left is taken up");
    assert!(!rig.ledger.close_if_past_timeout("dr-nolimit"), "a job with no timeout has none to pass");
    assert!(!rig.ledger.close_if_past_timeout("dr-unknown"));
    assert_eq!(rig.store.job_run_get(&recent).unwrap().unwrap().state, state::RUNNING);
}

// ── retries ─────────────────────────────────────────────────────────────

const RATE_LIMITED: &str = r#"{"success": false, "error": "Rate limited by the API (429)"}"#;

fn make_due(rig: &Rig, run_id: &str) {
    rig.store.job_run_add_links(run_id, &json!({ "retry_at_ms": 0 })).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn an_infrastructure_failure_is_retried_with_backoff_up_to_the_limit() {
    let rig = rig();
    let job = make(&rig, "j-retry", |j| j.policy.retries = 2);
    rig.answer(RATE_LIMITED);
    let first = rig.sched.fire(&job, slot(0)).await.run_id.unwrap();

    let runs = rig.runs("j-retry");
    assert_eq!(runs.len(), 2);
    let retry = runs.iter().find(|r| r.trigger == TRIGGER_RETRY).expect("a retry was filed");
    assert_eq!((retry.attempt, retry.state.as_str(), retry.reason.as_str()), (2, state::SCHEDULED, reason::RETRY_WAIT));
    let wait = retry.links["retry_at_ms"].as_i64().unwrap() - agentmux_common::time::now_ms();
    assert!((50_000..=60_000).contains(&wait), "the first retry waits a minute: {wait}");
    let failed = rig.store.job_run_get(&first).unwrap().unwrap();
    assert_eq!(failed.links["retried_by"], retry.id.as_str());
    assert!(rig.store.job_run_last_decisive("j-retry").unwrap().is_none(), "a failure with a retry coming is no incident yet");

    assert_eq!(rig.sched.run_policy_pass().await, 0, "still waiting out the backoff");
    make_due(&rig, &retry.id);
    assert_eq!(rig.sched.run_policy_pass().await, 1);
    let again = rig.store.job_run_get(&retry.id).unwrap().unwrap();
    assert_eq!((again.state.as_str(), again.infra.as_str()), (state::FINISHED, infra::ERROR), "failed again");
    let third = rig.runs("j-retry").into_iter().find(|r| r.attempt == 3).expect("the second retry");
    let wait = third.links["retry_at_ms"].as_i64().unwrap() - agentmux_common::time::now_ms();
    assert!((4 * 60_000..=5 * 60_000).contains(&wait), "then five minutes: {wait}");

    make_due(&rig, &third.id);
    rig.sched.run_policy_pass().await;
    assert_eq!(rig.runs("j-retry").len(), 3, "two retries at most: the third attempt's failure is final");
    assert!(rig.store.job_run_last_decisive("j-retry").unwrap().is_some_and(|r| r.id == third.id));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_drone_run_with_a_transient_error_is_still_retried_and_records_outcome_failed() {
    let rig = rig();
    let job = make(&rig, "j-drone-retry", |j| j.policy.retries = 1);
    let first = rig.sched.fire(&job, slot(0)).await.run_id.unwrap();
    rig.ledger.drone_finished(&first, false, &Default::default(), "block http: Rate limited by the API (429)");
    let runs = rig.runs("j-drone-retry");
    assert_eq!(runs.len(), 2, "the failed Drone run files its retry");
    let failed = runs.iter().find(|r| r.id == first).unwrap();
    assert_eq!((failed.infra.as_str(), failed.outcome.as_str()), (infra::ERROR, "failed"));
    let retry = runs.iter().find(|r| r.trigger == TRIGGER_RETRY).expect("a retry was filed");
    assert_eq!((retry.attempt, retry.reason.as_str()), (2, reason::RETRY_WAIT));
    assert_eq!(failed.links["retried_by"], retry.id.as_str());
}

#[tokio::test(flavor = "multi_thread")]
async fn retries_are_for_infrastructure_failures_only() {
    let rig = rig();
    let job = make(&rig, "j-noretry", |j| j.policy.retries = 3);
    // Not transient: nothing to retry.
    rig.answer(r#"{"success": false, "error": "invalid argument in the message"}"#);
    rig.sched.fire(&job, slot(0)).await;
    assert_eq!(rig.runs("j-noretry").len(), 1);

    // The agent concluded the run failed: it alerts, it isn't retried.
    rig.answer(DELIVERED);
    let run = rig.sched.fire(&job, slot(1)).await.run_id.unwrap();
    rig.store.job_run_report(&run, "failed", "the build is red", &json!(null)).unwrap();
    rig.ledger.turn_finished(&run, infra::INTERRUPTED, None, "");
    assert_eq!(rig.runs("j-noretry").len(), 2, "outcome failed is never retried");

    // A turn that ended and a process that exited: only the exit is.
    let done = rig.sched.fire(&job, slot(2)).await.run_id.unwrap();
    end(&rig, &done);
    assert_eq!(rig.runs("j-noretry").len(), 3);
    let exited = rig.sched.fire(&job, slot(3)).await.run_id.unwrap();
    rig.ledger.turn_finished(&exited, infra::INTERRUPTED, None, "");
    assert_eq!(rig.runs("j-noretry").len(), 5, "the exit and its retry");

    // A job with no retries files none.
    let plain = make(&rig, "j-plain", |_| {});
    rig.answer(RATE_LIMITED);
    rig.sched.fire(&plain, slot(0)).await;
    assert_eq!(rig.runs("j-plain").len(), 1);
}

// ── actions ─────────────────────────────────────────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn a_task_job_files_its_task_and_the_run_is_ok_at_once() {
    let rig = rig();
    let job = make(&rig, "j-task", |j| {
        j.action_kind = "task".into();
        j.action = json!({ "kind": "task", "title": "Triage the board" });
    });
    let seen: Arc<Mutex<Vec<(String, String)>>> = Arc::default();
    let sink = seen.clone();
    rig.sched.install_actions(Arc::new(move |job, run_id| {
        sink.lock().unwrap().push((job.id.clone(), run_id));
        Box::pin(async { ActionOutcome::Filed { work_id: "work-1".into(), num: 17 } })
    }));
    let fired = rig.sched.fire(&job, slot(0)).await;
    let run = rig.store.job_run_get(fired.run_id.as_ref().unwrap()).unwrap().unwrap();
    assert_eq!((run.state.as_str(), run.infra.as_str(), run.outcome.as_str()), (state::FINISHED, infra::OK, "ok"));
    assert_eq!((run.links["kanban_task"].as_i64(), run.links["work_id"].as_str()), (Some(17), Some("work-1")));
    assert_eq!(*seen.lock().unwrap(), [("j-task".to_string(), run.id.clone())]);
    assert!(rig.seen.lock().unwrap().is_empty(), "nothing is sent to an agent");
    assert_eq!(rig.fire_count("j-task"), 1, "a filed task is a delivered fire");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_task_that_could_not_be_filed_fails_the_run() {
    let rig = rig();
    let job = make(&rig, "j-badtask", |j| j.action_kind = "task".into());
    rig.sched.install_actions(Arc::new(|_, _| Box::pin(async { ActionOutcome::Failed("the queue is full".into()) })));
    let fired = rig.sched.fire(&job, slot(0)).await;
    let run = rig.store.job_run_get(fired.run_id.as_ref().unwrap()).unwrap().unwrap();
    assert_eq!((run.state.as_str(), run.infra.as_str()), (state::FINISHED, infra::ERROR));
    assert!(run.summary.contains("queue is full"));
}

fn spawned(keep: bool) -> ActionOutcome {
    ActionOutcome::Spawned {
        block_id: "b-worker".into(),
        def_id: "uid-worker".into(),
        slug: "worker-1".into(),
        brief: "do the thing".into(),
        keep,
    }
}

fn worker_stops(rig: &Rig) -> Arc<Mutex<Vec<String>>> {
    let seen: Arc<Mutex<Vec<String>>> = Arc::default();
    let sink = seen.clone();
    rig.ledger.install_worker_stop(Arc::new(move |block: &str| sink.lock().unwrap().push(block.to_string())));
    seen
}

/// The worker gets the brief, the run follows the worker's pane, and when its
/// first turn ends the run does and the worker is stopped (unless kept).
#[tokio::test(flavor = "multi_thread")]
async fn a_spawn_job_briefs_the_worker_and_ends_with_its_first_turn() {
    let rig = rig();
    let stops = worker_stops(&rig);
    let job = make(&rig, "j-spawn", |j| j.action_kind = "spawn".into());
    rig.sched.install_actions(Arc::new(|_, _| Box::pin(async { spawned(false) })));
    rig.answer(r#"{"success": true, "block_id": "b-worker"}"#);
    let run_id = rig.sched.fire(&job, slot(0)).await.run_id.unwrap();

    let req = rig.seen.lock().unwrap()[0].clone();
    assert_eq!((req.target_agent.as_str(), req.request_id.as_deref()), ("uid-worker", Some(run_id.as_str())));
    assert!(req.message.starts_with("do the thing"), "{}", req.message);
    let run = rig.store.job_run_get(&run_id).unwrap().unwrap();
    assert_eq!((run.state.as_str(), run.block_id.as_str(), run.target_agent_uid.as_str()), (state::RUNNING, "b-worker", "uid-worker"));
    assert_eq!(run.links["worker"]["block_id"], "b-worker");
    assert!(stops.lock().unwrap().is_empty());

    rig.ledger.turn_finished(&run_id, infra::OK, None, "");
    assert_eq!(*stops.lock().unwrap(), ["b-worker"]);
    assert_eq!(rig.store.job_run_get(&run_id).unwrap().unwrap().state, state::FINISHED);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_kept_worker_is_not_stopped() {
    let rig = rig();
    let stops = worker_stops(&rig);
    let job = make(&rig, "j-keep", |j| j.action_kind = "spawn".into());
    rig.sched.install_actions(Arc::new(|_, _| Box::pin(async { spawned(true) })));
    rig.answer(r#"{"success": true, "block_id": "b-worker"}"#);
    let kept = rig.sched.fire(&job, slot(0)).await.run_id.unwrap();
    rig.ledger.turn_finished(&kept, infra::OK, None, "");
    assert!(stops.lock().unwrap().is_empty(), "keep_worker");
}

/// The worker opened but nobody answers to its name: the run fails, with no
/// worker left running.
#[tokio::test(flavor = "multi_thread")]
async fn a_worker_that_took_no_brief_fails_the_run_and_is_stopped() {
    let rig = rig();
    let stops = worker_stops(&rig);
    let job = make(&rig, "j-nobrief", |j| j.action_kind = "spawn".into());
    rig.sched.install_actions(Arc::new(|_, _| Box::pin(async { spawned(false) })));
    rig.answer(NOT_FOUND);
    let fired = rig.sched.fire(&job, slot(0)).await;
    let run = rig.store.job_run_get(fired.run_id.as_ref().unwrap()).unwrap().unwrap();
    assert_eq!((run.state.as_str(), run.infra.as_str()), (state::FINISHED, infra::ERROR));
    assert_eq!(*stops.lock().unwrap(), ["b-worker"]);
}

/// A spawn that can't open (the leader isn't running, too many workers)
/// fails the run before anything is delivered.
#[tokio::test(flavor = "multi_thread")]
async fn a_spawn_that_cannot_open_fails_the_run() {
    let rig = rig();
    let job = make(&rig, "j-nospawn", |j| j.action_kind = "spawn".into());
    rig.sched.install_actions(Arc::new(|_, _| Box::pin(async { ActionOutcome::Failed("TOO_MANY_WORKERS".into()) })));
    let fired = rig.sched.fire(&job, slot(0)).await;
    let run = rig.store.job_run_get(fired.run_id.as_ref().unwrap()).unwrap().unwrap();
    assert_eq!((run.state.as_str(), run.infra.as_str()), (state::FINISHED, infra::ERROR));
    assert!(rig.seen.lock().unwrap().is_empty());
}

/// A new job skips an overlapping slot and a missed one, and retries nothing.
#[test]
fn the_policy_defaults_are_skip_everywhere() {
    let job = test_job("j", "p", "t", "", "");
    assert_eq!((job.policy.overlap, job.policy.catch_up, job.policy.retries), (Overlap::Skip, CatchUp::Skip, 0));
}

/// A one-time job fires at its time and is then done: disabled, not fired again.
#[tokio::test(flavor = "multi_thread")]
async fn a_one_time_job_fires_once_and_is_then_disabled() {
    let rig = rig();
    let at = agentmux_common::time::now_ms() + 300;
    let job = make(&rig, "j-once", |j| {
        j.expression = String::new();
        j.trigger_kind = "once".into();
        j.once_at_ms = Some(at);
    });
    rig.sched.schedule_job(&job);
    for _ in 0..200 {
        if !rig.store.cron_get("j-once").unwrap().unwrap().enabled {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    let stored = rig.store.cron_get("j-once").unwrap().unwrap();
    assert!(!stored.enabled, "done");
    assert_eq!(rig.runs("j-once").len(), 1, "fired once");
    assert_eq!(rig.runs("j-once")[0].scheduled_for_ms, Some(at));
    assert_eq!(rig.fire_count("j-once"), 1);
}

/// Another AgentMux sharing the store deletes or pauses a job: this one's sleeping timer hears of neither, and must not fire.
#[tokio::test(flavor = "multi_thread")]
async fn a_job_deleted_or_paused_behind_the_timer_does_not_fire() {
    let rig = rig();
    let at = agentmux_common::time::now_ms() + 300;
    for id in ["j-gone", "j-off"] {
        let job = make(&rig, id, |j| {
            j.expression = String::new();
            j.trigger_kind = "once".into();
            j.once_at_ms = Some(at);
        });
        rig.sched.schedule_job(&job);
    }
    rig.store.cron_delete("j-gone").unwrap();
    rig.store.cron_set_enabled("j-off", false).unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(900)).await;
    assert!(rig.runs("j-gone").is_empty(), "a deleted job fired");
    assert!(rig.runs("j-off").is_empty(), "a paused job fired");
}

/// The same for a change of time: the timer takes the new one.
#[tokio::test(flavor = "multi_thread")]
async fn a_job_moved_behind_the_timer_fires_at_its_new_time() {
    let rig = rig();
    let at = agentmux_common::time::now_ms() + 300;
    let job = make(&rig, "j-moved", |j| {
        j.expression = String::new();
        j.trigger_kind = "once".into();
        j.once_at_ms = Some(at);
    });
    rig.sched.schedule_job(&job);
    let mut moved = job.clone();
    moved.once_at_ms = Some(at + 600);
    rig.store.cron_delete("j-moved").unwrap();
    rig.store.cron_create(&moved).unwrap();
    for _ in 0..200 {
        if !rig.runs("j-moved").is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    let runs = rig.runs("j-moved");
    assert_eq!(runs.len(), 1, "fired once");
    assert_eq!(runs[0].scheduled_for_ms, Some(at + 600), "at the new time");
}

/// A run that asks again after a restart keeps the time it first asked, and a job's run says what it holds up.
#[tokio::test(flavor = "multi_thread")]
async fn a_run_that_asks_again_keeps_when_it_first_asked_until_it_is_answered() {
    let rig = rig();
    let run = rig.sched.fire(&make(&rig, "j-asks", |_| {}), slot(0)).await.run_id.unwrap();
    let wait = |id: &str| rig.store.job_run_get(id).unwrap().unwrap().links["needs_answer"].clone();
    rig.ledger.run_asks(&run, "Morning\nreport", 1_000);
    rig.ledger.run_asks(&run, "Morning\nreport", 5_000);
    assert_eq!(wait(&run), json!({ "since": 1_000, "asked": 5_000 }));
    let asked = rig.ledger.asked();
    assert_eq!(asked.len(), 2, "each time it asks");
    assert!(asked[0].1.starts_with("\u{201c}Morning report\u{201d}") && asked[0].1.contains("next runs are skipped"), "{asked:?}");
    rig.ledger.run_answered(&run);
    assert!(wait(&run).is_null());
    rig.ledger.run_asks(&run, "Morning report", 9_000);
    assert_eq!(wait(&run)["since"], 9_000, "a new question is a new wait");
}
