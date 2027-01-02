// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use std::sync::Mutex;

use super::follower::{on_turn, Armed, Effect, TurnSeen};
use super::*;
use crate::backend::cron::{test_job, CronScheduler, Slot};
use crate::backend::mps::{MuxEvent, EVENT_AGENT_TURN};

const MIN: i64 = 60_000;
const HOUR: i64 = 60 * MIN;

fn turn(turn_id: i64, started: i64, ended: Option<i64>, end: Option<&str>, cost: f64) -> TurnSeen {
    TurnSeen {
        block_id: "b1".into(),
        turn_id,
        started_at_ms: started,
        ended_at_ms: ended,
        end: end.map(str::to_string),
        cost_usd: cost,
        output_tokens: 120,
        steps: 3,
        refused: None,
    }
}

/// A turn the harness refused ends the run as failed, with why.
#[test]
fn a_refused_turn_does_not_end_its_run_as_done() {
    let mut refused = turn(1_001, 1_001, Some(9_000), Some("completed"), 0.0);
    refused.refused = Some("Not signed in".into());
    let end = on_turn(&mut armed(1_000), &refused);
    let Some(Effect::Finish { infra: status, summary, .. }) = end.last() else { panic!("{end:?}") };
    assert_eq!((*status, summary.as_str()), (infra::ERROR, "not finished: Not signed in"));
    // Never the whole run again: not for the sign-in, the account or the limit, nor for a why that reads as transient.
    for why in ["Not signed in", "Not authenticated", "Account refused", "Usage limit reached", "Overloaded"] {
        let run = JobRun { infra: (*status).to_string(), links: serde_json::json!({ "refused": why }), ..Default::default() };
        assert!(!policy::infra_retryable(&run), "{why}");
    }
}

fn armed(at: i64) -> Armed {
    Armed { run_id: "r1".into(), armed_at_ms: at, turn_id: None, last: None, cap_usd: None, partial: false }
}

// ── the follower's rules ────────────────────────────────────────────────

#[test]
fn a_turn_the_fire_started_is_bound_whole_and_ends_with_its_cost() {
    let mut a = armed(1_000);
    assert_eq!(on_turn(&mut a, &turn(1_001, 1_001, None, None, 0.0)), vec![Effect::Bind { turn_id: 1_001, partial: false }]);
    assert!(on_turn(&mut a, &turn(1_001, 1_001, None, None, 0.1)).is_empty(), "a running update changes nothing");
    let end = on_turn(&mut a, &turn(1_001, 1_001, Some(9_000), Some("completed"), 0.3));
    assert_eq!(
        end,
        vec![Effect::Finish {
            infra: infra::OK,
            cost: Some(RunCost { cost_usd: 0.3, cost_known: true, output_tokens: 120, steps: 3 }),
            summary: String::new()
        }]
    );
}

#[test]
fn a_fire_that_joined_a_running_turn_is_partial_and_an_old_turn_is_not_its() {
    let mut a = armed(5_000);
    assert!(on_turn(&mut a, &turn(1_000, 1_000, Some(4_000), Some("completed"), 0.2)).is_empty(), "over before the fire");
    assert_eq!(on_turn(&mut a, &turn(4_500, 4_500, None, None, 0.0)), vec![Effect::Bind { turn_id: 4_500, partial: true }]);
}

#[test]
fn a_turn_the_fire_joined_is_not_stopped_by_the_runs_cap() {
    let mut a = armed(5_000);
    a.cap_usd = Some(1.0);
    on_turn(&mut a, &turn(4_500, 4_500, None, None, 0.0));
    assert!(on_turn(&mut a, &turn(4_500, 4_500, None, None, 3.0)).is_empty(), "its cost isn't all the run's");
    let mut whole = armed(1_000);
    whole.cap_usd = Some(1.0);
    on_turn(&mut whole, &turn(1_001, 1_001, None, None, 0.0));
    assert!(matches!(on_turn(&mut whole, &turn(1_001, 1_001, None, None, 3.0)).as_slice(), [Effect::OverBudget { .. }]));
}

#[test]
fn an_exited_process_interrupts_the_run_and_a_provider_without_cost_is_unknown() {
    let mut a = armed(1_000);
    on_turn(&mut a, &turn(1_100, 1_100, None, None, 0.0));
    let end = on_turn(&mut a, &turn(1_100, 1_100, Some(2_000), Some("exited"), 0.0));
    let Effect::Finish { infra: status, cost: Some(cost), .. } = &end[0] else { panic!("{end:?}") };
    assert_eq!(*status, infra::INTERRUPTED);
    assert!(!cost.cost_known, "zero cost: the provider reported none");
}

#[test]
fn a_newer_turn_closes_a_bound_run_whose_end_never_arrived() {
    let mut a = armed(1_000);
    on_turn(&mut a, &turn(1_100, 1_100, None, None, 0.5));
    assert!(on_turn(&mut a, &turn(900, 900, None, None, 0.0)).is_empty(), "an older turn's late publish");
    let end = on_turn(&mut a, &turn(3_000, 3_000, None, None, 0.0));
    let Effect::Finish { cost: Some(cost), .. } = &end[0] else { panic!("{end:?}") };
    assert_eq!(cost.cost_usd, 0.5, "the bound turn's last figures");
}

// ── helpers ─────────────────────────────────────────────────────────────

/// A cron trigger read in UTC.
fn utc(expression: &str) -> crate::backend::cron::schedule::JobSchedule {
    crate::backend::cron::schedule::JobSchedule::cron(expression, "UTC").unwrap()
}

/// A job on `expression`.
fn cron_job(expression: &str) -> crate::backend::storage::cron::CronJob {
    let mut job = crate::backend::cron::test_job("j", "p", "t", "", "");
    job.expression = expression.to_string();
    job
}

#[test]
fn missed_slots_counts_the_newest_and_the_earlier_ones() {
    let base = chrono::DateTime::parse_from_rfc3339("2026-10-23T06:00:30Z").unwrap().timestamp_millis();
    // Hourly: 07:00 … 11:00 missed by 11:30.
    let (newest, earlier) = missed_slots(&utc("0 * * * *"), base, base + 5 * 60 * MIN, 1_000).unwrap();
    assert_eq!(newest, base - 30_000 + 5 * 60 * MIN);
    assert_eq!(earlier, Some((base - 30_000 + 60 * MIN, 4)));
    let (_, one) = missed_slots(&utc("0 * * * *"), base, base + 61 * MIN, 1_000).unwrap();
    assert_eq!(one, None, "a single missed slot has no earlier ones");
    assert!(missed_slots(&utc("0 * * * *"), base, base + MIN, 1_000).is_none());
    assert_eq!(next_slot_after(&cron_job("0 * * * *"), base - 30_000), Some(base - 30_000 + 60 * MIN));
}

/// After long downtime the newest missed slot is still the last one before
/// now; only the count of earlier ones is capped.
#[test]
fn the_newest_missed_slot_survives_long_downtime() {
    let now = chrono::DateTime::parse_from_rfc3339("2026-10-24T08:00:30Z").unwrap().timestamp_millis();
    let base = now - 70 * 24 * 60 * MIN;
    let (newest, earlier) = missed_slots(&utc("* * * * *"), base, now, 100_000).unwrap();
    assert_eq!(newest, now - 30_000, "08:00, the last minute before now");
    let (first, count) = earlier.unwrap();
    assert_eq!(count, 100_000, "capped");
    assert!(first > base && first < base + MIN + 1, "counting starts at the first slot after base");
    assert_eq!(next_slot_after(&cron_job("* * * * *"), newest), Some(newest + MIN), "a pending fire for it expires at 08:01");
}

#[test]
fn the_brief_line_names_the_run_and_a_late_one_says_so() {
    let line = brief_line("run-1", None, 0);
    assert!(line.contains("run-1") && line.contains("Schedule action report"), "{line}");
    assert!(!line.contains("late"));
    assert!(!line.contains("[AgentMux"), "never a marker srv would rewrite");
    let slot = chrono::DateTime::parse_from_rfc3339("2026-10-23T06:00:00Z").unwrap().timestamp_millis();
    let late = brief_line("run-1", Some(slot), slot + 3 * 60 * MIN);
    assert!(late.contains("2026-10-23 06:00 UTC") && late.contains("09:00 UTC") && late.contains("late"), "{late}");
}

#[test]
fn a_drone_runs_cost_is_the_sum_of_its_agent_blocks() {
    use crate::backend::storage::drone_types::BlockState;
    let block = |out: Option<serde_json::Value>| BlockState {
        status: "done".into(),
        output: out,
        error: None,
        started_at: None,
        completed_at: None,
    };
    let states: std::collections::HashMap<String, BlockState> = [
        ("a1".to_string(), block(Some(json!({"cost_usd": 0.25, "tokens": {"output": 100}})))),
        ("a2".to_string(), block(Some(json!({"cost_usd": 0.5, "tokens": {"output": 50}})))),
        ("t1".to_string(), block(Some(json!({"value": "text"})))),
        ("x".to_string(), block(None)),
    ]
    .into_iter()
    .collect();
    let cost = drone_cost(&states);
    assert_eq!((cost.cost_usd, cost.output_tokens, cost.cost_known), (0.75, 150, true));

    // No block reported a cost: not known, rather than a known $0.
    let none: std::collections::HashMap<String, BlockState> =
        [("t1".to_string(), block(Some(json!({"value": "text"})))), ("x".to_string(), block(None))].into_iter().collect();
    assert!(!drone_cost(&none).cost_known);
    assert!(!drone_cost(&Default::default()).cost_known);

    // A step that did not say what it cost: the run's cost is not known, and what is known still adds up for the limits.
    let partly: std::collections::HashMap<String, BlockState> =
        [("a1".to_string(), block(Some(json!({"cost_usd": 0.25})))), ("a2".to_string(), block(Some(json!({"cost_usd": null}))))].into_iter().collect();
    let cost = drone_cost(&partly);
    assert_eq!((cost.cost_usd, cost.cost_known), (0.25, false));
}

#[test]
fn a_slash_command_gets_no_run_line() {
    let plain = crate::backend::cron::fire_message("check the build", Some("run-1"), None);
    assert!(plain.starts_with("check the build\n\n(Scheduled run run-1."), "{plain}");
    for cmd in ["/compact", "/model opus", "  /review 12"] {
        assert_eq!(crate::backend::cron::fire_message(cmd, Some("run-1"), None), cmd, "the command's arguments stay its own");
    }
    assert_eq!(crate::backend::cron::fire_message("check", None, None), "check", "no run, no line");
}

// ── the ledger with a scheduler ─────────────────────────────────────────

struct Rig {
    _dir: tempfile::TempDir,
    store: Arc<Store>,
    broker: Arc<Broker>,
    ledger: Arc<RunLedger>,
    sched: Arc<CronScheduler>,
    /// Requests the fake delivery received.
    seen: Arc<Mutex<Vec<crate::backend::reactive::types::InjectionRequest>>>,
    /// What the fake delivery answers.
    answer: Arc<Mutex<serde_json::Value>>,
    present: Arc<Mutex<bool>>,
    /// A turn ledger published while the fake delivery runs, as a real
    /// delivery that waits for the turn it starts may see.
    turn_during_delivery: Arc<Mutex<Option<serde_json::Value>>>,
}

const DELIVERED: &str = r#"{"success": true, "block_id": "b1"}"#;
const NOT_FOUND: &str = r#"{"success": false, "error": "agent not found: uid-y"}"#;

fn rig() -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open_identity_store(&dir.path().join("identity-store.db")).unwrap());
    rig_on(dir, store)
}

fn rig_on(dir: tempfile::TempDir, store: Arc<Store>) -> Rig {
    rig_with(dir, store, None)
}

fn rig_with(dir: tempfile::TempDir, store: Arc<Store>, mstore: Option<Arc<Store>>) -> Rig {
    let broker = Arc::new(Broker::new());
    let ledger = RunLedger::new(store.clone(), mstore, broker.clone());
    ledger.install_jobs(store.clone());
    let sched = CronScheduler::new(Some(store.clone()), reqwest::Client::new(), String::new(), String::new(), broker.clone());
    sched.install_runs(ledger.clone());
    let seen: Arc<Mutex<Vec<_>>> = Arc::default();
    let answer = Arc::new(Mutex::new(serde_json::from_str::<serde_json::Value>(DELIVERED).unwrap()));
    let (sink, reply) = (seen.clone(), answer.clone());
    let turn_during_delivery: Arc<Mutex<Option<serde_json::Value>>> = Arc::default();
    let (turn, publisher) = (turn_during_delivery.clone(), broker.clone());
    sched.install_delivery(Arc::new(move |req, _uid| {
        sink.lock().unwrap().push(req);
        if let Some(mut data) = turn.lock().unwrap().take() {
            // The turn starts and ends now, while the delivery runs.
            let started = agentmux_common::time::now_ms();
            data["turn_id"] = json!(started);
            data["started_at_ms"] = json!(started);
            data["ended_at_ms"] = json!(started + 1);
            publisher.publish(MuxEvent {
                event: EVENT_AGENT_TURN.to_string(),
                scopes: vec!["block:b1".to_string()],
                sender: String::new(),
                persist: 1,
                data: Some(data),
            });
        }
        let body = reply.lock().unwrap().clone();
        Box::pin(async move { body })
    }));
    let present = Arc::new(Mutex::new(false));
    let p = present.clone();
    sched.install_presence(Arc::new(move |_uid: &str| *p.lock().unwrap()));
    Rig { _dir: dir, store, broker, ledger, sched, seen, answer, present, turn_during_delivery }
}

impl Rig {
    fn job(&self, id: &str, catch_up: &str) -> crate::backend::storage::cron::CronJob {
        let mut job = test_job(id, "check the build", "AgentY", "uid-y", "uid-creator");
        // Hourly, so a test that reads the clock doesn't cross a slot.
        job.expression = "0 * * * *".to_string();
        job.catch_up = catch_up.to_string();
        self.store.cron_create(&job).unwrap();
        job
    }

    fn answer(&self, body: &str) {
        *self.answer.lock().unwrap() = serde_json::from_str(body).unwrap();
    }

    fn runs(&self, job: &str) -> Vec<JobRun> {
        self.store.job_runs_for_job(job, 100, None).unwrap()
    }

    fn fire_count(&self, job: &str) -> i64 {
        self.store.cron_get(job).unwrap().unwrap().fire_count
    }

    fn publish_turn(&self, data: serde_json::Value) {
        self.broker.publish(MuxEvent {
            event: EVENT_AGENT_TURN.to_string(),
            scopes: vec!["block:b1".to_string()],
            sender: String::new(),
            persist: 1,
            data: Some(data),
        });
    }

    async fn wait_for(&self, run_id: &str, pred: impl Fn(&JobRun) -> bool) -> JobRun {
        for _ in 0..100 {
            if let Some(r) = self.store.job_run_get(run_id).unwrap().filter(|r| pred(r)) {
                return r;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        panic!("run {run_id} never got there: {:?}", self.store.job_run_get(run_id).unwrap());
    }
}

/// Delivery waits for the turn it starts, so a fast turn can start and end
/// before the answer: it is still this run's whole turn, not a partial or
/// an earlier one.
#[tokio::test(flavor = "multi_thread")]
async fn a_turn_that_starts_and_ends_during_delivery_is_the_runs() {
    let rig = rig();
    let job = rig.job("j-fast", CATCH_UP_SKIP);
    *rig.turn_during_delivery.lock().unwrap() = Some(json!({
        "block_id": "b1", "active": false, "end": "completed", "cost_usd": 0.05, "output_tokens": 10, "steps": 1,
    }));
    let run_id = rig.sched.fire(&job, Slot::Scheduled(1_800_000_000_000)).await.run_id.unwrap();
    // Answered only after the turn ended: the run still takes it, whole.
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    let done = rig.wait_for(&run_id, |r| r.state == state::FINISHED).await;
    assert!(done.turn_id.is_some(), "{done:?}");
    assert_eq!((done.cost_partial, done.cost_usd, done.infra.as_str()), (false, 0.05, infra::OK));
}

/// A pending fire's agent may be registered by another channel's AgentMux
/// on this computer: presence covers the shared registry the inject path
/// forwards through.
#[test]
fn an_agent_in_another_channel_counts_as_back() {
    let dir = tempfile::tempdir().unwrap();
    let write = |agent: &str, channel: &str, uid: &str, pid: u32| {
        let path = dir.path().join(agent);
        std::fs::create_dir_all(&path).unwrap();
        let entry = json!({
            "agent_id": agent, "local_url": "http://127.0.0.1:1", "block_id": "b", "pid": pid,
            "updated_at": agentmux_common::time::now_ms(), "channel": channel, "uid": uid,
        });
        std::fs::write(path.join(format!("{channel}.json")), entry.to_string()).unwrap();
    };
    write("agent-y", "channel-a", "uid-y", std::process::id());
    write("agent-z", "channel-a", "uid-z", u32::MAX);
    assert!(registered_in_another_channel(dir.path(), "uid-y", "channel-b"));
    assert!(!registered_in_another_channel(dir.path(), "uid-y", "channel-a"), "its own channel is the local check's");
    assert!(!registered_in_another_channel(dir.path(), "uid-z", "channel-b"), "a dead process isn't back");
    assert!(!registered_in_another_channel(dir.path(), "uid-q", "channel-b"));
    assert!(!registered_in_another_channel(dir.path(), "", "channel-b"));
}

/// A fire another channel's agent took names a pane this instance doesn't
/// have: its turn can't be followed from here, so the run stays running for
/// the receiver to close (#1988), with no transcript link. A pane of this
/// channel's store is followed here.
#[tokio::test(flavor = "multi_thread")]
async fn a_run_delivered_to_another_channel_is_left_to_the_receiver() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open_identity_store(&dir.path().join("identity-store.db")).unwrap());
    let mstore = Arc::new(Store::open_in_memory().unwrap());
    let ledger = RunLedger::new(store.clone(), Some(mstore.clone()), Arc::new(Broker::new()));
    let job = test_job("j-remote", "p", "AgentY", "uid-y", "c");
    let delivered = |block: &str| crate::backend::cron::FireOutcome::Delivered { block_id: Some(block.to_string()) };

    let Begin::Run(remote) = ledger.begin_cron(&job, TRIGGER_SCHEDULE, Some(1), BY_SCHEDULER) else { panic!() };
    ledger.record_delivery(&remote, &job, &delivered("b-other-channel"), true, 0);
    let r = store.job_run_get(&remote).unwrap().unwrap();
    assert_eq!((r.state.as_str(), r.ended_at_ms, r.block_id.as_str()), (state::RUNNING, None, "b-other-channel"));
    assert!(r.links.get("transcript").is_none(), "no link that wouldn't resolve here");

    let mut pane = crate::backend::obj::Block { oid: "b-local-pane".to_string(), ..Default::default() };
    mstore.insert(&mut pane).unwrap();
    let Begin::Run(local) = ledger.begin_cron(&job, TRIGGER_SCHEDULE, Some(2), BY_SCHEDULER) else { panic!() };
    ledger.record_delivery(&local, &job, &delivered("b-local-pane"), true, 0);
    let r = store.job_run_get(&local).unwrap().unwrap();
    assert_eq!(r.state, state::RUNNING, "followed");
    assert_eq!(r.links["transcript"]["block_id"], "b-local-pane");
}

/// A delivered fire: its run id is the request id and ends the prompt; the
/// row goes scheduled → running → finished with the turn's cost, and
/// `fire_count` rises.
#[tokio::test(flavor = "multi_thread")]
async fn a_cron_fire_runs_and_finishes_with_its_turns_cost() {
    let rig = rig();
    let job = rig.job("j-ok", CATCH_UP_SKIP);
    let slot = 1_800_000_000_000;
    let fired = rig.sched.fire(&job, Slot::Scheduled(slot)).await;
    let run_id = fired.run_id.clone().unwrap();
    {
        let seen = rig.seen.lock().unwrap();
        assert_eq!(seen[0].request_id.as_deref(), Some(run_id.as_str()));
        assert!(seen[0].message.starts_with("check the build\n\n(Scheduled run "), "{}", seen[0].message);
        assert!(seen[0].message.contains(&run_id));
        assert_eq!(seen[0].source_agent.as_deref(), Some("cron"));
    }
    let r = rig.store.job_run_get(&run_id).unwrap().unwrap();
    assert_eq!((r.state.as_str(), r.trigger.as_str(), r.scheduled_for_ms), (state::RUNNING, TRIGGER_SCHEDULE, Some(slot)));
    assert_eq!((r.block_id.as_str(), r.target_agent_uid.as_str()), ("b1", "uid-y"));
    assert_eq!(r.links["transcript"]["block_id"], "b1");
    assert_eq!(rig.fire_count("j-ok"), 1);

    let started = r.started_at_ms + 1;
    rig.publish_turn(json!({"block_id": "b1", "turn_id": started, "started_at_ms": started, "active": true, "cost_usd": 0.0}));
    let bound = rig.wait_for(&run_id, |r| r.turn_id.is_some()).await;
    assert_eq!((bound.turn_id, bound.cost_partial), (Some(started), false));
    rig.publish_turn(json!({
        "block_id": "b1", "turn_id": started, "started_at_ms": started, "active": false,
        "ended_at_ms": started + 5_000, "end": "completed", "cost_usd": 0.37, "output_tokens": 812, "steps": 9,
    }));
    let done = rig.wait_for(&run_id, |r| r.state == state::FINISHED).await;
    assert_eq!((done.infra.as_str(), done.cost_usd, done.cost_known), (infra::OK, 0.37, true));
    assert_eq!((done.output_tokens, done.steps, done.outcome.as_str()), (812, 9, "unknown"));
}

/// A fire to a stopped agent is never held: with catch-up `skip` it is
/// `missed` and `fire_count` stays; a missing agent is a collapsed skip;
/// another failure is `finished` with `infra: error`.
#[tokio::test(flavor = "multi_thread")]
async fn an_undelivered_fire_is_missed_and_not_counted() {
    let rig = rig();
    let job = rig.job("j-miss", CATCH_UP_SKIP);
    rig.answer(NOT_FOUND);
    let fired = rig.sched.fire(&job, Slot::Scheduled(1_800_000_000_000)).await;
    let r = rig.store.job_run_get(fired.run_id.as_deref().unwrap()).unwrap().unwrap();
    assert_eq!((r.state.as_str(), r.reason.as_str()), (state::MISSED, reason::TARGET_STOPPED));
    assert!(r.ended_at_ms.is_some());
    assert_eq!(rig.fire_count("j-miss"), 0, "an undelivered fire doesn't count");

    rig.answer(r#"{"success": false, "error": "rate limit exceeded"}"#);
    let fired = rig.sched.fire(&job, Slot::Scheduled(1_800_000_060_000)).await;
    let r = rig.store.job_run_get(fired.run_id.as_deref().unwrap()).unwrap().unwrap();
    assert_eq!((r.state.as_str(), r.infra.as_str(), r.summary.as_str()), (state::FINISHED, infra::ERROR, "rate limit exceeded"));
    assert_eq!(rig.fire_count("j-miss"), 0);

    // The ledger's mapping of a missing target (the cron fix decides it).
    let missing = crate::backend::cron::FireOutcome::Missed { reason: crate::backend::cron::MissReason::TargetMissing };
    for slot in [1_800_000_120_000, 1_800_000_180_000] {
        let Begin::Run(id) = rig.ledger.begin_cron(&job, TRIGGER_SCHEDULE, Some(slot), BY_SCHEDULER) else { panic!() };
        rig.ledger.record_delivery(&id, &job, &missing, true, 0);
    }
    let skips: Vec<_> = rig.runs("j-miss").into_iter().filter(|r| r.state == state::SKIPPED).collect();
    assert_eq!(skips.len(), 1, "consecutive skips collapse");
    assert_eq!((skips[0].reason.as_str(), skips[0].skip_count), (reason::TARGET_MISSING, 2));
}

/// A delivery whose answer names no pane (the relay's) has no turn to
/// follow: it closes as finished at once instead of waiting for a restart
/// to call it interrupted.
#[tokio::test(flavor = "multi_thread")]
async fn a_delivery_with_no_pane_closes_at_once() {
    let rig = rig();
    let job = rig.job("j-relay", CATCH_UP_SKIP);
    let Begin::Run(id) = rig.ledger.begin_cron(&job, TRIGGER_SCHEDULE, Some(1_800_000_000_000), BY_SCHEDULER) else { panic!() };
    let delivered = crate::backend::cron::FireOutcome::Delivered { block_id: None };
    rig.ledger.record_delivery(&id, &job, &delivered, true, 0);
    let r = rig.store.job_run_get(&id).unwrap().unwrap();
    assert_eq!((r.state.as_str(), r.infra.as_str(), r.cost_known), (state::FINISHED, infra::OK, false));
    assert!(r.ended_at_ms.is_some());
}

/// A job's drone that runs on another machine: its row runs from the start (so its timeout applies) and links to the
/// remote run, and stays open until something closes it.
#[tokio::test(flavor = "multi_thread")]
async fn a_run_on_row_runs_and_links_to_the_remote_run_until_it_is_closed() {
    let rig = rig();
    let job = rig.job("j-run-on", CATCH_UP_SKIP);
    let Begin::Run(id) = rig.ledger.begin_cron(&job, TRIGGER_SCHEDULE, Some(1_800_000_000_000), BY_SCHEDULER) else { panic!() };
    rig.ledger.run_on_attached(&id, "chamber", "r-9", 1_800_000_001_000);
    let r = rig.store.job_run_get(&id).unwrap().unwrap();
    assert_eq!(r.state, state::RUNNING);
    assert_eq!(r.started_at_ms, 1_800_000_001_000);
    assert_eq!(r.links["run_on"], json!({ "host": "chamber", "run_id": "r-9" }));
    assert!(rig.ledger.run_is_open(&id));
    rig.ledger.turn_finished(&id, infra::OK, None, "the run on chamber ended done");
    assert!(!rig.ledger.run_is_open(&id));
}

/// Two schedulers sharing one identity store fire a slot once.
#[tokio::test(flavor = "multi_thread")]
async fn two_schedulers_sharing_the_store_fire_a_slot_once() {
    let a = rig();
    let store = a.store.clone();
    let b = rig_on(tempfile::tempdir().unwrap(), store);
    let job = a.job("j-twice", CATCH_UP_SKIP);
    let slot = 1_800_000_000_000;
    let (fa, fb) = tokio::join!(a.sched.fire(&job, Slot::Scheduled(slot)), b.sched.fire(&job, Slot::Scheduled(slot)));
    let delivered = a.seen.lock().unwrap().len() + b.seen.lock().unwrap().len();
    assert_eq!(delivered, 1, "one delivery for the slot");
    assert_eq!([fa.outcome.is_some(), fb.outcome.is_some()].iter().filter(|x| **x).count(), 1);
    assert_eq!(a.runs("j-twice").len(), 1);
    assert_eq!(a.fire_count("j-twice"), 1);
}

/// Run now is a `manual` run with no slot; it doesn't count toward the
/// schedule's `fire_count`.
#[tokio::test(flavor = "multi_thread")]
async fn run_now_is_a_manual_run_through_the_same_path() {
    let rig = rig();
    let job = rig.job("j-now", CATCH_UP_SKIP);
    let fired = rig.sched.run_now(&job, "uid-creator").await;
    let r = rig.store.job_run_get(fired.run_id.as_deref().unwrap()).unwrap().unwrap();
    assert_eq!((r.trigger.as_str(), r.triggered_by.as_str(), r.scheduled_for_ms), (TRIGGER_MANUAL, "uid-creator", None));
    assert_eq!(r.state, state::RUNNING);
    assert_eq!(rig.fire_count("j-now"), 0);
    // While it runs, the default overlap policy (skip) refuses another.
    assert!(rig.sched.run_now(&job, "operator").await.run_id.is_none());
    // Once it ended, a second Run now is its own run.
    rig.ledger.turn_finished(&r.id, infra::OK, None, "");
    rig.sched.run_now(&job, "operator").await;
    assert_eq!(rig.runs("j-now").len(), 2);
}

/// Catch-up `latest`: a missed fire is the job's one pending fire; a newer
/// missed fire supersedes it; it waits while the agent is away and is
/// delivered once when the agent is back, as the same run.
#[tokio::test(flavor = "multi_thread")]
async fn latest_keeps_one_pending_fire_and_delivers_it_once() {
    let rig = rig();
    let job = rig.job("j-latest", CATCH_UP_LATEST);
    rig.answer(NOT_FOUND);
    let now = agentmux_common::time::now_ms();
    let slot1 = now - now % HOUR;
    let first = rig.sched.fire(&job, Slot::Scheduled(slot1 - HOUR)).await.run_id.unwrap();
    let second = rig.sched.fire(&job, Slot::Scheduled(slot1)).await.run_id.unwrap();
    let r1 = rig.store.job_run_get(&first).unwrap().unwrap();
    assert_eq!((r1.state.as_str(), r1.reason.as_str()), (state::PENDING, reason::SUPERSEDED));
    assert!(r1.ended_at_ms.is_some());
    let r2 = rig.store.job_run_get(&second).unwrap().unwrap();
    assert_eq!((r2.state.as_str(), r2.reason.as_str(), r2.ended_at_ms), (state::PENDING, reason::TARGET_STOPPED, None));
    assert_eq!(rig.fire_count("j-latest"), 0);

    // Still away: nothing is attempted.
    let before = rig.seen.lock().unwrap().len();
    assert_eq!(rig.sched.deliver_pending().await, 0);
    assert_eq!(rig.seen.lock().unwrap().len(), before);

    // Back: delivered once, as the same run, marked late.
    *rig.present.lock().unwrap() = true;
    rig.answer(DELIVERED);
    assert_eq!(rig.sched.deliver_pending().await, 1);
    assert_eq!(rig.sched.deliver_pending().await, 0, "once");
    let seen = rig.seen.lock().unwrap().last().cloned().unwrap();
    assert_eq!(seen.request_id.as_deref(), Some(second.as_str()));
    assert!(seen.message.contains("(late)"), "{}", seen.message);
    let r2 = rig.store.job_run_get(&second).unwrap().unwrap();
    assert_eq!(r2.state, state::RUNNING);
    assert_eq!(rig.fire_count("j-latest"), 1, "a delivered pending fire counts");
}

/// A job whose drone's message is kept at each fire, as `jekt_queued` keeps it.
fn kept_job(id: &str) -> (Rig, crate::backend::storage::cron::CronJob) {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open_identity_store(&dir.path().join("identity-store.db")).unwrap());
    let rig = rig_with(dir, store, Some(Arc::new(Store::open_in_memory().unwrap())));
    let mut job = test_job(id, "", "AgentY", "uid-y", "uid-creator");
    job.action_kind = "drone".to_string();
    let ledger = rig.sched.runs().unwrap().clone();
    rig.sched.install_actions(Arc::new(move |_, run_id| {
        ledger.message_kept(&run_id, None);
        Box::pin(async { crate::backend::cron::ActionOutcome::MessageHeld })
    }));
    (rig, job)
}

fn said(rig: &Rig, run_id: &str) -> (String, String, bool) {
    let run = rig.store.job_run_get(run_id).unwrap().unwrap();
    (run.state, run.reason, run.ended_at_ms.is_some())
}

fn waiting() -> (String, String, bool) {
    (state::PENDING.to_string(), reason::HELD.to_string(), false)
}

/// A run whose message is with its agent runs: no answer of the delivery ends it, which would send it twice. Given back
/// it waits, and a run that is over sends nothing.
#[tokio::test(flavor = "multi_thread")]
async fn a_kept_message_is_the_holds_to_decide_and_an_ended_run_sends_none() {
    use crate::backend::cron::{FireOutcome, HeldSend, MissReason};
    let (rig, job) = kept_job("j-kept");
    rig.store.cron_create(&job).unwrap();
    let id = rig.sched.run_now(&job, "operator").await.run_id.unwrap();
    let ledger = rig.sched.runs().unwrap();
    let running = (state::RUNNING.to_string(), String::new(), false);

    for outcome in [FireOutcome::Failed { error: "refused".to_string() }, FireOutcome::Missed { reason: MissReason::TargetStopped }] {
        ledger.record_delivery(&id, &job, &outcome, true, 0);
        let run = rig.store.job_run_get(&id).unwrap().unwrap();
        ledger.record_pending_delivery(&run, &outcome, 0);
        assert_eq!(said(&rig, &id), running, "{outcome:?}");
    }
    rig.sched.message_returned(&id);
    assert_eq!(said(&rig, &id), waiting());

    ledger.message_stopped(&id);
    assert_eq!(rig.sched.held_send(&id), HeldSend::Dropped);
}

/// The sweep asks about a run it listed as waiting and the replay has sent meanwhile: that ends nothing, paused or not.
#[tokio::test(flavor = "multi_thread")]
async fn asking_about_a_run_whose_message_is_with_its_agent_changes_nothing() {
    use crate::backend::cron::HeldSend;
    let (rig, job) = kept_job("j-asked");
    rig.store.cron_create(&job).unwrap();
    let id = rig.sched.fire(&job, Slot::Scheduled(agentmux_common::time::now_ms())).await.run_id.unwrap();
    rig.store.cron_set_enabled("j-asked", false).unwrap();

    assert_eq!(rig.sched.held_send(&id), HeldSend::Go);
    assert_eq!(said(&rig, &id), (state::RUNNING.to_string(), String::new(), false));
}

/// Two runs of one job, both with the agent, both given back: the job keeps one waiting copy, the first.
#[tokio::test(flavor = "multi_thread")]
async fn of_two_overlapping_messages_given_back_one_waits() {
    let (rig, job) = kept_job("j-both");
    rig.store.cron_create(&job).unwrap();
    let now = agentmux_common::time::now_ms();
    let run = |slot| {
        let Begin::Run(id) = rig.ledger.begin_cron(&job, TRIGGER_SCHEDULE, Some(slot), BY_SCHEDULER) else { panic!("no run") };
        assert!(rig.ledger.message_kept(&id, None));
        id
    };
    let (first, second) = (run(now - 2 * HOUR), run(now - HOUR));

    rig.sched.message_returned(&first);
    rig.sched.message_returned(&second);
    assert_eq!(said(&rig, &first), waiting());
    assert_eq!(said(&rig, &second).0, state::SKIPPED);
    assert_eq!(rig.store.job_run_get(&second).unwrap().unwrap().reason, reason::OVERLAP);
}

/// A one-time job paused while its message is with the agent: given back, it is not sent.
#[tokio::test(flavor = "multi_thread")]
async fn a_one_time_job_paused_meanwhile_is_not_sent_again() {
    let (rig, mut job) = kept_job("j-once");
    job.trigger_kind = crate::backend::jobs::definition::trigger_kind::ONCE.to_string();
    rig.store.cron_create(&job).unwrap();
    let id = rig.sched.fire(&job, Slot::Scheduled(agentmux_common::time::now_ms())).await.run_id.unwrap();

    rig.sched.runs().unwrap().end_waiting_on_pause(&job);
    assert_eq!(said(&rig, &id).0, state::RUNNING, "with the agent");
    rig.sched.message_returned(&id);
    let run = rig.store.job_run_get(&id).unwrap().unwrap();
    assert_eq!((run.reason.as_str(), run.ended_at_ms.is_some()), (reason::PAUSED, true));
}

/// A run whose message is held waits for it: no other slot sends a copy, and the run ends with the message, missed when
/// the hold dropped it, so the job is not left waiting.
#[tokio::test(flavor = "multi_thread")]
async fn a_run_with_a_held_message_blocks_later_slots_until_the_message_ends() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open_identity_store(&dir.path().join("identity-store.db")).unwrap());
    let mstore = Arc::new(Store::open_in_memory().unwrap());
    let rig = rig_with(dir, store, Some(mstore.clone()));
    let mut job = test_job("j-held", "", "AgentY", "uid-y", "uid-creator");
    job.expression = "0 * * * *".to_string();
    job.action_kind = "drone".to_string();
    rig.store.cron_create(&job).unwrap();
    rig.sched.install_actions(Arc::new(|_, _| Box::pin(async { crate::backend::cron::ActionOutcome::MessageHeld })));
    let now = agentmux_common::time::now_ms();
    let slot = now - now % HOUR;

    let first = rig.sched.fire(&job, Slot::Scheduled(slot - 2 * HOUR)).await.run_id.unwrap();
    assert!(rig.sched.fire(&job, Slot::Scheduled(slot - HOUR)).await.run_id.is_none(), "one copy waits");
    // The hold has no such message and never delivered it.
    rig.sched.deliver_pending().await;
    let run = rig.store.job_run_get(&first).unwrap().unwrap();
    assert_eq!((run.state.as_str(), run.reason.as_str()), (state::MISSED, reason::EXPIRED));

    let second = rig.sched.fire(&job, Slot::Scheduled(slot)).await.run_id.expect("the job runs again");
    let delivered = crate::backend::storage::jekt_seen::DELIVERED_HELD;
    let secs = agentmux_common::time::now_secs();
    mstore.jekt_seen_record(delivered, "uid-y", &second, secs + 3_600, secs).unwrap();
    rig.sched.deliver_pending().await;
    let run = rig.store.job_run_get(&second).unwrap().unwrap();
    assert!(run.state != state::PENDING && run.state != state::MISSED, "it landed: {}", run.state);
    assert_eq!(rig.fire_count("j-held"), 1, "counted when it lands, not when it was held");
    rig.sched.held_landed(&second, "b1", 0);
    assert_eq!(rig.fire_count("j-held"), 1, "told twice of one message, counted once");

    // Run now, held and then landed, is none of the schedule's fires.
    let manual = rig.sched.run_now(&job, "operator").await.run_id.unwrap();
    mstore.jekt_seen_record(delivered, "uid-y", &manual, secs + 3_600, secs).unwrap();
    rig.sched.deliver_pending().await;
    assert_ne!(rig.store.job_run_get(&manual).unwrap().unwrap().state, state::PENDING);
    assert_eq!(rig.fire_count("j-held"), 1);

    // Paused while its message is held: taken back, neither sent nor missed.
    let third = rig.sched.fire(&job, Slot::Scheduled(slot + HOUR)).await.run_id.unwrap();
    rig.store.cron_set_enabled("j-held", false).unwrap();
    assert_eq!(rig.sched.held_send(&third), crate::backend::cron::HeldSend::Dropped);
    let run = rig.store.job_run_get(&third).unwrap().unwrap();
    assert_eq!((run.reason.as_str(), run.ended_at_ms.is_some()), (reason::PAUSED, true));
    let counted = rig.store.cron_get("j-held").unwrap().unwrap();
    assert_eq!((counted.missed_count, counted.last_miss_reason.as_str()), (1, reason::EXPIRED), "only the dropped one before");

    // An event job keeps one waiting copy too.
    let mut on_event = job.clone();
    on_event.id = "j-held-event".to_string();
    on_event.trigger_kind = crate::backend::jobs::definition::trigger_kind::EVENT.to_string();
    rig.store.cron_create(&on_event).unwrap();
    let event = |id: &str| crate::backend::cron::JobEvent { id: id.to_string(), source: "app".to_string(), input: serde_json::Value::Null };
    assert!(rig.sched.fire_event(&on_event, event("e1")).await.run_id.is_some());
    assert!(rig.sched.fire_event(&on_event, event("e2")).await.run_id.is_none(), "one copy waits");

    // Two delayed events, both taken before either was held: still one copy.
    let mut delayed = on_event.clone();
    delayed.id = "j-held-delayed".to_string();
    delayed.trigger_event = serde_json::json!({ "delay": 1 });
    rig.store.cron_create(&delayed).unwrap();
    let mut runs = Vec::new();
    for id in ["d1", "d2"] {
        let run = rig.sched.fire_event(&delayed, event(id)).await.run_id.unwrap();
        rig.store.job_run_add_links(&run, &serde_json::json!({ "due_at_ms": 0 })).unwrap();
        runs.push(run);
    }
    rig.sched.run_policy_pass().await;
    rig.sched.run_policy_pass().await;
    let of = |id: &str| rig.store.job_run_get(id).unwrap().unwrap();
    let got: Vec<_> = runs.iter().map(|id| (of(id).state, of(id).reason)).collect();
    let one_waits = [(state::PENDING.to_string(), reason::HELD.to_string()), (state::SKIPPED.to_string(), reason::OVERLAP.to_string())];
    assert_eq!(got, one_waits);
}

/// A message another computer holds went from here: the run ends saying so, is not retried, and is no miss or failure.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_passed_to_another_computer_is_not_a_miss() {
    let rig = rig();
    let mut job = test_job("j-passed", "", "AgentY", "uid-y", "uid-creator");
    job.expression = "0 * * * *".to_string();
    job.action_kind = "drone".to_string();
    job.policy.retries = 2;
    rig.store.cron_create(&job).unwrap();
    rig.sched.install_actions(Arc::new(|_, _| Box::pin(async { crate::backend::cron::ActionOutcome::MessagePassedOn })));
    let now = agentmux_common::time::now_ms();
    let run = rig.sched.fire(&job, Slot::Scheduled(now - now % HOUR)).await.run_id.unwrap();
    let run = rig.store.job_run_get(&run).unwrap().unwrap();
    assert_eq!((run.reason.as_str(), run.ended_at_ms.is_some()), (reason::PASSED_ON, true));
    assert!(!crate::backend::jobs::verdict::run_failed(&run), "no incident for a message that may still arrive");
    assert!(run.links["retried_by"].is_null(), "a retry would send a second copy");
    let job = rig.store.cron_get("j-passed").unwrap().unwrap();
    assert_eq!((job.missed_count, job.fire_count), (0, 1));
}

/// A held run runs from when its delivery started, so a turn that ended before that isn't taken for its own.
#[tokio::test(flavor = "multi_thread")]
async fn a_landed_held_run_starts_with_its_delivery() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open_identity_store(&dir.path().join("identity-store.db")).unwrap());
    let rig = rig_with(dir, store, Some(Arc::new(Store::open_in_memory().unwrap())));
    let mut job = test_job("j-held-start", "", "AgentY", "uid-y", "uid-creator");
    job.action_kind = "drone".to_string();
    rig.store.cron_create(&job).unwrap();
    rig.sched.install_actions(Arc::new(|_, _| Box::pin(async { crate::backend::cron::ActionOutcome::MessageHeld })));
    let run = rig.sched.run_now(&job, "operator").await.run_id.unwrap();
    let delivery_started = agentmux_common::time::now_ms() - 50;
    rig.sched.held_landed(&run, "b1", delivery_started);
    assert_eq!(rig.store.job_run_get(&run).unwrap().unwrap().started_at_ms, delivery_started);
}

/// A one-time job given another time takes back what it held for the old one, so the new one is sent.
#[tokio::test(flavor = "multi_thread")]
async fn a_held_one_time_message_gives_way_to_the_new_time() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open_identity_store(&dir.path().join("identity-store.db")).unwrap());
    let rig = rig_with(dir, store, Some(Arc::new(Store::open_in_memory().unwrap())));
    let now = agentmux_common::time::now_ms();
    let slot = now - now % HOUR;
    let mut job = test_job("j-once-held", "", "AgentY", "uid-y", "uid-creator");
    job.trigger_kind = crate::backend::jobs::definition::trigger_kind::ONCE.to_string();
    job.once_at_ms = Some(slot - HOUR);
    job.action_kind = "drone".to_string();
    rig.store.cron_create(&job).unwrap();
    rig.sched.install_actions(Arc::new(|_, _| Box::pin(async { crate::backend::cron::ActionOutcome::MessageHeld })));

    let old = rig.sched.fire(&job, Slot::Scheduled(slot - HOUR)).await.run_id.unwrap();
    job.once_at_ms = Some(slot);
    let new = rig.sched.fire(&job, Slot::Scheduled(slot)).await.run_id.expect("the new time sends");
    let old = rig.store.job_run_get(&old).unwrap().unwrap();
    assert_eq!((old.reason.as_str(), old.ended_at_ms.is_some()), (reason::EXPIRED, true));
    let new = rig.store.job_run_get(&new).unwrap().unwrap();
    assert_eq!((new.state.as_str(), new.reason.as_str(), new.ended_at_ms), (state::PENDING, reason::HELD, None));
}

/// A `drone` job's pending fire goes back through the job's action, never the row's own target and prompt, and one
/// that still reaches no one waits again.
#[tokio::test(flavor = "multi_thread")]
async fn a_pending_drone_fire_is_retried_through_its_action() {
    let rig = rig();
    let mut job = test_job("j-drone", "stale text", "AgentY", "uid-y", "uid-creator");
    job.expression = "0 * * * *".to_string();
    job.catch_up = CATCH_UP_LATEST.to_string();
    job.action_kind = "drone".to_string();
    rig.store.cron_create(&job).unwrap();
    let away = Arc::new(Mutex::new(true));
    let (gone, ledger) = (away.clone(), rig.ledger.clone());
    rig.sched.install_actions(Arc::new(move |_, run_id| {
        // As the server's: the drone run attaches to the row before its message is tried.
        ledger.drone_attached(&run_id, &format!("dr-{run_id}"), &serde_json::Value::Null, agentmux_common::time::now_ms());
        let away = *gone.lock().unwrap();
        Box::pin(async move {
            if away {
                crate::backend::cron::ActionOutcome::TargetStopped
            } else {
                crate::backend::cron::ActionOutcome::MessageDelivered { block_id: Some("b1".to_string()) }
            }
        })
    }));
    let now = agentmux_common::time::now_ms();
    let run = rig.sched.fire(&job, Slot::Scheduled(now - now % HOUR)).await.run_id.unwrap();
    *rig.present.lock().unwrap() = true;

    assert_eq!(rig.sched.deliver_pending().await, 0);
    let r = rig.store.job_run_get(&run).unwrap().unwrap();
    assert_eq!((r.state.as_str(), r.ended_at_ms), (state::PENDING, None), "it waits again");

    *away.lock().unwrap() = false;
    assert_eq!(rig.sched.deliver_pending().await, 1);
    assert_eq!(rig.store.job_run_get(&run).unwrap().unwrap().state, state::RUNNING);
    assert!(rig.seen.lock().unwrap().is_empty(), "the row's own prompt is never sent");
}

/// A pending fire whose delivery answers with something the held-jekt replay
/// retries (the agent still starting, not signed in) stays pending for the
/// next wake; a refusal that isn't transient closes it.
#[tokio::test(flavor = "multi_thread")]
async fn a_pending_fire_survives_a_try_again_answer() {
    let rig = rig();
    let job = rig.job("j-retry", CATCH_UP_LATEST);
    rig.answer(NOT_FOUND);
    let now = agentmux_common::time::now_ms();
    let run = rig.sched.fire(&job, Slot::Scheduled(now - now % HOUR)).await.run_id.unwrap();
    *rig.present.lock().unwrap() = true;
    for answer in [
        r#"{"success": false, "error": "persistent process is still starting up — try again shortly"}"#,
        r#"{"success": false, "error": "identity spawn gate: no credentials for claude"}"#,
        r#"{"success": false, "error": "rate limit exceeded"}"#,
        r#"{"success": false, "error": "agent y's account is out of quota"}"#,
    ] {
        rig.answer(answer);
        assert_eq!(rig.sched.deliver_pending().await, 0);
        let r = rig.store.job_run_get(&run).unwrap().unwrap();
        assert_eq!((r.state.as_str(), r.ended_at_ms), (state::PENDING, None), "{answer}");
    }
    rig.answer(DELIVERED);
    assert_eq!(rig.sched.deliver_pending().await, 1, "delivered on the next pass");
    assert_eq!(rig.store.job_run_get(&run).unwrap().unwrap().state, state::RUNNING);

    // A refusal that won't change by waiting closes the pending fire.
    rig.ledger.turn_finished(&run, infra::OK, None, "");
    rig.answer(NOT_FOUND);
    let refused = rig.sched.fire(&job, Slot::Scheduled(now - now % HOUR + HOUR)).await.run_id.unwrap();
    rig.answer(r#"{"success": false, "error": "subprocess controller does not accept raw input"}"#);
    rig.sched.deliver_pending().await;
    let r = rig.store.job_run_get(&refused).unwrap().unwrap();
    assert_eq!((r.state.as_str(), r.infra.as_str()), (state::FINISHED, infra::ERROR));
}

/// A pending fire refused for the agent's model route waits, as a held message does: the person can pick another
/// model, and a saved route that could not be read may read the next time.
#[test]
fn a_pending_fire_waits_when_the_model_route_refuses_it() {
    use crate::identity::resolver::SpawnGateError;
    for refusal in [SpawnGateError::ModelRouteUnreadable, SpawnGateError::ModelRouteUnusable { route: "openrouter".into(), model: "gone/model".into() }] {
        assert!(retry_later(&refusal.turn_error()), "{refusal:?}");
    }
}

/// A job one fire short of max_fires whose pending fire is delivered is
/// disabled and its loop stopped: it doesn't fire again.
#[tokio::test(flavor = "multi_thread")]
async fn a_delivered_pending_fire_counts_toward_max_fires() {
    let rig = rig();
    let mut job = test_job("j-max", "check the build", "AgentY", "uid-y", "uid-creator");
    job.expression = "0 * * * *".to_string();
    job.catch_up = CATCH_UP_LATEST.to_string();
    job.max_fires = Some(2);
    job.fire_count = 1;
    rig.store.cron_create(&job).unwrap();
    rig.sched.schedule_job(&job);
    rig.answer(NOT_FOUND);
    let now = agentmux_common::time::now_ms();
    rig.sched.fire(&job, Slot::Scheduled(now - now % HOUR)).await;
    *rig.present.lock().unwrap() = true;
    rig.answer(DELIVERED);
    assert_eq!(rig.sched.deliver_pending().await, 1);
    let stored = rig.store.cron_get("j-max").unwrap().unwrap();
    assert_eq!((stored.fire_count, stored.enabled), (2, false), "at max_fires: disabled");
    assert!(!rig.sched.is_scheduled("j-max"), "its loop is stopped, so it doesn't fire again");
}

/// A `latest` job its loop disabled for its age bound keeps its pending fire
/// while still inside that bound: one minute in, with a 90 s lifetime, its
/// fire is missed and the job disabled (its next slot would pass the
/// bound); at 70 s its agent is back and the fire is delivered, without
/// re-enabling the job. Past the bound, or after a pause, it expires.
#[tokio::test(flavor = "multi_thread")]
async fn an_age_disabled_jobs_pending_fire_survives_inside_its_lifetime() {
    for case in ["inside", "past", "paused"] {
        let rig = rig();
        let mut job = test_job(&format!("j-age-{case}"), "p", "AgentY", "uid-y", "c");
        // Hourly, so a slot boundary can't fall inside the test.
        job.expression = "0 * * * *".to_string();
        job.catch_up = CATCH_UP_LATEST.to_string();
        let now = chrono::Utc::now().timestamp();
        job.created_at = if case == "past" { now - 95 } else { now - 70 };
        job.max_age_secs = Some(90);
        rig.store.cron_create(&job).unwrap();
        rig.answer(NOT_FOUND);
        let now_ms = agentmux_common::time::now_ms();
        let run = rig.sched.fire(&job, Slot::Scheduled(now_ms - now_ms % HOUR)).await.run_id.unwrap();
        if case == "paused" {
            rig.store.cron_set_enabled(&job.id, false).unwrap();
        } else {
            rig.sched.disable_for_test(&job.id, "max_age_secs would be reached before the next scheduled fire");
        }
        *rig.present.lock().unwrap() = true;
        rig.answer(DELIVERED);
        let delivered = rig.sched.deliver_pending().await;
        let r = rig.store.job_run_get(&run).unwrap().unwrap();
        let stored = rig.store.cron_get(&job.id).unwrap().unwrap();
        assert!(!stored.enabled, "{case}: delivering never re-enables the job");
        if case == "inside" {
            assert_eq!((delivered, r.state.as_str()), (1, state::RUNNING), "{case}");
        } else {
            assert_eq!((delivered, r.reason.as_str(), r.ended_at_ms.is_some()), (0, reason::EXPIRED, true), "{case}");
        }
    }
}

/// A pending fire expires at the job's next fire time, and a delivered
/// scheduled fire ends an older pending one as expired.
#[tokio::test(flavor = "multi_thread")]
async fn a_pending_fire_expires_at_the_next_fire_time() {
    let rig = rig();
    let job = rig.job("j-exp", CATCH_UP_LATEST);
    rig.answer(NOT_FOUND);
    let now = agentmux_common::time::now_ms();
    let old_slot = now - now % HOUR - 5 * HOUR;
    let stale = rig.sched.fire(&job, Slot::Scheduled(old_slot)).await.run_id.unwrap();
    *rig.present.lock().unwrap() = true;
    rig.answer(DELIVERED);
    assert_eq!(rig.sched.deliver_pending().await, 0, "its next fire time has passed");
    let r = rig.store.job_run_get(&stale).unwrap().unwrap();
    assert_eq!((r.state.as_str(), r.reason.as_str()), (state::PENDING, reason::EXPIRED));

    rig.answer(NOT_FOUND);
    let waiting = rig.sched.fire(&job, Slot::Scheduled(now - now % HOUR)).await.run_id.unwrap();
    rig.answer(DELIVERED);
    rig.sched.fire(&job, Slot::Scheduled(now - now % HOUR + HOUR)).await;
    let r = rig.store.job_run_get(&waiting).unwrap().unwrap();
    assert_eq!((r.reason.as_str(), r.ended_at_ms.is_some()), (reason::EXPIRED, true));
}

/// Start a scheduler over one hourly job whose missed slots are counted from
/// `last_fired`, or from `created_at` when it never fired; returns its runs
/// and how many fires were delivered.
///
/// One instant, read once, decides the job's history and what the scheduler
/// counts as missed, so an hour turning over mid-test can't add a slot. The
/// result is read once the run has reached its end state (the skip row, and for
/// `latest` the catch-up row with its delivery), however long that takes under
/// load, not after a fixed number of polls.
async fn startup_case(policy: &str, never_fired: bool, fires: usize) -> (Vec<JobRun>, usize) {
    let rig = rig();
    let id = format!("j-start-{policy}-{never_fired}");
    // The job's own loop runs on the real clock and fires its next slot at the
    // top of the next hour plus this offset: keep it beyond the wait below.
    assert!(crate::backend::cron::schedule::jitter_ms(&id) > 30_000, "{id}");
    let mut job = test_job(&id, "p", "AgentY", "uid-y", "c");
    job.expression = "0 * * * *".into();
    job.catch_up = policy.into();
    // 3 h 10 min ago: three hourly slots missed since.
    let now_dt = chrono::Utc::now();
    let now = now_dt.timestamp();
    let boundary = now - now % 3600 - 3 * 3600 + 60;
    if never_fired {
        job.created_at = boundary;
    } else {
        job.last_fired = Some(boundary);
        job.created_at = boundary - 86_400;
    }
    rig.store.cron_create(&job).unwrap();
    rig.sched.start_at(now_dt).await;
    let mut runs = Vec::new();
    let mut delivered = 0;
    for _ in 0..1_000 {
        runs = rig.runs(&job.id);
        delivered = rig.seen.lock().unwrap().len();
        let skipped = runs.iter().any(|r| r.state == state::SKIPPED);
        let caught_up = runs.iter().filter(|r| r.trigger == TRIGGER_CATCH_UP && r.state != state::SCHEDULED).count();
        if skipped && caught_up == fires && delivered == fires {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    rig.sched.cancel_job(&job.id);
    (runs, delivered)
}

/// A one-time job that came due while AgentMux was off runs late even though the job skips missed fires: it has no
/// later slot.
#[tokio::test(flavor = "multi_thread")]
async fn a_one_time_job_due_while_off_runs_late() {
    let rig = rig();
    let now_dt = chrono::Utc::now();
    let mut job = test_job("j-once", "p", "AgentY", "uid-y", "c");
    job.trigger_kind = "once".into();
    job.expression = String::new();
    job.once_at_ms = Some(now_dt.timestamp_millis() - HOUR);
    job.created_at = now_dt.timestamp() - 2 * 3600;
    rig.store.cron_create(&job).unwrap();
    rig.sched.start_at(now_dt).await;
    for _ in 0..1_000 {
        if !rig.seen.lock().unwrap().is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    rig.sched.cancel_job(&job.id);
    let seen = rig.seen.lock().unwrap().clone();
    assert_eq!(seen.len(), 1, "one fire");
    assert!(seen[0].message.contains("(late)"), "{}", seen[0].message);
    assert!(rig.runs("j-once").iter().all(|r| r.state != state::SKIPPED));
}

/// A one-time job whose age limit passed while AgentMux was off does not run late.
#[tokio::test(flavor = "multi_thread")]
async fn a_one_time_job_past_its_age_limit_does_not_run_late() {
    let rig = rig();
    let now_dt = chrono::Utc::now();
    let mut job = test_job("j-once-old", "p", "AgentY", "uid-y", "c");
    job.trigger_kind = "once".into();
    job.expression = String::new();
    job.once_at_ms = Some(now_dt.timestamp_millis() - HOUR);
    job.created_at = now_dt.timestamp() - 2 * 3600;
    job.max_age_secs = Some(90 * 60);
    rig.store.cron_create(&job).unwrap();
    rig.sched.start_at(now_dt).await;
    // The job's own loop switches it off once the catch-up is settled.
    for _ in 0..1_000 {
        if !rig.store.cron_get(&job.id).unwrap().unwrap().enabled {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert!(!rig.store.cron_get(&job.id).unwrap().unwrap().enabled);
    assert!(rig.seen.lock().unwrap().is_empty(), "nothing sent");
    let runs = rig.runs("j-once-old");
    assert!(runs.iter().all(|r| r.state == state::SKIPPED) && !runs.is_empty(), "{runs:?}");
}

/// At startup no agent is registered yet: the late run of a one-time job waits for its agent, whatever its catch-up.
#[tokio::test(flavor = "multi_thread")]
async fn a_late_one_time_job_whose_agent_is_away_is_delivered_when_it_is_back() {
    let rig = rig();
    let now_dt = chrono::Utc::now();
    let mut job = test_job("j-once-away", "p", "AgentY", "uid-y", "c");
    job.trigger_kind = "once".into();
    job.expression = String::new();
    job.once_at_ms = Some(now_dt.timestamp_millis() - HOUR);
    job.created_at = now_dt.timestamp() - 2 * 3600;
    rig.store.cron_create(&job).unwrap();
    rig.answer(NOT_FOUND);
    rig.sched.start_at(now_dt).await;
    for _ in 0..1_000 {
        if rig.runs("j-once-away").iter().any(|r| r.state == state::PENDING) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert!(rig.runs("j-once-away").iter().any(|r| r.state == state::PENDING), "{:?}", rig.runs("j-once-away"));

    rig.answer(DELIVERED);
    *rig.present.lock().unwrap() = true;
    // The scheduler's own pass may get there first.
    for _ in 0..1_000 {
        rig.sched.deliver_pending().await;
        if rig.fire_count("j-once-away") == 1 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    rig.sched.cancel_job(&job.id);
    assert_eq!(rig.fire_count("j-once-away"), 1);
    assert_eq!(rig.seen.lock().unwrap().len(), 2, "tried once at startup, delivered once after");
}

/// A one-time job due a minute ago whose run waits for its agent: its id.
async fn once_waiting_for_its_agent(rig: &Rig, id: &str) -> (crate::backend::storage::cron::CronJob, String) {
    let at = agentmux_common::time::now_ms() - MIN;
    let mut job = test_job(id, "p", "AgentY", "uid-y", "c");
    job.trigger_kind = "once".into();
    job.expression = String::new();
    job.once_at_ms = Some(at);
    rig.store.cron_create(&job).unwrap();
    rig.answer(NOT_FOUND);
    let run = rig.sched.fire(&job, Slot::Scheduled(at)).await.run_id.unwrap();
    assert_eq!(rig.store.job_run_get(&run).unwrap().unwrap().state, state::PENDING);
    *rig.present.lock().unwrap() = true;
    rig.answer(DELIVERED);
    (job, run)
}

/// Given another time while its run waits, a one-time job sends at the new time only.
#[tokio::test(flavor = "multi_thread")]
async fn a_one_time_jobs_waiting_run_ends_when_the_job_is_given_another_time() {
    let rig = rig();
    let (mut job, run) = once_waiting_for_its_agent(&rig, "j-redated").await;
    job.once_at_ms = Some(agentmux_common::time::now_ms() + HOUR);
    rig.store.cron_update_definition(&job).unwrap();
    assert_eq!(rig.sched.deliver_pending().await, 0);
    let r = rig.store.job_run_get(&run).unwrap().unwrap();
    assert_eq!((r.reason.as_str(), r.ended_at_ms.is_some()), (reason::EXPIRED, true));
}

/// A one-time job past its age limit sends nothing, though its agent is back within the day.
#[tokio::test(flavor = "multi_thread")]
async fn a_one_time_jobs_waiting_run_ends_at_the_jobs_age_limit() {
    let rig = rig();
    let (mut job, run) = once_waiting_for_its_agent(&rig, "j-aged").await;
    job.max_age_secs = Some(0);
    rig.store.cron_update_definition(&job).unwrap();
    assert_eq!(rig.sched.deliver_pending().await, 0);
    let r = rig.store.job_run_get(&run).unwrap().unwrap();
    assert_eq!((r.reason.as_str(), r.ended_at_ms.is_some()), (reason::EXPIRED, true));
}

/// A pause calls the message off, though a one-time job that fired was switched off already.
#[tokio::test(flavor = "multi_thread")]
async fn pausing_a_one_time_job_ends_the_run_that_waits_for_its_agent() {
    let rig = rig();
    let (job, run) = once_waiting_for_its_agent(&rig, "j-called-off").await;
    rig.store.cron_set_enabled(&job.id, false).unwrap();
    rig.ledger.end_waiting_on_pause(&job);
    assert_eq!(rig.sched.deliver_pending().await, 0);
    let r = rig.store.job_run_get(&run).unwrap().unwrap();
    assert_eq!((r.reason.as_str(), r.ended_at_ms.is_some()), (reason::PAUSED, true));
}

/// A run cut by a restart is an infrastructure failure: the job's retries are used.
#[tokio::test(flavor = "multi_thread")]
async fn a_run_cut_by_a_restart_is_retried() {
    let rig = rig();
    let mut job = test_job("j-crash", "p", "AgentY", "uid-y", "c");
    job.expression = "0 * * * *".into();
    job.policy.retries = 1;
    rig.store.cron_create(&job).unwrap();
    let run = rig.sched.fire(&job, Slot::Scheduled(1_800_000_000_000)).await.run_id.unwrap();
    assert_eq!(rig.ledger.recover_after_restart_except(&Default::default()), 1);
    let runs = rig.runs("j-crash");
    assert_eq!(runs.len(), 2, "the next attempt is filed");
    let next = runs.iter().find(|r| r.id != run).unwrap();
    assert_eq!((next.trigger.as_str(), next.attempt), (TRIGGER_RETRY, 2));
}

/// Startup: a job that missed slots while AgentMux was off gets one
/// collapsed `app_not_running` skip; `latest` also fires once for the newest
/// slot, `skip` doesn't. A job that never fired counts from its creation, so
/// a slot after it was created is caught up too (§5.2).
#[tokio::test(flavor = "multi_thread")]
async fn startup_records_slots_missed_while_off_by_catch_up_policy() {
    for never_fired in [false, true] {
        for (policy, fires, skipped) in [(CATCH_UP_LATEST, 1, 2), (CATCH_UP_SKIP, 0, 3)] {
            let (runs, delivered) = startup_case(policy, never_fired, fires).await;
            let case = format!("{policy}, never_fired={never_fired}");
            let skips: Vec<_> = runs.iter().filter(|r| r.state == state::SKIPPED).collect();
            assert_eq!(skips.len(), 1, "{case}: one collapsed row: {runs:?}");
            assert_eq!((skips[0].reason.as_str(), skips[0].skip_count), (reason::APP_NOT_RUNNING, skipped), "{case}");
            let catch_ups = runs.iter().filter(|r| r.trigger == TRIGGER_CATCH_UP).count();
            assert_eq!(catch_ups, fires, "{case}: {runs:?}");
            assert_eq!(delivered, fires, "{case}");
        }
    }
}

/// A slot that passed while the job was paused, with AgentMux closed so nothing recorded it, was not missed: resumed by
/// either way in, the job doesn't catch it up at the next start (#51436).
#[tokio::test(flavor = "multi_thread")]
async fn a_slot_that_passed_while_the_job_was_paused_is_not_caught_up() {
    for by_edit in [false, true] {
        let rig = rig();
        let now_dt = chrono::Utc::now();
        let mut job = test_job("j-resumed", "p", "AgentY", "uid-y", "c");
        job.expression = "0 * * * *".into();
        job.catch_up = CATCH_UP_LATEST.into();
        job.created_at = now_dt.timestamp() - 86_400;
        job.last_fired = Some(now_dt.timestamp() - 3 * 3_600);
        job.enabled = false;
        rig.store.cron_create(&job).unwrap();
        if by_edit {
            job.enabled = true;
            rig.store.cron_update_definition(&job).unwrap();
        } else {
            rig.store.cron_set_enabled(&job.id, true).unwrap();
        }
        let resumed = rig.store.cron_get(&job.id).unwrap().unwrap().enabled_at.expect("the resume is recorded");
        // Switched on again while it is on: still resumed when it was.
        rig.store.cron_set_enabled(&job.id, true).unwrap();
        assert_eq!(rig.store.cron_get(&job.id).unwrap().unwrap().enabled_at, Some(resumed));

        rig.sched.start_at(now_dt).await;
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        rig.sched.cancel_job(&job.id);
        assert!(rig.runs(&job.id).is_empty(), "by_edit={by_edit}: {:?}", rig.runs(&job.id));
        assert!(rig.seen.lock().unwrap().is_empty());
    }
}

/// A scheduler on `rig`'s ledger whose deliveries say when they are reached, then wait for `go` and answer `answer`.
fn held_delivery(rig: &Rig, answer: &'static str) -> (Arc<CronScheduler>, tokio::sync::watch::Sender<bool>, tokio::sync::mpsc::UnboundedReceiver<()>) {
    let slow = CronScheduler::new(Some(rig.store.clone()), reqwest::Client::new(), String::new(), String::new(), rig.broker.clone());
    slow.install_runs(rig.ledger.clone());
    let (go, wait) = tokio::sync::watch::channel(false);
    let (reached, at_delivery) = tokio::sync::mpsc::unbounded_channel();
    slow.install_delivery(Arc::new(move |_, _| {
        let (mut wait, reached) = (wait.clone(), reached.clone());
        Box::pin(async move {
            let _ = reached.send(());
            let _ = wait.wait_for(|go| *go).await;
            serde_json::from_str(answer).unwrap()
        })
    }));
    (slow, go, at_delivery)
}

/// Pausing or editing a job while its fire is being delivered ends its timer, not the delivery: the run is closed as
/// any other, and takes no place afterwards.
#[tokio::test(flavor = "multi_thread")]
async fn pausing_a_job_while_it_fires_leaves_no_open_run() {
    let rig = rig();
    let mut job = rig.job("j-paused-mid-fire", CATCH_UP_SKIP);
    // Due in a moment, so the timer itself fires. Stored too: the timer reads the job again when it wakes.
    job.trigger_kind = "once".to_string();
    job.once_at_ms = Some(agentmux_common::time::now_ms() + 500);
    assert!(rig.store.cron_update_definition(&job).unwrap());
    let (slow, go, mut at_delivery) = held_delivery(&rig, DELIVERED);
    slow.schedule_job(&job);
    tokio::time::timeout(std::time::Duration::from_secs(10), at_delivery.recv()).await.expect("it fires").unwrap();
    assert_eq!(rig.store.job_runs_occupying().unwrap().len(), 1);

    slow.cancel_job(&job.id);
    go.send(true).unwrap();
    let run_id = rig.runs(&job.id)[0].id.clone();
    rig.wait_for(&run_id, |r| r.state != state::SCHEDULED).await;
}

/// Two schedulers sharing the identity store account for the same startup
/// interval: the downtime is counted once, whether its skip starts a row or
/// folds into an earlier one.
#[tokio::test(flavor = "multi_thread")]
async fn two_schedulers_count_the_same_downtime_once() {
    let a = rig();
    let b = RunLedger::new(a.store.clone(), None, Arc::new(Broker::new()));
    let job = a.job("j-down", CATCH_UP_SKIP);
    let first = 1_800_000_000_000;
    a.ledger.record_missed(&job, first, 5, reason::APP_NOT_RUNNING);
    b.record_missed(&job, first, 5, reason::APP_NOT_RUNNING);
    let skips = a.runs("j-down");
    assert_eq!(skips.iter().map(|r| r.skip_count).collect::<Vec<_>>(), vec![5]);

    // The next downtime folds into that row; the second scheduler still finds
    // its first slot leased and adds nothing.
    let later = first + 10 * HOUR;
    a.ledger.record_missed(&job, later, 3, reason::APP_NOT_RUNNING);
    b.record_missed(&job, later, 3, reason::APP_NOT_RUNNING);
    let skips = a.runs("j-down");
    assert_eq!(skips.len(), 1, "consecutive skips show as one row");
    assert_eq!(skips[0].skip_count, 8, "each downtime counted once");
}

/// After a restart, this channel's cron runs left `scheduled` or `running`
/// and its Drone runs left `running` are interrupted, in both tables; a
/// pending fire keeps waiting.
#[tokio::test(flavor = "multi_thread")]
async fn interrupted_runs_are_closed_after_a_restart() {
    use crate::backend::storage::drone_types::DroneRun;
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open_identity_store(&dir.path().join("identity-store.db")).unwrap());
    let mstore = Arc::new(Store::open_in_memory().unwrap());
    let ledger = RunLedger::new(store.clone(), Some(mstore.clone()), Arc::new(Broker::new()));
    let job = test_job("j-restart", "p", "AgentY", "uid-y", "c");
    let Begin::Run(running) = ledger.begin_cron(&job, TRIGGER_SCHEDULE, Some(1), BY_SCHEDULER) else { panic!() };
    store.job_run_mark_running(&running, "uid-y", "b1", "", "", 5).unwrap();
    let Begin::Run(scheduled) = ledger.begin_cron(&job, TRIGGER_SCHEDULE, Some(2), BY_SCHEDULER) else { panic!() };
    let Begin::Run(pending) = ledger.begin_cron(&job, TRIGGER_SCHEDULE, Some(3), BY_SCHEDULER) else { panic!() };
    store.job_run_set_undelivered(&pending, state::PENDING, reason::TARGET_STOPPED, 6).unwrap();
    // Another channel's running run is not this instance's to close.
    let mut theirs = JobRun::new("theirs", "j-restart", SOURCE_CRON, "n", TRIGGER_MANUAL, state::RUNNING, 7);
    theirs.recorded_by = "some-other-channel@1.0.0".into();
    store.job_run_insert(&theirs).unwrap();

    mstore
        .drone_run_insert(&DroneRun {
            id: "dr1".into(),
            drone_id: "d1".into(),
            status: "running".into(),
            started_at: 1,
            ended_at: 0,
            block_states: Default::default(),
            output: String::new(),
            error: String::new(),
        })
        .unwrap();
    let drone_row = ledger.drone_started("dr1", "d1", "My drone", 1, &Value::Null).unwrap();

    assert_eq!(ledger.recover_after_restart(), 3);
    for id in [&running, &scheduled, &drone_row] {
        let r = store.job_run_get(id).unwrap().unwrap();
        assert_eq!((r.state.as_str(), r.infra.as_str()), (state::FINISHED, infra::INTERRUPTED), "{id}");
    }
    assert_eq!(store.job_run_get(&pending).unwrap().unwrap().ended_at_ms, None, "a pending fire keeps waiting");
    assert_eq!(store.job_run_get("theirs").unwrap().unwrap().state, state::RUNNING);
    let drone = mstore.drone_runs_for("d1", 10).unwrap();
    assert_eq!(drone[0].status, DRONE_STATUS_INTERRUPTED);
    assert!(drone[0].ended_at > 0);
}

/// A Drone run is a `manual` ledger row linked to the run, closed with the
/// summed cost of its Agent blocks.
#[tokio::test(flavor = "multi_thread")]
async fn a_drone_run_is_written_to_the_ledger_with_its_cost() {
    use crate::backend::storage::drone_types::BlockState;
    let rig = rig();
    let id = rig.ledger.drone_started("dr-9", "d-9", "Nightly graph", 100, &Value::Null).unwrap();
    let r = rig.store.job_run_get(&id).unwrap().unwrap();
    assert_eq!((r.job_source.as_str(), r.trigger.as_str(), r.state.as_str()), (SOURCE_DRONE, TRIGGER_MANUAL, state::RUNNING));
    assert_eq!((r.job_name.as_str(), r.links["drone_run_id"].as_str()), ("Nightly graph", Some("dr-9")));
    let states: std::collections::HashMap<String, BlockState> = [(
        "a1".to_string(),
        BlockState {
            status: "done".into(),
            output: Some(json!({"cost_usd": 0.12})),
            error: None,
            started_at: None,
            completed_at: None,
        },
    )]
    .into_iter()
    .collect();
    rig.ledger.drone_finished(&id, true, &states, "");
    let r = rig.store.job_run_get(&id).unwrap().unwrap();
    assert_eq!((r.state.as_str(), r.infra.as_str(), r.cost_usd, r.outcome.as_str()), (state::FINISHED, infra::OK, 0.12, "ok"));

    let failed = rig.ledger.drone_started("dr-10", "d-9", "Nightly graph", 200, &Value::Null).unwrap();
    rig.ledger.drone_finished(&failed, false, &Default::default(), "block t1: boom");
    let r = rig.store.job_run_get(&failed).unwrap().unwrap();
    assert_eq!((r.infra.as_str(), r.summary.as_str(), r.outcome.as_str()), (infra::ERROR, "block t1: boom", "failed"));
    assert_eq!(rig.store.job_runs_for_job("d-9", 10, None).unwrap().len(), 2);
}

/// A run that is stopped closes before its turn says what it cost. The cost still counts toward the day.
#[tokio::test(flavor = "multi_thread")]
async fn a_stopped_runs_cost_counts_when_its_turn_ends() {
    let rig = rig();
    let job = rig.job("j-stop", CATCH_UP_SKIP);
    let run_id = rig.sched.fire(&job, Slot::Scheduled(1_800_000_000_000)).await.run_id.unwrap();
    let started = agentmux_common::time::now_ms();
    let turn = |end: serde_json::Value, ended: serde_json::Value, cost: f64| {
        json!({ "block_id": "b1", "turn_id": started, "started_at_ms": started, "ended_at_ms": ended, "active": end.is_null(), "end": end,
            "cost_usd": cost, "output_tokens": 10, "steps": 1 })
    };
    rig.publish_turn(turn(Value::Null, Value::Null, 0.0));
    let run = rig.wait_for(&run_id, |r| r.turn_id.is_some()).await;
    assert!(rig.ledger.stop_run(&run, infra::TIMEOUT, reason::TIMEOUT, "stopped after 5 minutes (timeout_minutes)"));

    rig.publish_turn(turn(json!("interrupted"), json!(started + 1), 3.0));
    let run = rig.wait_for(&run_id, |r| r.cost_known).await;
    assert_eq!((run.cost_usd, run.infra.as_str(), run.reason.as_str()), (3.0, infra::TIMEOUT, reason::TIMEOUT));
    assert_eq!(rig.store.job_runs_cost_since(&job.id, 0).unwrap(), (3.0, true));

    // A cost already known is not written over.
    let again = RunCost { cost_usd: 9.0, cost_known: true, output_tokens: 0, steps: 0 };
    assert!(!rig.store.job_run_late_cost(&run_id, again).unwrap());
}

#[path = "policy_runs_tests.rs"]
mod policy_runs;

#[path = "caps_runs_tests.rs"]
mod caps_runs;

#[path = "event_runs_tests.rs"]
mod event_runs;

#[path = "app_event_runs_tests.rs"]
mod app_event_runs;

#[path = "file_watch_runs_tests.rs"]
mod file_watch_runs;

#[path = "poll_runs_tests.rs"]
mod poll_runs;

#[path = "expect_runs_tests.rs"]
mod expect_runs;

/// A Drone run that is being taken up again from its checkpoints is not closed
/// by the restart: its ledger row and its `db_drone_runs` row stay open.
#[tokio::test(flavor = "multi_thread")]
async fn a_drone_run_that_is_resuming_is_left_open_by_the_restart() {
    use crate::backend::storage::drone_types::DroneRun;
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open_identity_store(&dir.path().join("identity-store.db")).unwrap());
    let mstore = Arc::new(Store::open_in_memory().unwrap());
    let ledger = RunLedger::new(store.clone(), Some(mstore.clone()), Arc::new(Broker::new()));
    let row = |id: &str| DroneRun {
        id: id.into(),
        drone_id: "d1".into(),
        status: "running".into(),
        started_at: 1,
        ended_at: 0,
        block_states: Default::default(),
        output: String::new(),
        error: String::new(),
    };
    for id in ["dr-resume", "dr-lost"] {
        mstore.drone_run_insert(&row(id)).unwrap();
    }
    let resumed = ledger.drone_started("dr-resume", "d1", "My drone", 1, &Value::Null).unwrap();
    let lost = ledger.drone_started("dr-lost", "d1", "My drone", 2, &Value::Null).unwrap();
    assert_eq!(ledger.open_run_of_drone("dr-resume"), Some(resumed.clone()));
    assert_eq!(ledger.open_run_of_drone("dr-none"), None);

    let resuming: std::collections::HashSet<String> = ["dr-resume".to_string()].into();
    assert_eq!(ledger.recover_after_restart_except(&resuming), 1);
    assert_eq!(store.job_run_get(&resumed).unwrap().unwrap().state, state::RUNNING);
    let lost_row = store.job_run_get(&lost).unwrap().unwrap();
    assert_eq!((lost_row.state.as_str(), lost_row.infra.as_str()), (state::FINISHED, infra::INTERRUPTED));
    let drone: std::collections::HashMap<String, String> = mstore.drone_runs_for("d1", 10).unwrap().into_iter().map(|r| (r.id, r.status)).collect();
    assert_eq!((drone["dr-resume"].as_str(), drone["dr-lost"].as_str()), ("running", DRONE_STATUS_INTERRUPTED));
    assert_eq!(ledger.open_run_of_drone("dr-lost"), None, "a closed row is not open");
}

/// Paused while its message is being delivered, a one-time job sends nothing later: neither when its agent, which turns
/// out to be stopped, is back, nor as a retry of a delivery that failed.
#[tokio::test(flavor = "multi_thread")]
async fn a_one_time_job_paused_while_it_fires_is_not_sent_later() {
    const FAILED: &str = r#"{"success": false, "error": "the pane did not answer"}"#;
    for (id, answer) in [("j-paused-away", NOT_FOUND), ("j-paused-failed", FAILED)] {
        let rig = rig();
        let at = agentmux_common::time::now_ms() - 1_000;
        let mut job = test_job(id, "p", "AgentY", "uid-y", "c");
        job.trigger_kind = "once".into();
        job.expression = String::new();
        job.once_at_ms = Some(at);
        job.policy.retries = 1;
        rig.store.cron_create(&job).unwrap();
        let (slow, go, mut at_delivery) = held_delivery(&rig, answer);
        let (sched, fired) = (slow.clone(), job.clone());
        let fire = tokio::spawn(async move { sched.fire(&fired, Slot::Scheduled(at)).await });
        tokio::time::timeout(std::time::Duration::from_secs(10), at_delivery.recv()).await.expect("it fires").unwrap();

        rig.store.cron_set_enabled(&job.id, false).unwrap();
        rig.ledger.end_waiting_on_pause(&job);
        go.send(true).unwrap();
        fire.await.unwrap();

        let runs = rig.runs(&job.id);
        assert_eq!(runs.len(), 1, "{id}: no retry is filed: {runs:?}");
        assert!(runs[0].ended_at_ms.is_some(), "{id}: nothing waits: {:?}", runs[0]);
        *rig.present.lock().unwrap() = true;
        assert_eq!(rig.sched.deliver_pending().await, 0, "{id}");
        assert!(rig.seen.lock().unwrap().is_empty(), "{id}: sent after the pause");
    }
}

/// Whoever asked for a run may be gone before it is delivered (a request whose caller hung up): the run is closed all the same.
#[tokio::test(flavor = "multi_thread")]
async fn a_run_now_whose_caller_is_gone_is_still_closed() {
    let rig = rig();
    let job = rig.job("j-gone-caller", CATCH_UP_SKIP);
    let (slow, go, mut at_delivery) = held_delivery(&rig, DELIVERED);
    let (sched, asked) = (slow.clone(), job.clone());
    let caller = tokio::spawn(async move { sched.run_now(&asked, "operator").await });
    tokio::time::timeout(std::time::Duration::from_secs(10), at_delivery.recv()).await.expect("it is delivered").unwrap();
    caller.abort();
    let _ = caller.await;
    go.send(true).unwrap();
    let run_id = rig.runs(&job.id)[0].id.clone();
    rig.wait_for(&run_id, |r| r.state != state::SCHEDULED).await;
}
