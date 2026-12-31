// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A scheduled message whose turn the agent's program refuses is kept and sent again. The whole path: the schedule's
//! fire, its Drone's Message step, the delivery into a real controller on a stand-in program, and the hold.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use super::*;
use crate::backend::blockcontroller::persistent::{PersistentSpawnConfig, PersistentSubprocessController};
use crate::backend::blockcontroller::{deliver_agent_message_from, register_controller, AgentDelivery, Controller as _, STATUS_DONE};
use crate::backend::message_origin::{MessageOrigin, RecordOrigin};
use crate::backend::reactive::types::SenderDelivery;
use crate::backend::storage::job_runs::{infra, reason, state as run_state, JobRun};

/// Stands in for Claude Code: it logs each message it reads, and refuses it until `<log>.signed-in` exists. While
/// `<log>.busy` exists it only holds what it read. The first message, which only starts it, is always answered. While
/// `<log>.dies` exists it prints nothing and ends on reading anything else; `<log>.stale` makes one resume fail.
const STUB: &str = r#"
const fs = require("fs"); const log = process.argv[2];
const sid = "s-" + log.replace(/[^A-Za-z0-9]/g, "").slice(-24);
const out = (o) => process.stdout.write(JSON.stringify(o) + "\n");
if (process.argv.includes("--resume") && fs.existsSync(log + ".stale")) {
  fs.unlinkSync(log + ".stale"); process.stderr.write("No conversation found with session ID: " + sid + "\n");
  process.exitCode = 1; return;
}
const rl = require("readline").createInterface({ input: process.stdin });
const life = (uuid, state) => out({ type: "command_lifecycle", command_uuid: uuid, state });
if (!fs.existsSync(log + ".dies")) out({ type: "system", subtype: "init", session_id: sid });
rl.on("line", (line) => {
  let m; try { m = JSON.parse(line); } catch { return; }
  if (m.type !== "user") return;
  const text = JSON.stringify(m.message.content);
  fs.appendFileSync(log, text + "\n");
  if (!text.includes("warm up") && fs.existsSync(log + ".dies")) process.exit(1);
  life(m.uuid, "queued");
  const act = () => {
    life(m.uuid, "started");
    if (text.includes("warm up") || fs.existsSync(log + ".signed-in")) {
      out({ type: "assistant", message: { content: [{ type: "text", text: "on it" }] }, session_id: sid });
      return out({ type: "result", subtype: "success", is_error: false, result: "ok", session_id: sid });
    }
    out({ type: "assistant", error: "authentication_failed", message: { model: "<synthetic>", content: [] }, session_id: sid });
    out({ type: "result", subtype: "success", is_error: true, api_error_status: 401, result: "Not logged in · Please run /login", session_id: sid });
  };
  const wait = () => (!text.includes("warm up") && fs.existsSync(log + ".busy") ? setTimeout(wait, 50) : act());
  wait();
});
rl.on("close", () => process.exit(0));
"#;

struct Agent {
    state: AppState,
    owner: String,
    uid: String,
    log: PathBuf,
    cli: Arc<PersistentSubprocessController>,
    block: String,
    _dir: tempfile::TempDir,
}

/// How often the program has read a message holding `words`.
fn heard(agent: &Agent, words: &str) -> usize {
    std::fs::read_to_string(&agent.log).unwrap_or_default().lines().filter(|line| line.contains(words)).count()
}

async fn until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// An agent on a running stand-in, reachable as a real one is. `None` (test skipped with a note) when `node` isn't on
/// PATH.
async fn signed_out_agent() -> Option<Agent> {
    let has_node = std::env::var_os("PATH").is_some_and(|path| {
        std::env::split_paths(&path).any(|dir| dir.join("node").is_file() || dir.join("node.exe").is_file())
    });
    if !has_node {
        eprintln!("cron_kept_tests: `node` not on PATH — skipping");
        return None;
    }
    let dir = tempfile::tempdir().unwrap();
    let (stub, log) = (dir.path().join("stub.js"), dir.path().join("log"));
    std::fs::write(&stub, STUB).unwrap();

    let mut state = crate::server::tests::test_state();
    state.reactive_handler = Box::leak(Box::new(crate::backend::reactive::handler::ReactiveHandler::new()));
    crate::server::cron::use_test_store_for_jobs(&mut state);
    // As the app's scheduler has it: it reads each job before a held message goes.
    let (url, key) = (String::new(), "test-secret-key".to_string());
    state.cron_scheduler = crate::backend::cron::CronScheduler::new(Some(state.mstore.clone()), reqwest::Client::new(), url, key, state.broker.clone());
    let slug = format!("signed-out-{}", &uuid::Uuid::new_v4().to_string()[..8]);
    let uid = format!("uid-{slug}");
    for (uid, slug) in [("uid-jobs-owner", "jobs-owner"), (uid.as_str(), slug.as_str())] {
        let mut def = test_agent_def(uid, slug, "claude", "agent", 1, "");
        def.slug = slug.to_string();
        state.mstore.agent_def_insert(&mut def).unwrap();
    }
    state.mstore.attach_token_index().unwrap();
    let owner = state.mstore.agent_token_ensure("uid-jobs-owner").unwrap();
    let ledger = RunLedger::new(state.identity_store.clone(), Some(state.mstore.clone()), state.broker.clone());
    ledger.install_jobs(state.mstore.clone());
    state.cron_scheduler.install_runs(ledger);
    crate::drone::host::install(&state);
    crate::server::job_actions::install(&state);
    crate::server::jekt_queued::install(&state);

    let mut block = crate::backend::obj::Block { oid: uuid::Uuid::new_v4().to_string(), ..Default::default() };
    state.mstore.insert(&mut block).unwrap();
    let cli = Arc::new(PersistentSubprocessController::new(
        "tab".to_string(),
        block.oid.clone(),
        Some(state.broker.clone()),
        None,
        Some(state.mstore.clone()),
        Some(state.filestore.clone()),
    ));
    cli.set_self_ref();
    register_controller(&block.oid, cli.clone());
    state.reactive_handler.register_agent_full(&slug, &block.oid, None, 0, None, Some(&uid), "test").unwrap();
    let config = PersistentSpawnConfig {
        cli_command: "node".to_string(),
        cli_args: vec![stub.to_string_lossy().into_owned(), log.to_string_lossy().into_owned()],
        working_dir: String::new(),
        env_vars: Default::default(),
        session_id_field: "session_id".to_string(),
        resume_flag: "--resume".to_string(),
        session_id: String::new(),
        message_id: None,
    };
    // As the app delivers: into the running program, else it starts one with the message.
    let (starter, start) = (cli.clone(), config.clone());
    state.reactive_handler.set_message_sender(Arc::new(
        move |block_id: &str, message: &str, inline: &[Value], from: &MessageOrigin, expires_at_ms: Option<i64>| {
            match deliver_agent_message_from(block_id, message, None, from.clone(), inline, expires_at_ms) {
                Ok(AgentDelivery::Structured) => Ok(SenderDelivery::Delivered),
                Ok(AgentDelivery::StructuredDeferred) => Ok(SenderDelivery::Deferred),
                Ok(AgentDelivery::Pty) => Ok(SenderDelivery::Pty),
                Err(e) if e.contains("not running") => {
                    starter.send_message_from(message.to_string(), start.clone(), None, RecordOrigin::new(from.clone()))?;
                    Ok(SenderDelivery::Delivered)
                }
                Err(e) => Err(e),
            }
        },
    ));
    cli.send_message_from("warm up".to_string(), config, None, RecordOrigin::new(MessageOrigin::user())).unwrap();
    let agent = Agent { state, owner, uid, log, cli, block: block.oid, _dir: dir };
    until("the program to be up", || heard(&agent, "warm up") == 1).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    Some(agent)
}

const PROMPT: &str = "check the build";

/// Fire a schedule that sends [`PROMPT`] to the signed-out agent, and see the program read it. Answers the job's id and
/// the run's.
async fn fired_to(agent: &Agent) -> (String, String) {
    let state = &agent.state;
    let slug = agent.uid.trim_start_matches("uid-");
    let extra = json!({ "prompt": PROMPT, "target": slug, "target_uid": agent.uid });
    let id = create(state, &agent.owner, extra).await;
    let job = state.mstore.cron_get(&id).unwrap().unwrap();
    let slot = crate::backend::cron::Slot::Scheduled(agentmux_common::time::now_ms());
    let fired = state.cron_scheduler.fire(&job, slot).await;
    assert!(state.cron_scheduler.reached_its_agent(&fired), "{fired:?}");
    let run_id = fired.run_id.clone().expect("a run id");
    let deadline = Instant::now() + Duration::from_secs(30);
    while heard(agent, PROMPT) != 1 {
        if Instant::now() >= deadline {
            // Where the message stopped.
            let run = run_of(agent, &run_id);
            let drone = run.links["drone_run_id"].as_str().and_then(|id| state.mstore.drone_run_get(id).ok().flatten());
            let held = state.mstore.jekt_held_for_target(&agent.uid, 5);
            let log = std::fs::read_to_string(&agent.log).unwrap_or_default();
            panic!("the prompt never reached the program\nfired: {fired:?}\nrun: {run:?}\ndrone: {drone:?}\nheld: {held:?}\nread: {log}");
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    (id, run_id)
}

/// [`fired_to`], and its turn refused. Answers the run's id.
async fn refused(agent: &Agent) -> String {
    let (_, run_id) = fired_to(agent).await;
    // The refused turn ends, and what follows from it is done.
    tokio::time::sleep(Duration::from_secs(2)).await;
    crate::server::jekt_queued::settle(&agent.state).await;
    run_id
}

/// The program holds what it reads until [`free`].
fn busy(agent: &Agent) {
    std::fs::write(agent.log.with_file_name("log.busy"), "").unwrap();
}

fn free(agent: &Agent) {
    std::fs::remove_file(agent.log.with_file_name("log.busy")).unwrap();
}

fn run_of(agent: &Agent, run_id: &str) -> JobRun {
    agent.state.identity_store.job_run_get(run_id).unwrap().unwrap()
}

/// Sign the agent in as the app's sign-in check does, which clears what its refused turn recorded, and let the hold
/// send what it has: the wait after a refusal is minutes, so it is ended as its time passing would end it. Until `done`.
async fn signed_in_until(agent: &Agent, what: &str, mut done: impl FnMut() -> bool) {
    let state = &agent.state;
    std::fs::write(agent.log.with_file_name("log.signed-in"), "").unwrap();
    let (mstore, events) = (Some(state.mstore.clone()), Some(state.event_bus.clone()));
    crate::backend::blockcontroller::core::persist_last_failure(&agent.block, None, &mstore, &events);
    crate::backend::reactive::start_wait::end_for_agent(&agent.uid);
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut outcomes = Vec::new();
    while !done() {
        if Instant::now() >= deadline {
            let held = state.mstore.jekt_held_for_target(&agent.uid, 5);
            let log = std::fs::read_to_string(&agent.log).unwrap_or_default();
            panic!("timed out waiting for {what}\nreplay: {outcomes:?}\nheld: {held:?}\nread: {log}");
        }
        for outcome in crate::server::jekt_held::replay_pass(state).await {
            outcomes.push(format!("{outcome:?}"));
        }
        crate::server::jekt_queued::settle(state).await;
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// Refused at sign-in before any work, the schedule's message is kept; after signing in it arrives, once, and its run
/// ends done.
// The drone host of a test build is the test thread's own.
#[tokio::test]
async fn a_scheduled_message_refused_at_sign_in_arrives_once_after_it() {
    let Some(agent) = signed_out_agent().await else { return };
    let run_id = refused(&agent).await;
    let run = run_of(&agent, &run_id);
    assert_eq!(run.ended_at_ms, None, "refused before any work, it is not over: {run:?}");

    signed_in_until(&agent, "the run to finish", || run_of(&agent, &run_id).state == run_state::FINISHED).await;
    assert_eq!(run_of(&agent, &run_id).infra, infra::OK);
    crate::server::jekt_held::replay_pass(&agent.state).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(heard(&agent, PROMPT), 2, "once refused, once answered");
    let _ = agent.cli.stop_process(true);
}

/// AgentMux ending between keeping a message and recording its run: the run waits, it is not interrupted, so no retry
/// sends a second copy.
// The drone host of a test build is the test thread's own.
#[tokio::test]
async fn a_restart_leaves_a_run_waiting_while_its_message_is_kept() {
    let Some(agent) = signed_out_agent().await else { return };
    let run_id = refused(&agent).await;
    let now = agentmux_common::time::now_ms();
    agent.state.identity_store.job_run_mark_running(&run_id, "", "", "", "", now).unwrap();

    agent.state.cron_scheduler.runs().unwrap().recover_after_restart();
    let run = run_of(&agent, &run_id);
    assert_eq!((run.state.as_str(), run.reason.as_str(), run.ended_at_ms), (run_state::PENDING, reason::HELD, None));
    let _ = agent.cli.stop_process(true);
}

/// The drone deleted while its message waits: nothing is sent, and the run says why.
// The drone host of a test build is the test thread's own.
#[tokio::test]
async fn a_kept_message_of_a_deleted_drone_is_not_sent() {
    let Some(agent) = signed_out_agent().await else { return };
    let run_id = refused(&agent).await;
    let drone_run = run_of(&agent, &run_id).links["drone_run_id"].as_str().unwrap().to_string();
    let drone_id = agent.state.mstore.drone_run_get(&drone_run).unwrap().unwrap().drone_id;
    // As the app deletes it: its schedule goes with it.
    use crate::server::drone_handlers::{delete_drone, DeleteDroneReq};
    delete_drone(&agent.state, DeleteDroneReq { id: drone_id }).unwrap();

    signed_in_until(&agent, "the run to end", || run_of(&agent, &run_id).ended_at_ms.is_some()).await;
    assert_eq!(run_of(&agent, &run_id).reason, reason::DRONE_CHANGED);
    assert_eq!(heard(&agent, PROMPT), 1, "not sent again");
    let _ = agent.cli.stop_process(true);
}

/// A kept message is sent as the schedule's own drone, as its run and job name it when it goes.
// The drone host of a test build is the test thread's own.
#[tokio::test]
async fn a_kept_message_is_sent_as_its_schedules_drone() {
    let Some(agent) = signed_out_agent().await else { return };
    let run_id = refused(&agent).await;
    let mstore = &agent.state.mstore;
    let mut row = mstore.jekt_held_unread_get(&agent.uid, &run_id).unwrap().expect("kept");
    let mut kept: Value = serde_json::from_str(&row.wan_json).unwrap();
    kept["drone"]["drone_id"] = json!("made-up-drone");
    row.wan_json = kept.to_string();
    mstore.jekt_held_delete(&run_id).unwrap();
    mstore.jekt_held_insert(&row).unwrap();

    signed_in_until(&agent, "the run to finish", || run_of(&agent, &run_id).state == run_state::FINISHED).await;
    let log = std::fs::read_to_string(&agent.log).unwrap();
    assert!(log.contains("JOB=drone:") && !log.contains("made-up-drone"), "{log}");
    let _ = agent.cli.stop_process(true);
}

/// The job paused while the message waits in the program's input: the run goes on, and ends done when it is answered.
// The drone host of a test build is the test thread's own.
#[tokio::test]
async fn a_job_paused_while_its_message_is_read_still_ends_done_when_answered() {
    let Some(agent) = signed_out_agent().await else { return };
    busy(&agent);
    let (job_id, run_id) = fired_to(&agent).await;
    assert_eq!(run_of(&agent, &run_id).state, run_state::RUNNING);
    agent.state.mstore.cron_set_enabled(&job_id, false).unwrap();
    std::fs::write(agent.log.with_file_name("log.signed-in"), "").unwrap();
    free(&agent);
    signed_in_until(&agent, "the run to finish", || run_of(&agent, &run_id).state == run_state::FINISHED).await;
    assert_eq!(run_of(&agent, &run_id).infra, infra::OK);
    let _ = agent.cli.stop_process(true);
}

/// The same, refused: the run ends paused and the message is not sent again.
// The drone host of a test build is the test thread's own.
#[tokio::test]
async fn a_job_paused_while_its_message_is_read_sends_nothing_more_when_refused() {
    let Some(agent) = signed_out_agent().await else { return };
    busy(&agent);
    let (job_id, run_id) = fired_to(&agent).await;
    agent.state.mstore.cron_set_enabled(&job_id, false).unwrap();
    free(&agent);
    tokio::time::sleep(Duration::from_secs(2)).await;
    crate::server::jekt_queued::settle(&agent.state).await;

    let run = run_of(&agent, &run_id);
    assert_eq!((run.reason.as_str(), run.ended_at_ms.is_some()), (reason::PAUSED, true));
    assert!(agent.state.mstore.jekt_held_unread_get(&agent.uid, &run_id).unwrap().is_none());
    let _ = agent.cli.stop_process(true);
}

/// The agent's pane, interrupted by the job's ledger.
fn interrupts(agent: &Agent) -> Arc<std::sync::Mutex<Vec<String>>> {
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let sink = seen.clone();
    agent.state.cron_scheduler.runs().unwrap().install_interrupt(Arc::new(move |block: &str| sink.lock().unwrap().push(block.to_string())));
    seen
}

/// `cancel_other`: the run being replaced takes its queued message with it, so no turn starts with it.
// The drone host of a test build is the test thread's own.
#[tokio::test]
async fn a_run_replaced_by_the_next_takes_its_queued_message_with_it() {
    let Some(agent) = signed_out_agent().await else { return };
    let (state, interrupted) = (&agent.state, interrupts(&agent));
    let extra = json!({ "prompt": PROMPT, "target": agent.uid.trim_start_matches("uid-"), "target_uid": agent.uid });
    let mut job = state.mstore.cron_get(&create(state, &agent.owner, extra).await).unwrap().unwrap();
    job.policy.overlap = crate::backend::jobs::definition::Overlap::CancelOther;
    let runs = state.cron_scheduler.runs().unwrap();
    let admit = |slot| match runs.admit_cron(&job, "schedule", Some(slot), "scheduler") {
        crate::backend::jobs::admission::Admission::Run(id) => id,
        _ => panic!("the run did not start"),
    };
    let now = agentmux_common::time::now_ms();
    let first = admit(now - 60_000);
    assert!(runs.message_kept(&first, None));
    let (copy, ticket) = crate::backend::reactive::queued_copy::QueuedCopy::new();
    copy.queued();
    let request = crate::backend::reactive::types::InjectionRequest {
        target_agent: agent.uid.clone(),
        message: PROMPT.into(),
        source_agent: Some("someone".into()),
        delivery_tier: Some("host".into()),
        ..Default::default()
    };
    crate::server::jekt_queued::keep(state, &request, &first, &agent.uid, ticket);
    assert!(!copy.is_over());

    admit(now);
    assert!(copy.is_over(), "no turn starts with the replaced run's message");
    assert!(interrupted.lock().unwrap().is_empty(), "no turn had it");
    crate::server::jekt_queued::settle(state).await;
    assert!(state.mstore.jekt_held_unread_get(&agent.uid, &first).unwrap().is_none());
    let _ = agent.cli.stop_process(true);
}

/// A time limit reaches a turn that has the run's message and has said nothing yet.
// The drone host of a test build is the test thread's own.
#[tokio::test]
async fn a_time_limit_interrupts_the_messages_own_silent_turn() {
    let Some(agent) = signed_out_agent().await else { return };
    times_out_a_silent_turn(agent).await;
}

/// The same for an agent whose program isn't running when the job fires: the one started for it gets the message.
// The drone host of a test build is the test thread's own.
#[tokio::test]
async fn a_time_limit_interrupts_the_silent_turn_of_a_program_started_for_the_message() {
    let Some(agent) = signed_out_agent().await else { return };
    agent.cli.stop_process(true).unwrap();
    until("the program to end", || agent.cli.get_runtime_status().shellprocstatus == STATUS_DONE).await;
    times_out_a_silent_turn(agent).await;
}

async fn times_out_a_silent_turn(agent: Agent) {
    let interrupted = interrupts(&agent);
    busy(&agent);
    let (job_id, run_id) = fired_to(&agent).await;
    let state = &agent.state;
    let run = run_of(&agent, &run_id);
    assert!(run.links.get("kept").is_some(), "the message is kept: {run:?}");
    let mut job = state.mstore.cron_get(&job_id).unwrap().unwrap();
    job.policy.timeout_minutes = Some(1);
    state.mstore.cron_update_definition(&job).unwrap();
    let started = agentmux_common::time::now_ms() - 120_000;
    assert!(state.identity_store.job_run_set_kept(&run_id, started).unwrap());

    assert_eq!(state.cron_scheduler.runs().unwrap().enforce_timeouts(), 1);
    assert_eq!(*interrupted.lock().unwrap(), vec![agent.block.clone()]);
    assert_eq!(run_of(&agent, &run_id).infra, infra::TIMEOUT);
    let _ = agent.cli.stop_process(true);
}

/// A person's Stop while the program started for the message is still starting: the run says so, and nothing starts it again.
// The drone host of a test build is the test thread's own.
#[tokio::test]
async fn a_stop_during_the_start_ends_the_message_as_stopped() {
    let Some(agent) = signed_out_agent().await else { return };
    agent.cli.stop_process(true).unwrap();
    until("the program to end", || agent.cli.get_runtime_status().shellprocstatus == STATUS_DONE).await;
    busy(&agent);
    let (_, run_id) = fired_to(&agent).await;

    agent.cli.send_input(crate::backend::blockcontroller::BlockInputUnion::signal("SIGINT"), None).unwrap();
    until("the program to end", || agent.cli.get_runtime_status().shellprocstatus == STATUS_DONE).await;
    crate::server::jekt_queued::settle(&agent.state).await;
    crate::server::jekt_held::replay_pass(&agent.state).await;
    tokio::time::sleep(Duration::from_millis(500)).await;

    let run = run_of(&agent, &run_id);
    assert_eq!((run.state.as_str(), run.reason.as_str()), (run_state::MISSED, reason::STOPPED), "{run:?}");
    assert!(agent.state.mstore.jekt_held_unread_get(&agent.uid, &run_id).unwrap().is_none());
    assert_eq!(heard(&agent, PROMPT), 1, "not sent again");
}

async fn stopped_program(agent: &Agent) {
    agent.cli.stop_process(true).unwrap();
    until("the program to end", || agent.cli.get_runtime_status().shellprocstatus == STATUS_DONE).await;
}

/// A program that ends on the message each time, before beginning with it: tried the counted number of times, then the
/// run is over and the job's next slot fires.
// The drone host of a test build is the test thread's own.
#[tokio::test]
async fn a_program_that_dies_before_beginning_is_tried_a_counted_number_of_times() {
    let Some(agent) = signed_out_agent().await else { return };
    stopped_program(&agent).await;
    std::fs::write(agent.log.with_file_name("log.dies"), "").unwrap();
    let (job_id, run_id) = fired_to(&agent).await;
    let state = &agent.state;
    let deadline = Instant::now() + Duration::from_secs(240);
    while state.mstore.jekt_held_unread_get(&agent.uid, &run_id).unwrap().is_some() {
        assert!(Instant::now() < deadline, "tried {} times and still kept", heard(&agent, PROMPT));
        let (mstore, events) = (Some(state.mstore.clone()), Some(state.event_bus.clone()));
        crate::backend::blockcontroller::core::persist_last_failure(&agent.block, None, &mstore, &events);
        crate::backend::reactive::start_wait::end_for_agent(&agent.uid);
        crate::server::jekt_held::replay_pass(state).await;
        tokio::time::sleep(Duration::from_millis(100)).await;
        crate::server::jekt_queued::settle(state).await;
    }
    state.cron_scheduler.deliver_pending().await;

    assert_eq!(heard(&agent, PROMPT), 20, "the counted tries");
    let run = run_of(&agent, &run_id);
    assert_eq!(run.state, run_state::MISSED, "{run:?}");
    let job = state.mstore.cron_get(&job_id).unwrap().unwrap();
    let next = state.cron_scheduler.fire(&job, crate::backend::cron::Slot::Scheduled(agentmux_common::time::now_ms())).await;
    assert!(next.run_id.is_some(), "{next:?}");
    let _ = agent.cli.stop_process(true);
}

/// A resume that fails and is retried: the retry carries the message, and the hold doesn't send it too.
// The drone host of a test build is the test thread's own.
#[tokio::test]
async fn a_failed_resume_retried_reads_the_message_once() {
    let Some(agent) = signed_out_agent().await else { return };
    stopped_program(&agent).await;
    std::fs::write(agent.log.with_file_name("log.stale"), "").unwrap();
    std::fs::write(agent.log.with_file_name("log.signed-in"), "").unwrap();
    let (_, run_id) = fired_to(&agent).await;
    signed_in_until(&agent, "the run to finish", || run_of(&agent, &run_id).state == run_state::FINISHED).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    crate::server::jekt_held::replay_pass(&agent.state).await;

    assert!(!agent.log.with_file_name("log.stale").exists(), "the resume did fail");
    assert_eq!(heard(&agent, PROMPT), 1);
    let _ = agent.cli.stop_process(true);
}

/// Only this AgentMux's own drone message stands for a run. Any other goes as it was accepted.
// The drone host of a test build is the test thread's own.
#[tokio::test]
async fn only_a_drones_own_message_stands_for_its_run() {
    let Some(agent) = signed_out_agent().await else { return };
    let run_id = refused(&agent).await;
    let ordinary = crate::backend::reactive::types::InjectionRequest {
        target_agent: agent.uid.clone(),
        message: "mine".into(),
        source_agent: Some("someone".into()),
        delivery_tier: Some("host".into()),
        ..Default::default()
    };
    let row = crate::server::jekt_hold::held_row(&ordinary, run_id, agentmux_common::time::now_ms());
    let mut req = crate::backend::reactive::held_request::request_from_held(&row);

    assert!(crate::server::job_actions::prove_from_schedule(&agent.state, &row, &mut req));
    assert_eq!((req.source_agent.as_deref(), req.drone_run.is_none(), req.sig_verified), (Some("someone"), true, None));
    assert_eq!(crate::server::job_actions::held_send(&agent.state, &row), crate::backend::cron::HeldSend::Go);
    let _ = agent.cli.stop_process(true);
}
