// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Tests of the one rule of `jekt_start::waits_for_a_start`: which messages start an agent with no process, on every path.

use std::sync::Arc;

use super::*;
use crate::backend::blockcontroller::{self, persistent::PersistentSubprocessController};
use crate::backend::reactive::held_request::request_from_held;
use crate::backend::reactive::types::InjectionRequest;
use crate::sagas::park_agents_tests::{dispatch_apply, seed_agent_block, seed_workspace};
use crate::server::app_api::agent_attach::{set_desired, DESIRED_STOPPED};
use crate::server::tests::test_state;
use crate::server::ReactiveAuthVia::FullAuthKey;

/// `agent`, registered for delivery, on a persistent harness with no process: how an open pane is left by a stop or a crash.
pub(crate) async fn registered_without_process(state: &AppState, agent: &str, stopped: bool) -> (String, String) {
    let (_ws, tabs) = seed_workspace(state, 1).await;
    let block = seed_agent_block(state, &tabs[0], agent).await;
    let controller = PersistentSubprocessController::new("tab".into(), block.clone(), None, None, None, None);
    blockcontroller::register_controller(&block, Arc::new(controller));
    state.reactive_handler.register_agent_full(agent, &block, None, 0, Some(agent), Some(agent), "registration.start").unwrap();
    if stopped {
        set_desired(state, &block, DESIRED_STOPPED);
    }
    (tabs[0].clone(), block)
}

fn message(to: &str, id: &str, reply: Option<&str>, priority: Option<&str>) -> InjectionRequest {
    InjectionRequest {
        target_agent: to.to_string(),
        source_agent: Some("sender".to_string()),
        request_id: Some(id.to_string()),
        message: format!("text {id}"),
        reply: reply.map(str::to_string),
        priority: priority.map(str::to_string),
        delivery_tier: Some("host".to_string()),
        ..Default::default()
    }
}

async fn send(state: &AppState, req: InjectionRequest) -> serde_json::Value {
    crate::server::reactive::deliver(state, FullAuthKey, "", req).await
}

/// Keeps `req` as a held row for `uid`, sent `age_ms` ago.
fn keep(state: &AppState, uid: &str, req: &InjectionRequest, age_ms: i64, reason: &str) {
    let now = agentmux_common::time::now_ms();
    let id = req.request_id.clone().unwrap();
    let mut row = crate::server::jekt_hold::held_row(req, id, now - age_ms);
    row.target_uid = uid.to_string();
    row.hold_reason = reason.to_string();
    state.mstore.jekt_held_insert(&row).unwrap();
}

/// The ids one replay pass tried to deliver.
async fn replayed(state: &AppState) -> Vec<String> {
    crate::server::jekt_held::replay_pass(state).await.into_iter().map(|(id, _)| id).collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_message_but_a_leads_urgent_one_is_delivered_to_an_agent_the_person_stopped() {
    let state = test_state();
    registered_without_process(&state, "ag-w-stopped", true).await;
    for (id, reply, priority) in [("w-status", Some("none"), None), ("w-work", None, None), ("w-urgent", None, Some("urgent"))] {
        let answer = send(&state, message("ag-w-stopped", id, reply, priority)).await;
        assert_eq!(answer["held"], true, "{id}: {answer}");
        assert_eq!(answer["held_reason"], "not_running", "{id}: {answer}");
        assert!(answer["error"].as_str().unwrap().contains("stopped on purpose"), "{id}: {answer}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_status_does_not_start_an_agent_with_no_process_and_work_still_does() {
    let state = test_state();
    registered_without_process(&state, "ag-w-down", false).await;
    let status = send(&state, message("ag-w-down", "d-status", Some("none"), None)).await;
    assert_eq!((&status["held"], &status["held_reason"]), (&serde_json::json!(true), &serde_json::json!("not_running")), "{status}");
    let work = send(&state, message("ag-w-down", "d-work", None, None)).await;
    assert!(work.get("held").is_none(), "work is delivered as before: {work}");
}

/// An ACP or MSP agent whose process is gone is started by a delivery as well, so the same rule covers it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_status_does_not_start_a_session_agent_with_no_process() {
    use crate::backend::blockcontroller::{acp::AcpController, msp::MspController, Controller};
    for agent in ["ag-w-acp", "ag-w-msp"] {
        let state = test_state();
        let (_ws, tabs) = seed_workspace(&state, 1).await;
        let block = seed_agent_block(&state, &tabs[0], agent).await;
        let controller: Arc<dyn Controller> = match agent {
            "ag-w-acp" => Arc::new(AcpController::new("tab".into(), block.clone(), None, None, None, None)),
            _ => Arc::new(MspController::new(block.clone(), None, None, None, None)),
        };
        blockcontroller::register_controller(&block, controller);
        state.reactive_handler.register_agent_full(agent, &block, None, 0, Some(agent), Some(agent), "registration.start").unwrap();
        let work = message(agent, "sa-work", None, None);
        assert!(!waits_for_a_start(&state.mstore, &work, &block, agent), "{agent}: work starts it");
        let status = send(&state, message(agent, &format!("{agent}-status"), Some("none"), None)).await;
        assert_eq!(status["held_reason"], "not_running", "{agent}: {status}");
    }
}

/// What was held for a stopped agent is not replayed into it because it is still registered.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_replay_leaves_a_stopped_agents_messages_waiting() {
    let state = test_state();
    registered_without_process(&state, "ag-w-replay", true).await;
    keep(&state, "ag-w-replay", &message("ag-w-replay", "r-work", None, None), 1_000, "");
    assert!(replayed(&state).await.is_empty());
    assert_eq!(state.mstore.jekt_held_for_target("ag-w-replay", 10).unwrap().len(), 1, "kept, not dropped");
}

/// A message held for an idle session is let go at 24 hours; that is not a reason to start a stopped agent.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn at_24_hours_a_waiting_status_still_does_not_start_a_stopped_agent() {
    let state = test_state();
    registered_without_process(&state, "ag-w-day", true).await;
    let age = agentmux_common::jekt_windows::HELD_TTL_MS + 1_000;
    keep(&state, "ag-w-day", &message("ag-w-day", "h-idle", Some("none"), None), age, crate::backend::cold_hold::REASON_IDLE);
    assert!(replayed(&state).await.is_empty());
}

/// After AgentMux restarts, an agent is registered and was never started: a due digest does not start it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_due_digest_does_not_start_a_never_started_agent() {
    let state = test_state();
    registered_without_process(&state, "ag-w-digest", false).await;
    let age = 11 * 60_000;
    keep(&state, "ag-w-digest", &message("ag-w-digest", "g-status", Some("none"), None), age, crate::backend::message_digest::REASON_DIGEST);
    assert!(replayed(&state).await.is_empty());
}

/// Work starts the agent, and what waited before it goes along.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn waiting_statuses_go_with_work_that_starts_the_agent() {
    let state = test_state();
    registered_without_process(&state, "ag-w-along", false).await;
    keep(&state, "ag-w-along", &message("ag-w-along", "a-status", Some("none"), None), 2_000, "");
    keep(&state, "ag-w-along", &message("ag-w-along", "a-work", None, None), 1_000, "");
    assert_eq!(replayed(&state).await.first().map(String::as_str), Some("a-status"));
}

/// The held row keeps that no reply was wanted, so the answer is the same after srv restarted.
#[test]
fn a_held_status_is_still_a_status_after_a_restart() {
    let now = agentmux_common::time::now_ms();
    let status = message("ag-w-row", "k-status", Some("none"), None);
    let back = request_from_held(&crate::server::jekt_hold::held_row(&status, "k-status".into(), now));
    assert_eq!(back.reply.as_deref(), Some("none"));
    let work = message("ag-w-row", "k-work", None, None);
    assert_eq!(request_from_held(&crate::server::jekt_hold::held_row(&work, "k-work".into(), now)).reply, None);
}

/// `Agents start` leaves an agent that waits for its first message: what was held for it goes, and starts that turn.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_was_held_goes_to_an_agent_that_was_just_started() {
    let state = test_state();
    let (tab_id, block) = registered_without_process(&state, "ag-w-started", true).await;
    keep(&state, "ag-w-started", &message("ag-w-started", "s-status", Some("none"), None), 1_000, "");
    state.reactive_handler.unregister_block(&block);
    blockcontroller::delete_controller(&block);
    dispatch_apply(&state, agentmux_common::ipc::Command::ParkBlock { tab_id, block_id: block }).await;
    crate::server::app_api::agent_attach::start_agent(&state, "ag-w-started").await.unwrap();
    assert_eq!(replayed(&state).await, ["s-status"]);
}

/// A message of a several-step job's run.
fn from_a_job(to: &str, id: &str, reply: Option<&str>) -> InjectionRequest {
    InjectionRequest {
        source_agent: Some("drone".to_string()),
        drone_run: Some(Box::new(crate::backend::reactive::types::DroneRun {
            drone_id: "several-steps".to_string(),
            run_id: "dr-1".to_string(),
            job_run_id: id.to_string(),
            ..Default::default()
        })),
        ..message(to, id, reply, None)
    }
}

/// A job's message asks for no reply unless its step says otherwise. It is no status for all that: it still starts an agent
/// that nobody stopped and that has no process.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_job_runs_message_that_wants_no_reply_is_not_held_for_an_agent_with_no_process() {
    let state = test_state();
    registered_without_process(&state, "ag-w-job-down", false).await;
    let answer = send(&state, from_a_job("ag-w-job-down", "j-down", Some("none"))).await;
    assert!(answer.get("held").is_none(), "{answer}");
}

/// Only what may go now counts: work that is still held back is no reason for a status to start the agent ahead of it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_status_does_not_go_ahead_of_work_that_is_still_held_back() {
    let state = test_state();
    state.config_watcher.update_settings(serde_json::from_value(serde_json::json!({ "fleet:quota_mode": "tight" })).unwrap());
    registered_without_process(&state, "ag-w-notyet", false).await;
    keep(&state, "ag-w-notyet", &message("ag-w-notyet", "n-status", Some("none"), None), 2_000, "");
    keep(&state, "ag-w-notyet", &message("ag-w-notyet", "n-work", None, None), 1_000, crate::backend::cold_hold::REASON_QUOTA);
    assert!(replayed(&state).await.is_empty());
    assert_eq!(state.mstore.jekt_held_for_target("ag-w-notyet", 10).unwrap().len(), 2, "both kept");
}

/// An agent stopped here that runs on another computer misses no run: the message goes to it there.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_job_runs_message_to_an_agent_that_runs_elsewhere_is_not_a_missed_run() {
    let state = test_state();
    let (_tab, block) = registered_without_process(&state, "ag-w-away", true).await;
    state.reactive_handler.unregister_block(&block);
    let req = from_a_job("ag-w-away", "j-away", None);
    assert!(misses_a_stopped_agent(&state, &req), "stopped here and running nowhere");
    crate::muxbus::wan_lease::note_not_holder("ag-w-away", &serde_json::json!({ "held_by": { "host": "elsewhere-test", "channel": "stable" } }));
    assert!(!misses_a_stopped_agent(&state, &req));
}

/// A run of a job that messages a stopped agent leaves no copy behind, whether its pane is still registered or not: every fire would
/// otherwise arrive together when it is started.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_job_runs_message_to_a_stopped_agent_is_not_kept() {
    let state = test_state();
    let (_tab, block) = registered_without_process(&state, "ag-w-job", true).await;
    let registered = send(&state, from_a_job("ag-w-job", "j-registered", None)).await;
    state.reactive_handler.unregister_block(&block);
    let unregistered = send(&state, from_a_job("ag-w-job", "j-unregistered", None)).await;
    for answer in [registered, unregistered] {
        assert!(answer.get("held").is_none(), "{answer}");
        assert!(answer["error"].as_str().unwrap().starts_with("agent not found"), "{answer}");
    }
    assert!(state.mstore.jekt_held_for_target("ag-w-job", 10).unwrap().is_empty());
}

/// The person's own Chat post is the person's own message, which starts an agent they stopped. Only srv's chat bridge can
/// say a message is one (no request body sets `chat`), and it wakes nobody for an agent's post.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_persons_chat_post_is_not_held_for_an_agent_they_stopped() {
    let state = test_state();
    registered_without_process(&state, "ag-w-chat", true).await;
    let post = InjectionRequest {
        chat: Some(crate::backend::reactive::ChatVia { conversation: "conv-1".to_string() }),
        source_agent: Some(crate::backend::reactive::CHAT_SENDER.to_string()),
        delivery_tier: None,
        ..message("ag-w-chat", "c-post", None, None)
    };
    assert!(!waits_for_a_start(&state.mstore, &post, &state.reactive_handler.block_for_uid("ag-w-chat").unwrap(), "ag-w-chat"));
    let answer = send(&state, post).await;
    assert!(answer.get("held").is_none(), "{answer}");
}

/// A lead with an open pane and its container worker, stopped. The worker is delivered to by a handler of its own, with
/// the real turn callback and no Docker, so every start fails at once; worker notes go out through the process's handler,
/// where the lead is.
struct StoppedWorker {
    state: AppState,
    lead: String,
    lead_pane: String,
    worker: String,
    worker_pane: String,
    /// The folder of the worker's sign-in.
    _login: tempfile::TempDir,
}

async fn stopped_worker() -> StoppedWorker {
    let mut state = test_state();
    state.reactive_handler = Box::leak(Box::new(crate::backend::reactive::handler::ReactiveHandler::new()));
    crate::bootstrap::install_agent_turn_delivery(&state);
    crate::backend::worker_notes::install(
        state.broker.clone(),
        state.srv_events_tx.subscribe(),
        state.mstore.clone(),
        state.work_store.clone(),
        state.filestore.clone(),
        state.config_watcher.clone(),
    );
    crate::server::agent_wanted_running::install(state.broker.clone(), state.mstore.clone(), state.event_bus.clone());

    let tag = uuid::Uuid::new_v4().simple().to_string();
    let (lead, worker) = (format!("ag-lead-{tag}"), format!("ag-worker-{tag}"));
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    let lead_pane = seed_agent_block(&state, &tabs[0], &lead).await;
    let worker_pane = seed_agent_block(&state, &tabs[0], &worker).await;
    let mut def = state.mstore.agent_def_get(&worker).unwrap().unwrap();
    def.agent_type = "container".into();
    state.mstore.agent_def_update(&mut def).unwrap();
    state
        .mstore
        .agent_content_set(&crate::backend::storage::store::AgentContent {
            agent_id: worker.clone(),
            content_type: crate::backend::agent_seat::WORKER_OF_CONTENT.into(),
            content: serde_json::json!({ "agent": lead, "id": lead }).to_string(),
            updated_at: 1,
        })
        .unwrap();
    // Signed in, so the start gets as far as looking for Docker.
    let login = tempfile::tempdir().unwrap();
    std::fs::write(login.path().join(".credentials.json"), r#"{"claudeAiOauth":{"accessToken":"a","refreshToken":"r","expiresAt":9999999999999}}"#).unwrap();
    let account = crate::backend::storage::identities::IdentityAccount {
        id: format!("acct-{tag}"),
        name: format!("claude-{tag}"),
        provider: "claude".to_string(),
        kind: "oauth".to_string(),
        display_name: String::new(),
        secret_ref: crate::backend::storage::identities::SecretRef::OAuthConfigDir { dir: login.path().to_string_lossy().into_owned() },
        context: serde_json::json!({}),
        status: "valid".to_string(),
        created_at: 0,
        updated_at: 0,
    };
    state.identity_store.identity_upsert(&account).unwrap();
    state.identity_store.agent_identity_link(&worker, &account.id, "claude").unwrap();
    let meta = serde_json::from_value(serde_json::json!({ "agentMode": "container", "agentProvider": "claude", "cmd": "claude" })).unwrap();
    crate::server::service::update_object_meta(&state.mstore, &format!("block:{worker_pane}"), &meta).unwrap();
    let controller = Arc::new(crate::backend::blockcontroller::subprocess::SubprocessController::new(
        tabs[0].clone(),
        worker_pane.clone(),
        Some(state.broker.clone()),
        Some(state.event_bus.clone()),
        Some(state.mstore.clone()),
        Some(state.filestore.clone()),
        None,
        Arc::from("test-boot"),
    ));
    controller.set_self_ref();
    blockcontroller::register_controller(&worker_pane, controller);
    state.reactive_handler.register_agent_full(&worker, &worker_pane, None, 0, Some(&worker), Some(&worker), "registration.start").unwrap();
    crate::backend::reactive::get_global_handler()
        .register_agent_full(&lead, &lead_pane, None, 0, Some(&lead), Some(&lead), "registration.start")
        .unwrap();
    set_desired(&state, &worker_pane, DESIRED_STOPPED);
    // A lead's note that is sent arrives, whatever else in this process touched the global handler.
    crate::backend::worker_notes::let_notes_reach(&lead_pane);
    StoppedWorker { state, lead, lead_pane, worker, worker_pane, _login: login }
}

/// How many `[AgentMux]` notes went to `pane`.
fn notes_to(pane: &str) -> usize {
    let audit = crate::backend::reactive::get_global_handler().get_audit_log(usize::MAX);
    audit.iter().filter(|e| e.block_id == pane && e.outcome.as_deref() == Some("system_note")).count()
}

async fn urgent_from_its_lead(w: &StoppedWorker, id: &str) -> serde_json::Value {
    let req = InjectionRequest { source_agent: Some(w.lead.clone()), ..message(&w.worker, id, None, Some("urgent")) };
    crate::server::reactive::deliver(&w.state, FullAuthKey, &w.lead, req).await
}

/// A lead's urgent message starts a worker that was stopped, and the start fails at once: no turn ever begins, and the lead
/// who just asked for work hears of it, once, every time.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_leads_urgent_message_to_a_stopped_worker_that_cannot_start_notes_the_lead_once() {
    for round in 0..50 {
        let w = stopped_worker().await;
        let answer = urgent_from_its_lead(&w, &format!("ask-{round}")).await;
        let until = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while notes_to(&w.lead_pane) == 0 && std::time::Instant::now() < until {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        let block = w.state.mstore.get::<crate::backend::obj::Block>(&w.worker_pane).unwrap().unwrap();
        let failure = block.meta.get("agent:last_failure").cloned().unwrap_or_default().to_string();
        assert!(failure.contains("Docker"), "round {round}: the start failed for want of Docker: {failure} / {answer}");
        assert_eq!(notes_to(&w.lead_pane), 1, "round {round}: {answer}");
    }
}

/// An urgent message its lead sent before stopping the worker is no reason to try the start again: tried on every pass,
/// it failed up to twenty times over, and each failure was a note.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_urgent_message_sent_before_the_stop_is_not_tried_again_after_it() {
    let w = stopped_worker().await;
    let req = InjectionRequest { source_agent: Some(w.lead.clone()), ..message(&w.worker, "old-ask", None, Some("urgent")) };
    let row = InjectionRequest { audit_source_uid: w.lead.clone(), ..req };
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    keep(&w.state, &w.worker, &row, 60_000, "");
    for _ in 0..3 {
        assert!(replayed(&w.state).await.is_empty());
    }
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert_eq!(notes_to(&w.lead_pane), 0);
    assert_eq!(w.state.mstore.jekt_held_for_target(&w.worker, 10).unwrap().len(), 1, "kept for when it is started");

    // One sent after the stop is a new ask: it is tried, and the older one goes ahead of it.
    let again = InjectionRequest { request_id: Some("new-ask".to_string()), ..row };
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    keep(&w.state, &w.worker, &again, 0, "");
    assert_eq!(replayed(&w.state).await.first().map(String::as_str), Some("old-ask"));
}

/// Its lead's urgent message, held for the worker after the stop: what the replay keeps trying.
async fn held_ask(w: &StoppedWorker, id: &str) {
    let req = InjectionRequest { source_agent: Some(w.lead.clone()), audit_source_uid: w.lead.clone(), ..message(&w.worker, id, None, Some("urgent")) };
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    keep(&w.state, &w.worker, &req, 0, "");
}

/// One replay pass, with whatever was last said about the worker still recent.
async fn try_now(w: &StoppedWorker) {
    replayed(&w.state).await;
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
}

/// One replay pass, five minutes on: past the wait after a failed try and a minute past the last note about the worker,
/// so that only what is held back on purpose is missing.
async fn try_again(w: &StoppedWorker) {
    crate::backend::reactive::start_wait::end_for_agent(&w.worker);
    crate::backend::worker_notes::forget_note_gap(&w.worker);
    try_now(w).await;
}

/// The worker's process exits and the lead is told: the next note about it, within the minute, is held back.
async fn worker_exited(w: &StoppedWorker) {
    let data = serde_json::json!({ "block_id": w.worker_pane, "turn_id": 1, "end": "exited", "ended_at_ms": agentmux_common::time::now_ms_u64() });
    w.state.broker.publish(crate::backend::mps::MuxEvent {
        event: crate::backend::mps::EVENT_AGENT_TURN.to_string(),
        scopes: vec![format!("block:{}", w.worker_pane)],
        sender: String::new(),
        persist: 0,
        data: Some(data),
    });
    // An exit waits a moment for a failure that would speak for it.
    let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while notes_to(&w.lead_pane) == 0 && std::time::Instant::now() < until {
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(notes_to(&w.lead_pane), 1, "the exit");
}

/// The worker can start from here on: on this computer, a program that reads its message and stays a moment.
#[cfg(unix)]
fn let_it_start(w: &StoppedWorker) -> tempfile::TempDir {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let cli = dir.path().join("cli");
    std::fs::write(&cli, "#!/bin/sh\ncat >/dev/null\nsleep 5\n").unwrap();
    std::fs::set_permissions(&cli, std::fs::Permissions::from_mode(0o755)).unwrap();
    let meta = serde_json::from_value(serde_json::json!({ "agentMode": "host", "cmd": cli.to_string_lossy() })).unwrap();
    crate::server::service::update_object_meta(&w.state.mstore, &format!("block:{}", w.worker_pane), &meta).unwrap();
    dir
}

fn still_held(w: &StoppedWorker) -> usize {
    w.state.mstore.jekt_held_for_target(&w.worker, 10).unwrap().len()
}

/// A held ask is tried up to twenty times. Its lead hears of the failure once, and once more when it is given up.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_held_ask_that_keeps_failing_notes_the_lead_once_and_once_more_when_given_up() {
    let w = stopped_worker().await;
    held_ask(&w, "never-starts").await;
    try_again(&w).await;
    assert_eq!(notes_to(&w.lead_pane), 1, "the first failed try");
    for _ in 1..19 {
        try_again(&w).await;
    }
    assert_eq!(notes_to(&w.lead_pane), 1, "the tries after it say nothing");
    assert_eq!(still_held(&w), 1);
    try_again(&w).await;
    assert_eq!(still_held(&w), 0, "given up after its tries");
    assert_eq!(notes_to(&w.lead_pane), 2, "and the lead is told so");
}

/// A held ask that gets through after failed tries: its lead, told of the failure, hears that it arrived.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_held_ask_that_gets_through_after_failed_tries_notes_the_lead_once_more() {
    let w = stopped_worker().await;
    held_ask(&w, "starts-later").await;
    for _ in 0..3 {
        try_again(&w).await;
    }
    assert_eq!(notes_to(&w.lead_pane), 1);
    let _cli = let_it_start(&w);
    try_again(&w).await;
    assert_eq!(still_held(&w), 0, "delivered");
    assert_eq!(notes_to(&w.lead_pane), 2);
    try_again(&w).await;
    assert_eq!(notes_to(&w.lead_pane), 2, "said once");
}

/// The first failed try comes while a note about the worker is still recent, so its own note is held back: the lead
/// has not been told yet, and a later try tells them, once.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failure_held_back_by_the_gap_is_told_on_a_later_try() {
    let w = stopped_worker().await;
    worker_exited(&w).await;
    held_ask(&w, "told-later").await;
    try_now(&w).await;
    assert_eq!(notes_to(&w.lead_pane), 1, "within the minute: only the exit");
    try_again(&w).await;
    assert_eq!(notes_to(&w.lead_pane), 2, "the next try tells the lead of the failure");
    try_again(&w).await;
    try_again(&w).await;
    assert_eq!(notes_to(&w.lead_pane), 2, "once");
}

/// A note that could not be delivered told nobody: a later try tells the lead, once.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failure_note_that_could_not_be_delivered_is_told_on_a_later_try() {
    let w = stopped_worker().await;
    crate::backend::reactive::get_global_handler().unregister_block(&w.lead_pane);
    held_ask(&w, "unheard").await;
    try_again(&w).await;
    assert_eq!(notes_to(&w.lead_pane), 0, "nothing could reach the lead");
    crate::backend::reactive::get_global_handler()
        .register_agent_full(&w.lead, &w.lead_pane, None, 0, Some(&w.lead), Some(&w.lead), "registration.start")
        .unwrap();
    try_again(&w).await;
    assert_eq!(notes_to(&w.lead_pane), 1, "the next try tells the lead of the failure");
    try_again(&w).await;
    assert_eq!(notes_to(&w.lead_pane), 1, "once");
}

/// Makes the lead's pane one nothing can be delivered to, then has a try fail: its note reaches nobody.
async fn a_failed_try_nobody_hears_of(w: &StoppedWorker) {
    crate::backend::reactive::get_global_handler().unregister_block(&w.lead_pane);
    try_again(w).await;
    assert_eq!(notes_to(&w.lead_pane), 0, "nothing could reach the lead");
    crate::backend::reactive::get_global_handler()
        .register_agent_full(&w.lead, &w.lead_pane, None, 0, Some(&w.lead), Some(&w.lead), "registration.start")
        .unwrap();
}

/// No note about the failed try arrived and no other try came: the lead still hears that the message was dropped.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_held_ask_that_expires_after_an_undelivered_failure_note_says_it_was_dropped() {
    let w = stopped_worker().await;
    held_ask_until_in_an_hour(&w, "unheard-expires").await;
    a_failed_try_nobody_hears_of(&w).await;
    sweep_after_the_deadline(&w).await;
    assert_eq!(still_held(&w), 0, "expired");
    assert_eq!(notes_to(&w.lead_pane), 1, "told it was dropped");
    try_again(&w).await;
    assert_eq!(notes_to(&w.lead_pane), 1, "once");
}

/// It got through after all, and its lead never heard of a failure: there is nothing to follow up.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_held_ask_that_gets_through_after_an_undelivered_failure_note_says_nothing() {
    let w = stopped_worker().await;
    held_ask(&w, "unheard-arrives").await;
    a_failed_try_nobody_hears_of(&w).await;
    let _cli = let_it_start(&w);
    try_again(&w).await;
    assert_eq!(still_held(&w), 0, "delivered");
    assert_eq!(notes_to(&w.lead_pane), 0);
}

/// A held ask that gets through before its lead heard of any failed try: there is nothing to follow up.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_held_ask_that_gets_through_before_its_lead_heard_of_a_failure_says_nothing_more() {
    let w = stopped_worker().await;
    worker_exited(&w).await;
    held_ask(&w, "starts-soon").await;
    try_now(&w).await;
    assert_eq!(notes_to(&w.lead_pane), 1, "within the minute: only the exit");
    let _cli = let_it_start(&w);
    try_again(&w).await;
    assert_eq!(still_held(&w), 0, "delivered");
    assert_eq!(notes_to(&w.lead_pane), 1);
}

const HOUR_MS: i64 = 3_600_000;

/// [`held_ask`], with a deadline from its sender an hour from now: no try in a test is late for it, however loaded the machine.
async fn held_ask_until_in_an_hour(w: &StoppedWorker, id: &str) {
    let expires_at_ms = Some(agentmux_common::time::now_ms() + HOUR_MS);
    let req = InjectionRequest { source_agent: Some(w.lead.clone()), audit_source_uid: w.lead.clone(), expires_at_ms, ..message(&w.worker, id, None, Some("urgent")) };
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    keep(&w.state, &w.worker, &req, 0, "");
}

/// The expiry sweep as it runs after the deadline of a [`held_ask_until_in_an_hour`], a minute after the last note.
async fn sweep_after_the_deadline(w: &StoppedWorker) {
    crate::backend::worker_notes::forget_note_gap(&w.worker);
    crate::server::jekt_held::drop_expired(&w.state, agentmux_common::time::now_ms() + 2 * HOUR_MS).await;
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
}

/// A held ask whose deadline passes after a failed try: its lead, told of the failure, hears that it was dropped.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_held_ask_that_expires_after_a_failed_try_notes_the_lead_once_more() {
    let w = stopped_worker().await;
    held_ask_until_in_an_hour(&w, "expires").await;
    try_again(&w).await;
    assert_eq!(notes_to(&w.lead_pane), 1, "the failed try");
    sweep_after_the_deadline(&w).await;
    assert_eq!(still_held(&w), 0, "expired");
    assert_eq!(notes_to(&w.lead_pane), 2, "and the lead is told it was dropped");
    try_again(&w).await;
    assert_eq!(notes_to(&w.lead_pane), 2, "said once");
}

/// The same when the deadline passes between a pass's sweep and the try itself.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_held_ask_found_expired_at_its_try_notes_the_lead_once_more() {
    let w = stopped_worker().await;
    held_ask(&w, "late").await;
    try_again(&w).await;
    assert_eq!(notes_to(&w.lead_pane), 1, "the failed try");
    let mut row = w.state.mstore.jekt_held_for_target(&w.worker, 10).unwrap().remove(0);
    row.sender_expires_at_ms = Some(agentmux_common::time::now_ms() - 1);
    assert_eq!(crate::server::jekt_held::replay_in_order(&w.state, row).await, crate::server::jekt_held::ReplayOutcome::Expired);
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert_eq!(still_held(&w), 0, "dropped");
    assert_eq!(notes_to(&w.lead_pane), 2, "and the lead is told so");
}

/// A refusal no retry changes drops the message: a lead told of a failed try hears that too.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_held_ask_refused_for_good_after_a_failed_try_notes_the_lead_once_more() {
    let w = stopped_worker().await;
    held_ask(&w, "refused").await;
    try_again(&w).await;
    assert_eq!(notes_to(&w.lead_pane), 1, "the failed try");
    let refusal = crate::backend::model_gateway::launch::CODEX_CONTAINER_ROUTE;
    w.state.reactive_handler.set_message_sender(Arc::new(move |_, _, _, _, _| Err(refusal.to_string())));
    try_again(&w).await;
    assert_eq!(still_held(&w), 0, "refused and dropped");
    assert_eq!(notes_to(&w.lead_pane), 2, "and the lead is told so");
}

/// Refused for good on its very first try, which also publishes the failure as a refused start does: the lead hears of
/// the failure and that the message was dropped, and no id is left behind.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_held_ask_refused_for_good_on_its_first_try_notes_the_lead_that_it_was_dropped() {
    let w = stopped_worker().await;
    held_ask(&w, "refused-at-once").await;
    let refusal = crate::backend::model_gateway::launch::CODEX_CONTAINER_ROUTE;
    let (broker, pane) = (w.state.broker.clone(), w.worker_pane.clone());
    w.state.reactive_handler.set_message_sender(Arc::new(move |_, _, _, _, _| {
        // As a turn's start does before anything can refuse it, so the stopped worker's failure is news.
        crate::backend::worker_failure_note::note_turn_asked(&pane);
        let failure = crate::agents::failure::classify(None, None, refusal, None);
        broker.publish_event::<crate::backend::mps_events::AgentFailed>(&failure, vec![format!("block:{pane}")], 1);
        Err(refusal.to_string())
    }));
    try_again(&w).await;
    assert_eq!(still_held(&w), 0, "refused and dropped");
    assert_eq!(notes_to(&w.lead_pane), 2, "the failure, and that the message was dropped");
    assert_eq!(crate::backend::worker_failure_note::take_failed_note("refused-at-once"), None, "no id left behind");
}

/// The same with a refusal that publishes no failure: the one note says the message was dropped.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_held_ask_refused_for_good_with_no_failure_published_still_notes_the_lead() {
    let w = stopped_worker().await;
    held_ask(&w, "refused-quietly").await;
    let refusal = crate::backend::model_gateway::launch::CODEX_CONTAINER_ROUTE;
    w.state.reactive_handler.set_message_sender(Arc::new(move |_, _, _, _, _| Err(refusal.to_string())));
    try_again(&w).await;
    assert_eq!(still_held(&w), 0, "refused and dropped");
    assert_eq!(notes_to(&w.lead_pane), 1);
}

/// The held row `id` of the worker, as the replay reads it.
fn held_row(w: &StoppedWorker, id: &str) -> crate::backend::storage::jekt_held::HeldJekt {
    w.state.mstore.jekt_held_for_target(&w.worker, 10).unwrap().into_iter().find(|r| r.request_id == id).unwrap()
}

/// A try the sign-in or model route gate refuses is not counted, but its lead heard of it: they hear that the message
/// arrived after all.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_held_ask_that_gets_through_after_a_try_the_gate_refused_notes_the_lead_once_more() {
    let w = stopped_worker().await;
    held_ask(&w, "gated").await;
    let refusal = crate::identity::resolver::MODEL_ROUTE_UNUSABLE_MARK;
    let (broker, pane) = (w.state.broker.clone(), w.worker_pane.clone());
    w.state.reactive_handler.set_message_sender(Arc::new(move |_, _, _, _, _| {
        crate::backend::worker_failure_note::note_turn_asked(&pane);
        let failure = crate::agents::failure::classify(None, None, refusal, None);
        broker.publish_event::<crate::backend::mps_events::AgentFailed>(&failure, vec![format!("block:{pane}")], 1);
        Err(refusal.to_string())
    }));
    try_again(&w).await;
    assert_eq!(notes_to(&w.lead_pane), 1, "the failed try");
    assert_eq!(held_row(&w, "gated").attempts, 0, "the gate's refusal is not counted");
    w.state.reactive_handler.set_message_sender(Arc::new(|_, _, _, _, _| Ok(crate::backend::reactive::types::SenderDelivery::Delivered)));
    crate::server::jekt_held::replay_one(&w.state, held_row(&w, "gated")).await;
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert_eq!(still_held(&w), 0, "delivered");
    assert_eq!(notes_to(&w.lead_pane), 2, "and the lead hears that it arrived");
}

/// What AgentMux forgets when it restarts, and reads back from the held rows.
fn restart(w: &StoppedWorker, id: &str) {
    crate::backend::worker_failure_note::take_failed_note(id);
    crate::server::jekt_held::restore_failed_notes(&w.state);
}

/// AgentMux restarts after a lead was told of a failed try: they are not told of it again, and hear how it ended.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_lead_told_of_a_failed_try_before_a_restart_hears_the_end_and_no_second_failure() {
    let w = stopped_worker().await;
    held_ask_until_in_an_hour(&w, "across-restart").await;
    try_again(&w).await;
    assert_eq!(notes_to(&w.lead_pane), 1, "the failed try");
    restart(&w, "across-restart");
    try_again(&w).await;
    assert_eq!(notes_to(&w.lead_pane), 1, "not told again");
    restart(&w, "across-restart");
    sweep_after_the_deadline(&w).await;
    assert_eq!(notes_to(&w.lead_pane), 2, "told it was dropped");
}

/// The worker's pane was closed meanwhile: its lead still hears how the message ended.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_held_ask_that_expires_after_the_workers_pane_closed_still_notes_the_lead() {
    let w = stopped_worker().await;
    held_ask_until_in_an_hour(&w, "pane-closed").await;
    try_again(&w).await;
    assert_eq!(notes_to(&w.lead_pane), 1, "the failed try");
    w.state.reactive_handler.unregister_block(&w.worker_pane);
    sweep_after_the_deadline(&w).await;
    assert_eq!(still_held(&w), 0, "expired");
    assert_eq!(notes_to(&w.lead_pane), 2, "told it was dropped");
}

/// The worker read the message in its inbox: a lead told of a failed try hears that it got there.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_held_ask_read_in_the_inbox_after_a_failed_try_notes_the_lead_once_more() {
    let w = stopped_worker().await;
    held_ask(&w, "read-there").await;
    try_again(&w).await;
    assert_eq!(notes_to(&w.lead_pane), 1, "the failed try");
    let marked = crate::server::jekt_inbox::mark_read(&w.state, &w.worker, vec!["read-there".to_string()]).await;
    assert_eq!(marked, Ok(1));
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert_eq!(notes_to(&w.lead_pane), 2, "and the lead hears that it arrived");
}

/// A digest refused at once says nothing of its messages either.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_held_digest_refused_for_good_on_its_first_try_says_nothing_of_it() {
    let w = stopped_worker().await;
    let req = InjectionRequest { source_agent: Some(w.lead.clone()), audit_source_uid: w.lead.clone(), ..message(&w.worker, "refused-digest", None, Some("urgent")) };
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    keep(&w.state, &w.worker, &req, 0, crate::backend::message_digest::REASON_DIGEST);
    let refusal = crate::backend::model_gateway::launch::CODEX_CONTAINER_ROUTE;
    w.state.reactive_handler.set_message_sender(Arc::new(move |_, _, _, _, _| Err(refusal.to_string())));
    let row = w.state.mstore.jekt_held_for_target(&w.worker, 10).unwrap().remove(0);
    crate::server::jekt_held::replay_in_order(&w.state, row).await;
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert_eq!(still_held(&w), 0, "refused and dropped");
    assert_eq!(notes_to(&w.lead_pane), 0);
}

/// Dropped before its lead heard of any failed try: there is nothing to follow up.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_held_ask_that_expires_before_its_lead_heard_of_a_failure_says_nothing_more() {
    let w = stopped_worker().await;
    worker_exited(&w).await;
    held_ask_until_in_an_hour(&w, "short-lived").await;
    try_now(&w).await;
    assert_eq!(notes_to(&w.lead_pane), 1, "within the minute: only the exit");
    sweep_after_the_deadline(&w).await;
    assert_eq!(still_held(&w), 0, "expired");
    assert_eq!(notes_to(&w.lead_pane), 1);
}

/// A digest is many messages in one turn: the sweep that drops one says nothing, even after a failed try was told.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_held_digest_that_expires_after_a_failed_try_says_nothing_more() {
    let w = stopped_worker().await;
    let expires_at_ms = Some(agentmux_common::time::now_ms() + HOUR_MS);
    let req = InjectionRequest { source_agent: Some(w.lead.clone()), audit_source_uid: w.lead.clone(), expires_at_ms, ..message(&w.worker, "digest", None, Some("urgent")) };
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    keep(&w.state, &w.worker, &req, 0, crate::backend::message_digest::REASON_DIGEST);
    crate::backend::worker_notes::forget_note_gap(&w.worker);
    let row = w.state.mstore.jekt_held_for_target(&w.worker, 10).unwrap().remove(0);
    crate::server::jekt_held::replay_in_order(&w.state, row).await;
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert_eq!(notes_to(&w.lead_pane), 1, "the failed try");
    sweep_after_the_deadline(&w).await;
    assert_eq!(still_held(&w), 0, "expired");
    assert_eq!(notes_to(&w.lead_pane), 1, "and nothing more for a digest");
}

/// A start that waited goes on for a stopped agent only when its lead asked urgently after the stop.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_waiting_start_goes_on_only_for_an_urgent_message_sent_after_the_stop() {
    let w = stopped_worker().await;
    assert!(!lead_asked_since_stop(&w.state, &w.worker), "nobody asked");
    let row = InjectionRequest { source_agent: Some(w.lead.clone()), audit_source_uid: w.lead.clone(), ..message(&w.worker, "old-ask", None, Some("urgent")) };
    keep(&w.state, &w.worker, &row, 60_000, "");
    assert!(!lead_asked_since_stop(&w.state, &w.worker), "sent before the stop, which answers it");
    held_ask(&w, "new-ask").await;
    assert!(lead_asked_since_stop(&w.state, &w.worker), "asked again since");
}
