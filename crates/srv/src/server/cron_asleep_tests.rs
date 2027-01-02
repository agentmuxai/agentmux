// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A schedule due for an agent that isn't running: the whole path from the fire, through its Drone's Message step and the
//! hold, to the delivery once the agent is up.

use std::sync::Mutex;
use std::time::Duration;

use super::*;
use crate::backend::cron::Slot;
use crate::backend::reactive::types::SenderDelivery;
use crate::backend::storage::job_runs::{reason, state as run_state, JobRun};
use crate::sagas::park_agents_tests::{dispatch_apply, seed_agent_block, seed_workspace, set_always_available};
use crate::server::app_api::agent_attach::{desired_of, set_desired, set_stopped_by_agentmux, start_agent, DESIRED_STOPPED};

const PROMPT: &str = "water the plants";

struct Parked {
    state: AppState,
    owner: String,
    uid: String,
    block: String,
    /// What reached the agent.
    got: Arc<Mutex<Vec<String>>>,
}

/// An agent with no pane and no process, in an AgentMux that runs schedules.
async fn parked_agent() -> Parked {
    let mut state = crate::server::tests::test_state();
    crate::server::cron::use_test_store_for_jobs(&mut state);
    let mut owner = test_agent_def("uid-jobs-owner", "jobs-owner", "claude", "agent", 1, "");
    owner.slug = "jobs-owner".to_string();
    state.mstore.agent_def_insert(&mut owner).unwrap();
    state.mstore.attach_token_index().unwrap();
    let owner = state.mstore.agent_token_ensure("uid-jobs-owner").unwrap();
    let (url, key) = (String::new(), "test-secret-key".to_string());
    state.cron_scheduler = crate::backend::cron::CronScheduler::new(Some(state.mstore.clone()), reqwest::Client::new(), url, key, state.broker.clone());
    let ledger = RunLedger::new(state.identity_store.clone(), Some(state.mstore.clone()), state.broker.clone());
    ledger.install_jobs(state.mstore.clone());
    state.cron_scheduler.install_runs(ledger);
    let mut agent = Parked { state, owner, uid: String::new(), block: String::new(), got: Arc::new(Mutex::new(Vec::new())) };
    fresh_handler(&mut agent);
    crate::drone::host::install(&agent.state);
    crate::server::job_actions::install(&agent.state);
    set_always_available(&agent.state, true);
    another(&agent).await
}

/// One more parked agent of the same AgentMux: a test's thread has one for its drones.
async fn another(beside: &Parked) -> Parked {
    let uid = format!("asleep-{}", &uuid::Uuid::new_v4().to_string()[..8]);
    let (_ws, tabs) = seed_workspace(&beside.state, 1).await;
    let block = seed_agent_block(&beside.state, &tabs[0], &uid).await;
    dispatch_apply(&beside.state, agentmux_common::ipc::Command::ParkBlock { tab_id: tabs[0].clone(), block_id: block.clone() }).await;
    Parked { state: beside.state.clone(), owner: beside.owner.clone(), uid, block, got: beside.got.clone() }
}

/// No agent is registered, as when AgentMux has just started. What is delivered goes to [`Parked::got`].
fn fresh_handler(agent: &mut Parked) {
    agent.state.reactive_handler = Box::leak(Box::new(crate::backend::reactive::handler::ReactiveHandler::new()));
    let got = agent.got.clone();
    agent.state.reactive_handler.set_message_sender(Arc::new(move |_block, message, _inline, _from, _expires_at_ms| {
        got.lock().unwrap().push(message.to_string());
        Ok(SenderDelivery::Delivered)
    }));
}

/// Fires a schedule that sends [`PROMPT`] to `target`. Answers the job's id and the run.
async fn fire(agent: &Parked, target: &str, catch_up: &str) -> (String, JobRun) {
    let id = create(&agent.state, &agent.owner, json!({ "prompt": PROMPT, "target": target, "target_uid": "", "catch_up": catch_up })).await;
    let job = agent.state.mstore.cron_get(&id).unwrap().unwrap();
    let fired = agent.state.cron_scheduler.fire(&job, Slot::Scheduled(agentmux_common::time::now_ms())).await;
    let run = run_of(agent, fired.run_id.as_deref().expect("a run id"));
    (id, run)
}

fn run_of(agent: &Parked, run_id: &str) -> JobRun {
    agent.state.identity_store.job_run_get(run_id).unwrap().unwrap()
}

/// How a run stands, and why.
fn stands(run: &JobRun) -> (&str, &str) {
    (run.state.as_str(), run.reason.as_str())
}

fn desired(agent: &Parked) -> Option<String> {
    desired_of(&agent.state.mstore.get::<crate::backend::obj::Block>(&agent.block).unwrap().unwrap())
}

fn kept(agent: &Parked) -> usize {
    agent.state.mstore.jekt_held_for_target(&agent.uid, 10).unwrap().len()
}

fn heard(agent: &Parked) -> usize {
    agent.got.lock().unwrap().iter().filter(|m| m.contains(PROMPT)).count()
}

/// The hold's passes until the prompt arrives, and a few more.
async fn passes(agent: &Parked) {
    for _ in 0..200 {
        crate::server::jekt_held::replay_pass(&agent.state).await;
        if heard(agent) > 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    for _ in 0..3 {
        crate::server::jekt_held::replay_pass(&agent.state).await;
        agent.state.cron_scheduler.deliver_pending().await;
    }
}

// The drone host of a test build is the test thread's own, so these run on one thread.

/// AgentMux stopped the agent by itself: its schedule starts it, and it gets the message once.
#[tokio::test]
async fn a_schedule_starts_an_agent_agentmux_stopped_and_it_gets_one_message() {
    let agent = parked_agent().await;
    set_stopped_by_agentmux(&agent.state, &agent.block, "idle with no view");

    let (job_id, run) = fire(&agent, &agent.uid, "skip").await;
    assert_eq!(stands(&run), (run_state::PENDING, reason::HELD), "{run:?}");

    passes(&agent).await;
    assert_eq!(heard(&agent), 1);
    assert_eq!(desired(&agent).as_deref(), Some("running"));
    assert_eq!(kept(&agent), 0);
    let run = run_of(&agent, &run.id);
    assert!(run.state != run_state::PENDING && run.state != run_state::MISSED, "{run:?}");
    let job = agent.state.mstore.cron_get(&job_id).unwrap().unwrap();
    assert_eq!((job.fire_count, job.missed_count), (1, 0), "one fire, counted when it arrived");
    // The drone's own run says it too: it only held the message when it ended.
    use crate::backend::storage::drone_store::DroneStore;
    let drone_run = agent.state.mstore.drone_run_get(run.links["drone_run_id"].as_str().unwrap()).unwrap().unwrap();
    assert_eq!((drone_run.status.as_str(), drone_run.error.as_str()), ("done", ""), "{drone_run:?}");
    assert!(drone_run.block_states.values().all(|step| step.status != "error"), "{drone_run:?}");
}

/// An agent a person stopped stays stopped, and nothing is kept for it. The run is missed; with `catch_up` latest it waits,
/// and its message arrives once when the person starts the agent.
#[tokio::test]
async fn a_schedule_leaves_an_agent_a_person_stopped_alone_and_catch_up_applies() {
    let first = parked_agent().await;
    for (catch_up, state) in [("skip", run_state::MISSED), ("latest", run_state::PENDING)] {
        let agent = another(&first).await;
        set_desired(&agent.state, &agent.block, DESIRED_STOPPED);
        let (_, run) = fire(&agent, &agent.uid, catch_up).await;
        assert_eq!(stands(&run), (state, reason::TARGET_STOPPED), "{run:?}");
        crate::server::jekt_held::replay_pass(&agent.state).await;
        agent.state.cron_scheduler.deliver_pending().await;
        assert_eq!((desired(&agent).as_deref(), kept(&agent), heard(&agent)), (Some(DESIRED_STOPPED), 0, 0), "{catch_up}");

        start_agent(&agent.state, &agent.uid).await.unwrap();
        for _ in 0..3 {
            agent.state.cron_scheduler.deliver_pending().await;
            crate::server::jekt_held::replay_pass(&agent.state).await;
        }
        let run = run_of(&agent, &run.id);
        assert_eq!(heard(&agent), usize::from(catch_up == "latest"), "{catch_up}: {run:?} {:?}", agent.state.mstore.jekt_held_for_target(&agent.uid, 5));
    }
}

/// Whether the message for `target` came to the relay tier.
fn offered_to_the_relay(target: &str) -> bool {
    crate::server::reactive::OFFERED.lock().unwrap().iter().any(|t| t == target)
}

/// An agent defined here: its schedule's message never goes to the relay, whoever or whatever ended the agent, also when the
/// relay says that it runs on another computer. A name defined nowhere here still goes there.
#[tokio::test]
async fn a_schedules_message_for_an_agent_defined_here_is_never_given_to_the_relay() {
    let missed = (run_state::MISSED, reason::TARGET_STOPPED);

    let asleep = parked_agent().await;
    set_stopped_by_agentmux(&asleep.state, &asleep.block, "idle with no view");
    let (_, run) = fire(&asleep, &asleep.uid, "skip").await;
    assert_eq!(stands(&run), (run_state::PENDING, reason::HELD), "{run:?}");
    assert!(!offered_to_the_relay(&asleep.uid), "stopped by AgentMux");

    let ended = another(&asleep).await;
    let (_, run) = fire(&ended, &ended.uid, "skip").await;
    assert_eq!(stands(&run), missed, "{run:?}");
    assert!(!offered_to_the_relay(&ended.uid), "not running, and nobody stopped it");

    let moved = another(&asleep).await;
    set_desired(&moved.state, &moved.block, DESIRED_STOPPED);
    crate::muxbus::wan_lease::note_not_holder(&moved.uid, &json!({ "held_by": { "host": "elsewhere-test", "channel": "stable" } }));
    let (_, run) = fire(&moved, &moved.uid, "skip").await;
    assert_eq!(stands(&run), missed, "{run:?}");
    assert!(!offered_to_the_relay(&moved.uid), "stopped here, and the relay says it runs elsewhere");

    fire(&moved, "nobody-by-that-name", "skip").await;
    assert!(offered_to_the_relay("nobody-by-that-name"), "it may be an agent of another computer");
}

/// AgentMux ends after it kept the message and before the agent was up. The next one starts the agent and delivers the one
/// copy, and the schedule's later slots sent none beside it.
#[tokio::test]
async fn a_message_kept_before_a_restart_starts_its_agent_after_it_and_arrives_once() {
    let mut agent = parked_agent().await;
    set_stopped_by_agentmux(&agent.state, &agent.block, "idle with no view");
    let (job_id, run) = fire(&agent, &agent.uid, "latest").await;
    assert_eq!(kept(&agent), 1, "{run:?}");

    // What the next AgentMux finds on disk: the message, and an agent still recorded as stopped.
    for _ in 0..100 {
        if desired(&agent).as_deref() == Some("running") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    crate::backend::blockcontroller::delete_controller(&agent.block);
    fresh_handler(&mut agent);
    set_stopped_by_agentmux(&agent.state, &agent.block, "idle with no view");
    let job = agent.state.mstore.cron_get(&job_id).unwrap().unwrap();
    for minutes in 1..3 {
        agent.state.cron_scheduler.fire(&job, Slot::Scheduled(agentmux_common::time::now_ms() + minutes * 60_000)).await;
    }
    assert_eq!(kept(&agent), 1, "no copy per slot");
    assert_eq!(heard(&agent), 0);

    passes(&agent).await;
    assert_eq!(heard(&agent), 1);
    assert_eq!(kept(&agent), 0);
    let run = run_of(&agent, &run.id);
    assert!(run.state != run_state::PENDING && run.state != run_state::MISSED, "{run:?}");
}

/// A process ended with no mark that AgentMux stopped it, as the pane's Stop leaves none: the waiting message starts nothing.
#[tokio::test]
async fn a_waiting_message_starts_no_agent_agentmux_did_not_stop() {
    let mut agent = parked_agent().await;
    set_stopped_by_agentmux(&agent.state, &agent.block, "idle with no view");
    fire(&agent, &agent.uid, "skip").await;
    for _ in 0..100 {
        if desired(&agent).as_deref() == Some("running") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    crate::backend::blockcontroller::delete_controller(&agent.block);
    fresh_handler(&mut agent);

    for _ in 0..3 {
        crate::server::jekt_held::replay_pass(&agent.state).await;
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(crate::backend::blockcontroller::get_controller(&agent.block).is_none(), "started again");
    assert_eq!((heard(&agent), kept(&agent)), (0, 1));
}

/// The start waits for its place among the starts of the last minute; a person stops the agent meanwhile. It stays stopped,
/// nothing is kept for it, and the run is missed.
#[tokio::test]
async fn a_start_that_waited_leaves_an_agent_stopped_meanwhile_alone() {
    let agent = parked_agent().await;
    let limit = |starts: u64| {
        let settings = json!({ "agents:start_per_minute": starts, "agents:always_available": true });
        agent.state.config_watcher.update_settings(serde_json::from_value(settings).unwrap());
    };
    limit(1);
    set_stopped_by_agentmux(&agent.state, &agent.block, "idle with no view");
    // Every schedule starts under one name. Its one place of this minute is taken, and frees in a few seconds.
    crate::server::start_rate::forget_starts("drone");
    crate::server::start_rate::record_start_at("drone", agentmux_common::time::now_ms_u64().saturating_sub(57_000));

    let (job_id, run) = fire(&agent, &agent.uid, "skip").await;
    assert_eq!(stands(&run), (run_state::PENDING, reason::HELD), "{run:?}");
    assert_eq!(desired(&agent).as_deref(), Some(DESIRED_STOPPED), "the start waits");
    set_desired(&agent.state, &agent.block, DESIRED_STOPPED);
    // Whatever else started meanwhile, the place is free when this start looks again.
    limit(0);

    tokio::time::sleep(Duration::from_secs(8)).await;
    passes(&agent).await;
    assert_eq!((desired(&agent).as_deref(), heard(&agent), kept(&agent)), (Some(DESIRED_STOPPED), 0, 0));
    assert_eq!(stands(&run_of(&agent, &run.id)), (run_state::MISSED, reason::TARGET_STOPPED));
    assert_eq!(agent.state.mstore.cron_get(&job_id).unwrap().unwrap().missed_count, 1, "the schedule counts the miss");
}
