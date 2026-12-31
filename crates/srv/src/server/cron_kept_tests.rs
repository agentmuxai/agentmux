// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A scheduled message whose turn the agent's program refuses is kept and sent again. The whole path: the schedule's
//! fire, its Drone's Message step, the delivery into a real controller on a stand-in program, and the hold.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use super::*;
use crate::backend::blockcontroller::persistent::{PersistentSpawnConfig, PersistentSubprocessController};
use crate::backend::blockcontroller::{deliver_agent_message_from, register_controller, AgentDelivery};
use crate::backend::message_origin::{MessageOrigin, RecordOrigin};
use crate::backend::reactive::types::SenderDelivery;
use crate::backend::storage::job_runs::{infra, state as run_state, JobRun};

/// Stands in for Claude Code: it logs each message it reads, and refuses it until `<log>.signed-in` exists. The first,
/// which only starts it, is always answered.
const STUB: &str = r#"
const fs = require("fs"); const log = process.argv[2];
const out = (o) => process.stdout.write(JSON.stringify(o) + "\n");
const rl = require("readline").createInterface({ input: process.stdin });
const life = (uuid, state) => out({ type: "command_lifecycle", command_uuid: uuid, state });
out({ type: "system", subtype: "init", session_id: "s1" });
rl.on("line", (line) => {
  let m; try { m = JSON.parse(line); } catch { return; }
  if (m.type !== "user") return;
  const text = JSON.stringify(m.message.content);
  fs.appendFileSync(log, text + "\n");
  life(m.uuid, "queued"); life(m.uuid, "started");
  if (text.includes("warm up") || fs.existsSync(log + ".signed-in")) {
    out({ type: "assistant", message: { content: [{ type: "text", text: "on it" }] }, session_id: "s1" });
    return out({ type: "result", subtype: "success", is_error: false, result: "ok", session_id: "s1" });
  }
  out({ type: "assistant", error: "authentication_failed", message: { model: "<synthetic>", content: [] }, session_id: "s1" });
  out({ type: "result", subtype: "success", is_error: true, api_error_status: 401, result: "Not logged in · Please run /login", session_id: "s1" });
});
rl.on("close", () => process.exit(0));
"#;

struct Agent {
    state: AppState,
    owner: String,
    uid: String,
    log: PathBuf,
    cli: Arc<PersistentSubprocessController>,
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
    state.reactive_handler.set_message_sender(Arc::new(
        |block_id: &str, message: &str, inline: &[Value], from: &MessageOrigin, expires_at_ms: Option<i64>| {
            match deliver_agent_message_from(block_id, message, None, from.clone(), inline, expires_at_ms) {
                Ok(AgentDelivery::Structured) => Ok(SenderDelivery::Delivered),
                Ok(AgentDelivery::StructuredDeferred) => Ok(SenderDelivery::Deferred),
                Ok(AgentDelivery::Pty) => Ok(SenderDelivery::Pty),
                Err(e) => Err(e),
            }
        },
    ));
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
    cli.send_message_from("warm up".to_string(), config, None, RecordOrigin::new(MessageOrigin::user())).unwrap();
    let agent = Agent { state, owner, uid, log, cli, _dir: dir };
    until("the program to be up", || heard(&agent, "warm up") == 1).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    Some(agent)
}

/// Refused at sign-in before any work, the schedule's message is kept; after signing in it arrives, once, and its run
/// ends done.
#[tokio::test(flavor = "multi_thread")]
async fn a_scheduled_message_refused_at_sign_in_arrives_once_after_it() {
    let Some(agent) = signed_out_agent().await else { return };
    let state = &agent.state;
    let slug = agent.uid.trim_start_matches("uid-");
    let extra = json!({ "prompt": "check the build", "target": slug, "target_uid": agent.uid });
    let id = create(state, &agent.owner, extra).await;
    let job = state.mstore.cron_get(&id).unwrap().unwrap();
    let slot = crate::backend::cron::Slot::Scheduled(agentmux_common::time::now_ms());
    let fired = state.cron_scheduler.fire(&job, slot).await;
    let run_id = fired.run_id.clone().expect("a run id");
    let run = || -> JobRun { state.identity_store.job_run_get(&run_id).unwrap().unwrap() };

    until("the prompt to reach the program", || heard(&agent, "check the build") == 1).await;
    // The refused turn ends, and what follows from it is done.
    tokio::time::sleep(Duration::from_secs(2)).await;
    crate::server::jekt_queued::settle(state).await;
    assert_eq!(run().ended_at_ms, None, "refused before any work, it is not over: {:?}", run());

    std::fs::write(agent.log.with_file_name("log.signed-in"), "").unwrap();
    // The wait after a refusal is minutes; end it as its time passing would.
    crate::backend::reactive::start_wait::end_for_agent(&agent.uid);
    let deadline = Instant::now() + Duration::from_secs(30);
    while run().state != run_state::FINISHED {
        assert!(Instant::now() < deadline, "never finished: {:?}", run());
        crate::server::jekt_held::replay_pass(state).await;
        crate::server::jekt_queued::settle(state).await;
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(run().infra, infra::OK, "{:?}", run());
    crate::server::jekt_held::replay_pass(state).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(heard(&agent, "check the build"), 2, "once refused, once answered");
    let _ = agent.cli.stop_process(true);
}
