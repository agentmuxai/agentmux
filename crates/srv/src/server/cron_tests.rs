// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! The Schedule run routes through the real router: history, Run now and
//! report, and who may call them (SPEC_JOBS_AND_TEMPLATES_2026_10_24.md §3.3,
//! §7).

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use serde_json::{json, Value};
use tower::ServiceExt;

use crate::backend::jobs::RunLedger;
use crate::backend::storage::agents::test_agent_def;
use crate::backend::storage::drone_store::DroneStore;
use crate::server::AppState;

/// A state whose cron store and run ledger are its (identity-schema) test
/// store, with two agents and their tokens: the job's creator and another.
fn state() -> (AppState, String, String) {
    state_delivering_to("b-target")
}

/// [`state`], with fires delivered to the pane `block`.
fn state_delivering_to(block: &'static str) -> (AppState, String, String) {
    let mut state = crate::server::tests::test_state();
    crate::server::cron::use_test_store_for_jobs(&mut state);
    for (uid, slug) in [("uid-jobs-owner", "jobs-owner"), ("uid-jobs-other", "jobs-other")] {
        let mut def = test_agent_def(uid, slug, "claude", "agent", 1, "");
        def.slug = slug.to_string();
        state.mstore.agent_def_insert(&mut def).unwrap();
    }
    state.mstore.attach_token_index().unwrap();
    let owner = state.mstore.agent_token_ensure("uid-jobs-owner").unwrap();
    let other = state.mstore.agent_token_ensure("uid-jobs-other").unwrap();
    let ledger = RunLedger::new(state.identity_store.clone(), Some(state.mstore.clone()), state.broker.clone());
    ledger.install_jobs(state.mstore.clone());
    state.cron_scheduler.install_runs(ledger);
    let sched = state.cron_scheduler.clone();
    sched.install_delivery(Arc::new(move |_req, _uid| Box::pin(async move { json!({"success": true, "block_id": block}) })));
    state.reactive_handler.set_message_sender(Arc::new(|_, _, _, _, _| Ok(crate::backend::reactive::types::SenderDelivery::Delivered)));
    crate::drone::host::install(&state);
    crate::server::job_actions::install(&state);
    (state, owner, other)
}

/// [`state_delivering_to`]'s agents plus `extra`, with a shared definition store so seats can be set.
fn state_with_seats(extra: &[(&str, &str)]) -> (AppState, String, String, tempfile::TempDir) {
    let mut state = crate::server::tests::test_state();
    crate::server::cron::use_test_store_for_jobs(&mut state);
    let dir = tempfile::tempdir().unwrap();
    state.mstore.set_def_registry(Arc::new(crate::registry::DefinitionStore::open(dir.path().join("definitions")).unwrap()));
    let mut agents = vec![("uid-jobs-owner", "jobs-owner"), ("uid-jobs-other", "jobs-other")];
    agents.extend_from_slice(extra);
    for (uid, slug) in agents {
        let mut def = test_agent_def(uid, slug, "claude", "agent", 1, "");
        def.slug = slug.to_string();
        state.mstore.agent_def_insert(&mut def).unwrap();
    }
    state.mstore.attach_token_index().unwrap();
    let owner = state.mstore.agent_token_ensure("uid-jobs-owner").unwrap();
    let other = state.mstore.agent_token_ensure("uid-jobs-other").unwrap();
    let ledger = RunLedger::new(state.identity_store.clone(), Some(state.mstore.clone()), state.broker.clone());
    ledger.install_jobs(state.mstore.clone());
    state.cron_scheduler.install_runs(ledger);
    let sched = state.cron_scheduler.clone();
    sched.install_delivery(Arc::new(move |_req, _uid| Box::pin(async move { json!({"success": true, "block_id": "b-target"}) })));
    state.reactive_handler.set_message_sender(Arc::new(|_, _, _, _, _| Ok(crate::backend::reactive::types::SenderDelivery::Delivered)));
    crate::drone::host::install(&state);
    crate::server::job_actions::install(&state);
    (state, owner, other, dir)
}

fn seat(state: &AppState, uid: &str, lead_uid: &str) {
    state
        .mstore
        .agent_seat_set(uid, Some(&crate::registry::AgentSeat { role: "worker".into(), lead: Some(lead_uid.into()), ..Default::default() }))
        .unwrap();
}

fn audited(slug: &str, action: &str) -> bool {
    crate::backend::reactive::handler::get_global_handler()
        .get_audit_log(usize::MAX)
        .iter()
        .any(|e| e.source_agent.as_deref() == Some(slug) && e.outcome.as_deref() == Some(action) && e.success)
}

fn mark_retired(state: &AppState, agent_id: &str, name: &str) {
    use crate::backend::storage::agent_retirements::{source, NewProposal, Proposal};
    let created = state
        .id_store
        .retirement_propose(&NewProposal {
            agent_id,
            agent_name: name,
            source: source::REQUEST,
            proposed_by: "test",
            reason: "done",
            now_ms: 0,
            retire_now: false,
        })
        .unwrap();
    let id = match created {
        Proposal::Created(r) => r.id,
        other => panic!("{other:?}"),
    };
    assert!(state.id_store.retirement_retired(&id, "test", "/tmp/archive.abf", "hash", &[], 1).unwrap());
}

async fn send(state: &AppState, method: Method, token: Option<&str>, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
    let mut req = Request::builder().method(method).uri(uri).header("X-AuthKey", "test-secret-key");
    if let Some(t) = token {
        req = req.header("X-Agent-Token", t);
    }
    let body = match body {
        Some(b) => {
            req = req.header("Content-Type", "application/json");
            Body::from(b.to_string())
        }
        None => Body::empty(),
    };
    let resp = crate::server::build_router(state.clone()).oneshot(req.body(body).unwrap()).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

/// The owner creates a job; returns its id.
async fn create(state: &AppState, owner: &str, extra: Value) -> String {
    let mut body = json!({
        "name": "jobs-routes", "expression": "0 0 1 1 *", "prompt": "hi",
        "target": "jobs-target", "target_uid": "uid-jobs-target", "created_by": "jobs-owner",
    });
    body.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    let (status, v) = send(state, Method::POST, Some(owner), "/agentmux/cron", Some(body)).await;
    assert_eq!(status, StatusCode::CREATED, "{v}");
    let id = v["job"]["id"].as_str().unwrap().to_string();
    state.cron_scheduler.cancel_job(&id);
    id
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_job_defaults_to_catch_up_skip_and_refuses_another_value() {
    let (state, owner, _) = state();
    let id = create(&state, &owner, json!({})).await;
    assert_eq!(state.mstore.cron_get(&id).unwrap().unwrap().catch_up, "skip");
    let id = create(&state, &owner, json!({"catch_up": "latest"})).await;
    assert_eq!(state.mstore.cron_get(&id).unwrap().unwrap().catch_up, "latest");
    let body = json!({"name": "n", "expression": "0 0 1 1 *", "prompt": "p", "target": "t", "catch_up": "all"});
    let (status, v) = send(&state, Method::POST, Some(&owner), "/agentmux/cron", Some(body)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{v}");
}

/// A name is shown where the message is not (a widget granted `drones:read`), so one is never made from the message.
#[tokio::test(flavor = "multi_thread")]
async fn a_schedule_without_a_name_is_refused_not_named_after_its_message() {
    let (state, owner, _) = state();
    for name in [None, Some(""), Some("  ")] {
        let mut body = json!({"expression": "0 0 1 1 *", "prompt": "write to the client", "target": "jobs-target"});
        if let Some(name) = name {
            body["name"] = json!(name);
        }
        let (status, v) = send(&state, Method::POST, Some(&owner), "/agentmux/cron", Some(body)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{name:?}: {v}");
        assert!(v.to_string().contains("name"), "it says what is missing: {v}");
    }
    assert!(state.mstore.cron_list().unwrap().is_empty());
}

/// Run now: the owner and the operator may; another agent may not. The run
/// shows in the history and in list's last run.
#[tokio::test]
async fn run_now_is_for_the_owner_or_the_operator_and_shows_in_history() {
    let (state, owner, other) = state();
    let target_uid = "uid-run-now-target";
    let mut target_def = test_agent_def(target_uid, "run-now-target", "claude", "agent", 1, "");
    target_def.slug = "run-now-target".into();
    state.mstore.agent_def_insert(&mut target_def).unwrap();
    state.reactive_handler.register_agent_full("run-now-target", "b-run-now-target", None, 0, None, Some(target_uid), "test").unwrap();
    let id = create(&state, &owner, json!({ "target": "run-now-target", "target_uid": target_uid })).await;
    let uri = format!("/agentmux/cron/{id}/run");

    let (status, v) = send(&state, Method::POST, Some(&other), &uri, Some(json!({}))).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{v}");
    assert!(state.identity_store.job_runs_for_job(&id, 10, None).unwrap().is_empty(), "nothing ran");

    let (status, v) = send(&state, Method::POST, Some(&owner), &uri, Some(json!({}))).await;
    assert_eq!((status, v["outcome"].as_str()), (StatusCode::OK, Some("delivered")), "{v}");
    // While a run is in flight, the default overlap policy (skip) refuses another. A one-step Message drone finishes
    // its row as soon as the message is delivered, so add a separate running row for this check instead of racing
    // its background drain; end the real first run explicitly before the next Run now.
    let first = v["run_id"].as_str().unwrap().to_string();
    let busy_row = crate::backend::storage::job_runs::JobRun::new(
        "busy-overlap",
        &id,
        "cron",
        "jobs-routes",
        "manual",
        "running",
        agentmux_common::time::now_ms(),
    );
    state.identity_store.job_run_insert(&busy_row).unwrap();
    let (_, busy) = send(&state, Method::POST, Some(&owner), &uri, Some(json!({}))).await;
    assert_eq!(busy["outcome"], "failed", "{busy}");
    let conn = state.identity_store.conn().lock().unwrap();
    conn.execute("DELETE FROM db_job_runs WHERE id = ?1", rusqlite::params!["busy-overlap"]).unwrap();
    conn.execute(
        "UPDATE db_job_runs SET state = 'finished', ended_at_ms = COALESCE(ended_at_ms, started_at_ms) WHERE id = ?1",
        rusqlite::params![&first],
    )
    .unwrap();
    drop(conn);
    let (status, v) = send(&state, Method::POST, None, &uri, Some(json!({}))).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "a request with no token is nobody's: {v}");
    let (status, v) = send(&state, Method::POST, Some(&owner), &uri, Some(json!({}))).await;
    assert_eq!((status, v["outcome"].as_str()), (StatusCode::OK, Some("delivered")), "the owner again: {v}");

    let (status, v) = send(&state, Method::GET, None, &format!("/agentmux/cron/{id}/runs?limit=5"), None).await;
    assert_eq!(status, StatusCode::OK, "{v}");
    let runs = v["runs"].as_array().unwrap();
    assert_eq!(runs.len(), 2);
    assert_eq!(runs[0]["triggered_by"], "uid-jobs-owner");
    assert_eq!(runs[1]["triggered_by"], "uid-jobs-owner");
    assert_eq!(runs[0]["trigger"], "manual");

    let (_, v) = send(&state, Method::GET, None, "/agentmux/cron", None).await;
    let job = v["jobs"].as_array().unwrap().iter().find(|j| j["id"] == id.as_str()).unwrap().clone();
    assert_eq!(job["last_run"]["id"], runs[0]["id"]);
    assert_eq!(job["catch_up"], "skip");
    assert!(job.get("next_fire").is_some());
    let _ = state.reactive_handler.unregister_block("b-run-now-target");
}

/// A scheduled prompt whose target agent is stopped is a missed fire with its
/// reason, not a delivered one counted at start and not a held copy per slot.
#[tokio::test]
async fn a_scheduled_prompt_to_a_stopped_agent_is_missed_and_not_held() {
    assert_missed_and_not_held(fire_a_prompt_at(None).await);
}

/// The same while the stopped agent's pane is still registered for delivery.
#[tokio::test]
async fn a_scheduled_prompt_to_a_stopped_agent_with_its_pane_open_is_missed_and_not_held() {
    assert_missed_and_not_held(fire_a_prompt_at(Some(true)).await);
}

/// An agent that only has no process is started by a scheduled prompt: it is delivered.
#[tokio::test]
async fn a_scheduled_prompt_to_an_agent_never_started_is_delivered() {
    let fired = fire_a_prompt_at(Some(false)).await;
    assert!(matches!(fired.outcome, Some(crate::backend::cron::FireOutcome::Delivered { .. })), "{:?}", fired.outcome);
    assert!(fired.held.is_empty());
}

struct FiredPrompt {
    outcome: Option<crate::backend::cron::FireOutcome>,
    job: crate::backend::storage::cron::CronJob,
    held: Vec<crate::backend::storage::jekt_held::HeldJekt>,
}

fn assert_missed_and_not_held(fired: FiredPrompt) {
    assert!(matches!(fired.outcome, Some(crate::backend::cron::FireOutcome::Missed { .. })), "{:?}", fired.outcome);
    let job = fired.job;
    assert_eq!((job.fire_count, job.missed_count, job.last_miss_reason.as_str()), (0, 1, "target_stopped"));
    assert!(fired.held.is_empty(), "a scheduled prompt is never held");
}

/// Fires one scheduled prompt at `stopped-target`. `registered` puts it on a pane registered for delivery with no process,
/// stopped on purpose or never started; `None` leaves it with no pane.
async fn fire_a_prompt_at(registered: Option<bool>) -> FiredPrompt {
    let mut state = crate::server::tests::test_state();
    crate::server::cron::use_test_store_for_jobs(&mut state);
    // The scheduler persists fires/misses to db_jobs; test_state's scheduler has no store.
    state.cron_scheduler = crate::backend::cron::CronScheduler::new(
        Some(state.mstore.clone()),
        reqwest::Client::new(),
        String::new(),
        "test-secret-key".to_string(),
        state.broker.clone(),
    );
    // A registered agent's definition comes with its pane, under the one id.
    let target_uid = if registered.is_some() { "stopped-target" } else { "uid-stopped-target" };
    let mut agents = vec![("uid-stopped-owner", "stopped-owner")];
    match registered {
        Some(stopped) => {
            crate::server::jekt_start::waits_tests::registered_without_process(&state, "stopped-target", stopped).await;
            state.reactive_handler.set_message_sender(Arc::new(|_, _, _, _, _| Ok(crate::backend::reactive::types::SenderDelivery::Delivered)));
        }
        None => agents.push((target_uid, "stopped-target")),
    }
    for (uid, slug) in agents {
        let mut def = test_agent_def(uid, slug, "claude", "agent", 1, "");
        def.slug = slug.to_string();
        state.mstore.agent_def_insert(&mut def).unwrap();
    }
    state.mstore.attach_token_index().unwrap();
    let owner = state.mstore.agent_token_ensure("uid-stopped-owner").unwrap();
    let ledger = RunLedger::new(state.identity_store.clone(), Some(state.mstore.clone()), state.broker.clone());
    ledger.install_jobs(state.mstore.clone());
    state.cron_scheduler.install_runs(ledger);
    crate::drone::host::install(&state);
    crate::server::job_actions::install(&state);
    let id = create(
        &state,
        &owner,
        json!({
            "name": "stopped prompt", "target": "stopped-target", "target_uid": target_uid,
            "created_by": "stopped-owner",
        }),
    )
    .await;
    let job = state.mstore.cron_get(&id).unwrap().unwrap();
    state.cron_scheduler.cancel_job(&id);
    let outcome = state.cron_scheduler.fire(&job, crate::backend::cron::Slot::Scheduled(1)).await.outcome;
    FiredPrompt {
        outcome,
        job: state.mstore.cron_get(&id).unwrap().unwrap(),
        held: state.mstore.jekt_held_for_target(target_uid, 10).unwrap(),
    }
}

/// A scheduled prompt whose agent can't take it at that moment (its pane is open, its controller is not there yet) is
/// held, one copy however many slots come due, and delivered once when the agent can.
#[tokio::test]
async fn a_scheduled_prompt_to_an_agent_that_is_starting_waits_and_arrives_once() {
    use crate::backend::reactive::controller_wait::{testing, NO_CONTROLLER};
    use crate::backend::storage::jekt_seen::HeldFate;
    // What delivers a message is one for the whole process, and the tests beside this one set their own.
    if crate::test_support::ran_in_own_process() {
        return;
    }
    let mut state = crate::server::tests::test_state();
    crate::server::cron::use_test_store_for_jobs(&mut state);
    state.reactive_handler = Box::leak(Box::new(crate::backend::reactive::handler::ReactiveHandler::new()));
    state.cron_scheduler = crate::backend::cron::CronScheduler::new(
        Some(state.mstore.clone()),
        reqwest::Client::new(),
        String::new(),
        "test-secret-key".to_string(),
        state.broker.clone(),
    );
    let ready = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let received = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let (has, got) = (ready.clone(), received.clone());
    state.reactive_handler.set_message_sender(Arc::new(move |block_id, message, _, _, _| {
        if !has.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(format!("{NO_CONTROLLER} {block_id}"));
        }
        got.lock().unwrap().push(message.to_string());
        Ok(crate::backend::reactive::types::SenderDelivery::Delivered)
    }));
    for (uid, slug) in [("uid-starting-owner", "starting-owner"), ("starting-target", "starting-target")] {
        let mut def = test_agent_def(uid, slug, "claude", "agent", 1, "");
        def.slug = slug.to_string();
        state.mstore.agent_def_insert(&mut def).unwrap();
    }
    state.mstore.attach_token_index().unwrap();
    let owner = state.mstore.agent_token_ensure("uid-starting-owner").unwrap();
    let mut block = crate::backend::obj::Block { oid: uuid::Uuid::new_v4().to_string(), ..Default::default() };
    state.mstore.insert(&mut block).unwrap();
    state.reactive_handler.register_agent_full("starting-target", &block.oid, None, 0, None, Some("starting-target"), "test").unwrap();
    testing::without_controller(&block.oid);
    let ledger = RunLedger::new(state.identity_store.clone(), Some(state.mstore.clone()), state.broker.clone());
    ledger.install_jobs(state.mstore.clone());
    state.cron_scheduler.install_runs(ledger.clone());
    crate::drone::host::install(&state);
    crate::server::job_actions::install(&state);
    let id = create(
        &state,
        &owner,
        json!({
            "name": "starting prompt", "target": "starting-target", "target_uid": "starting-target",
            "created_by": "starting-owner",
        }),
    )
    .await;
    let job = state.mstore.cron_get(&id).unwrap().unwrap();
    state.cron_scheduler.cancel_job(&id);

    let first = state.cron_scheduler.fire(&job, crate::backend::cron::Slot::Scheduled(1)).await;
    assert_eq!(first.outcome, Some(crate::backend::cron::FireOutcome::Held));
    let run_id = first.run_id.unwrap();
    let second = state.cron_scheduler.fire(&job, crate::backend::cron::Slot::Scheduled(2)).await;
    assert_eq!(second.outcome, None, "no second copy");
    let held = state.mstore.jekt_held_for_target("starting-target", 10).unwrap();
    assert_eq!(held.len(), 1);
    assert_eq!(state.mstore.jekt_held_fate(&run_id, agentmux_common::time::now_secs()).unwrap(), HeldFate::Waiting);

    testing::controller_arrived(&block.oid);
    ready.store(true, std::sync::atomic::Ordering::SeqCst);
    crate::server::jekt_held::replay_pass(&state).await;
    crate::server::jekt_held::replay_pass(&state).await;
    assert_eq!(received.lock().unwrap().len(), 1, "delivered once");
    let run = ledger.store().job_run_get(&run_id).unwrap().unwrap();
    assert_eq!(run.state, crate::backend::storage::job_runs::state::RUNNING);
    assert_eq!(state.mstore.cron_get(&id).unwrap().unwrap().fire_count, 1);
}

/// The prompt a scheduled one-step Message sends carries its run id (the
/// jobs ledger's closing line), while a slash command is left exactly as written.
#[tokio::test]
async fn a_scheduled_prompt_carries_its_run_line_and_a_slash_command_stays() {
    // What delivers a message is one for the whole process, and the tests beside this one set their own.
    if crate::test_support::ran_in_own_process() {
        return;
    }
    let block = "b-scheduled-line";
    let uid = "uid-scheduled-line";
    let mut state = crate::server::tests::test_state();
    crate::server::cron::use_test_store_for_jobs(&mut state);
    let mut def = test_agent_def(uid, "scheduled-line", "claude", "agent", 1, "");
    def.slug = "scheduled-line".into();
    state.mstore.agent_def_insert(&mut def).unwrap();
    let mut owner_def = test_agent_def("uid-line-owner", "line-owner", "claude", "agent", 1, "");
    owner_def.slug = "line-owner".into();
    state.mstore.agent_def_insert(&mut owner_def).unwrap();
    state.mstore.attach_token_index().unwrap();
    let owner = state.mstore.agent_token_ensure("uid-line-owner").unwrap();
    let ledger = RunLedger::new(state.identity_store.clone(), Some(state.mstore.clone()), state.broker.clone());
    ledger.install_jobs(state.mstore.clone());
    state.cron_scheduler.install_runs(ledger);
    crate::drone::host::install(&state);
    crate::server::job_actions::install(&state);
    state.reactive_handler.register_agent_full(block, block, None, 0, None, Some(uid), "test").unwrap();
    let sent: Arc<std::sync::Mutex<Vec<String>>> = Arc::default();
    let sink = sent.clone();
    state.reactive_handler.set_message_sender(Arc::new(move |block, message, _, _, _| {
        if block == "b-scheduled-line" {
            sink.lock().unwrap().push(message.to_string());
        }
        Ok(crate::backend::reactive::types::SenderDelivery::Delivered)
    }));
    let target = json!({ "target": "scheduled-line", "target_uid": uid, "created_by": "line-owner" });
    let id = create(&state, &owner, {
        let mut extra = target.clone();
        extra["prompt"] = json!("scheduled line check");
        extra
    })
    .await;
    let job = state.mstore.cron_get(&id).unwrap().unwrap();
    state.cron_scheduler.cancel_job(&id);
    let fired = state.cron_scheduler.fire(&job, crate::backend::cron::Slot::Scheduled(1)).await;
    let run_id = fired.run_id.clone().expect("a run id");
    assert!(matches!(fired.outcome, Some(crate::backend::cron::FireOutcome::Delivered { .. })), "{fired:?}");
    let prompt = sent.lock().unwrap().iter().find(|m| m.contains("scheduled line check")).cloned().unwrap_or_default();
    assert!(prompt.contains(&format!("(Scheduled run {run_id}.")), "{prompt:?}");
    sent.lock().unwrap().clear();

    let manual = create(&state, &owner, {
        let mut extra = target;
        extra["prompt"] = json!("/compact");
        extra["name"] = json!("slash prompt");
        extra
    })
    .await;
    let job = state.mstore.cron_get(&manual).unwrap().unwrap();
    state.cron_scheduler.cancel_job(&manual);
    let fired = state.cron_scheduler.fire(&job, crate::backend::cron::Slot::Scheduled(1)).await;
    assert!(matches!(fired.outcome, Some(crate::backend::cron::FireOutcome::Delivered { .. })), "{fired:?}");
    let sent = sent.lock().unwrap().clone();
    assert!(sent.iter().any(|m| m.contains("/compact")), "{sent:?}");
    assert!(sent.iter().all(|m| !m.contains("Scheduled run")), "{sent:?}");
}

/// A migrated prompt job with no creator UID still fires and delivers, as
/// it did before message jobs became one-step drones.
#[tokio::test]
async fn a_migrated_prompt_job_with_no_creator_uid_runs_as_before() {
    let block = "b-migrated-prompt";
    let uid = "uid-migrated-prompt";
    let (state, owner, _) = state_delivering_to(block);
    let mut def = test_agent_def(uid, "migrated-prompt", "claude", "agent", 1, "");
    def.slug = "migrated-prompt".into();
    state.mstore.agent_def_insert(&mut def).unwrap();
    state.mstore.attach_token_index().unwrap();
    state.reactive_handler.register_agent_full(block, block, None, 0, None, Some(uid), "test").unwrap();
    let id = create(
        &state,
        &owner,
        json!({ "name": "old prompt", "target": "migrated-prompt", "target_uid": uid }),
    )
    .await;
    let mut job = state.mstore.cron_get(&id).unwrap().unwrap();
    job.created_by = "jobs-owner".into();
    job.created_by_uid.clear();
    state.mstore.cron_update_definition(&job).unwrap();
    state.cron_scheduler.cancel_job(&id);
    let fired = state.cron_scheduler.fire(&job, crate::backend::cron::Slot::Scheduled(1)).await;
    assert!(matches!(fired.outcome, Some(crate::backend::cron::FireOutcome::Delivered { .. })), "{fired:?}");
}

/// The agent that ran a run reports its outcome; another agent can't; a
/// bad outcome is refused.
#[tokio::test]
async fn a_run_is_reported_by_the_agent_that_ran_it() {
    let (state, owner, other) = state();
    let target_uid = "uid-report-target";
    let mut def = test_agent_def(target_uid, "report-target", "claude", "agent", 1, "");
    def.slug = "report-target".into();
    state.mstore.agent_def_insert(&mut def).unwrap();
    let target = state.mstore.agent_token_ensure(target_uid).unwrap();
    state.reactive_handler.register_agent_full("report-target", "b-report-target", None, 0, None, Some(target_uid), "test").unwrap();
    let id = create(&state, &owner, json!({ "target": "report-target", "target_uid": target_uid })).await;
    let (_, v) = send(&state, Method::POST, Some(&owner), &format!("/agentmux/cron/{id}/run"), Some(json!({}))).await;
    let run_id = v["run_id"].as_str().unwrap().to_string();
    let uri = format!("/agentmux/cron/runs/{run_id}/report");

    let (status, _) = send(&state, Method::POST, Some(&other), &uri, Some(json!({"outcome": "ok"}))).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "neither the runner nor the owner");
    let (status, _) = send(&state, Method::POST, None, &uri, Some(json!({"outcome": "ok"}))).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "no token, no reporter");
    let (status, _) = send(&state, Method::POST, Some(&owner), &uri, Some(json!({"outcome": "unknown"}))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // The target agent itself.
    let body = json!({"outcome": "findings", "summary": "2 stale branches", "links": ["https://example.com/r"]});
    let (status, v) = send(&state, Method::POST, Some(&target), &uri, Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{v}");
    let run = state.identity_store.job_run_get(&run_id).unwrap().unwrap();
    assert_eq!((run.outcome.as_str(), run.summary.as_str()), ("findings", "2 stale branches"));
    assert_eq!(run.links["reported"][0], "https://example.com/r");

    let (status, _) = send(&state, Method::POST, Some(&owner), "/agentmux/cron/runs/no-such-run/report", Some(json!({"outcome": "ok"}))).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let _ = state.reactive_handler.unregister_block("b-report-target");
}

/// A job created by name records no target UID. The run's receiver is
/// resolved when it is delivered: from the pane's agent, or the agent
/// registered in that pane. That agent can report; another can't.
#[tokio::test]
async fn the_target_of_a_name_only_job_reports_its_run() {
    for via_meta in [true, false] {
        let block = if via_meta { "b-jobs-name-only-meta" } else { "b-jobs-name-only-reg" };
        let (state, owner, other) = state_delivering_to(block);
        let uid = format!("uid-{block}");
        let mut def = test_agent_def(&uid, block, "claude", "agent", 1, "");
        def.slug = block.to_string();
        state.mstore.agent_def_insert(&mut def).unwrap();
        let target = state.mstore.agent_token_ensure(&uid).unwrap();
        // The Message step delivers in-process; the pane the reactive registry names is also the block whose meta (or
        // registration) names the agent that took it.
        state.reactive_handler.register_agent_full(block, block, None, 0, None, Some(&uid), "test").unwrap();
        if via_meta {
            let mut pane = crate::backend::obj::Block { oid: block.to_string(), ..Default::default() };
            pane.meta.insert("agentId".to_string(), json!(uid));
            state.mstore.insert(&mut pane).unwrap();
        }
        let body = json!({"name": "by-name", "expression": "0 0 1 1 *", "prompt": "hi", "target": block, "created_by": "jobs-owner"});
        let (_, v) = send(&state, Method::POST, Some(&owner), "/agentmux/cron", Some(body)).await;
        let id = v["job"]["id"].as_str().unwrap().to_string();
        state.cron_scheduler.cancel_job(&id);
        assert_eq!(state.mstore.cron_get(&id).unwrap().unwrap().target_uid, "", "a job by name");

        let (_, v) = send(&state, Method::POST, Some(&owner), &format!("/agentmux/cron/{id}/run"), Some(json!({}))).await;
        let run_id = v["run_id"].as_str().unwrap().to_string();
        let mut run = state.identity_store.job_run_get(&run_id).unwrap().unwrap();
        for _ in 0..200 {
            if run.target_agent_uid == uid && run.block_id == block {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            run = state.identity_store.job_run_get(&run_id).unwrap().unwrap();
        }
        assert_eq!(
            (run.target_agent_uid.as_str(), run.block_id.as_str()),
            (uid.as_str(), block),
            "via_meta={via_meta}: {run:?}"
        );

        let uri = format!("/agentmux/cron/runs/{run_id}/report");
        let (status, _) = send(&state, Method::POST, Some(&other), &uri, Some(json!({"outcome": "ok"}))).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "via_meta={via_meta}");
        let (status, v) = send(&state, Method::POST, Some(&target), &uri, Some(json!({"outcome": "ok"}))).await;
        assert_eq!(status, StatusCode::OK, "via_meta={via_meta}: {v}");
        let _ = state.reactive_handler.unregister_block(block);
    }
}

/// Standard cron weekdays: `0` (Sunday) is accepted, the expression is
/// stored as written, and its next fire is on a Sunday (`backend::cron::expr`).
#[tokio::test(flavor = "multi_thread")]
async fn a_standard_weekday_expression_is_kept_as_written_and_fires_on_its_day() {
    use chrono::Datelike;
    let (state, owner, _) = state();
    let (status, v) = send(
        &state,
        Method::POST,
        Some(&owner),
        "/agentmux/cron",
        Some(json!({"name": "sundays", "expression": "0 6 * * 0", "prompt": "hi", "target": "jobs-target", "created_by": "jobs-owner"})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{v}");
    let id = v["job"]["id"].as_str().unwrap().to_string();
    state.cron_scheduler.cancel_job(&id);
    assert_eq!(state.mstore.cron_get(&id).unwrap().unwrap().expression, "0 6 * * 0", "stored as written");
    let next = chrono::DateTime::parse_from_rfc3339(v["job"]["next_fire"].as_str().unwrap()).unwrap();
    assert_eq!(next.weekday(), chrono::Weekday::Sun);
}

/// A job definition the operator sends to `/agentmux/jobs`.
fn definition(extra: Value) -> Value {
    let mut body = json!({
        "jobVersion": 1, "name": "docs drift",
        "trigger": { "kind": "cron", "cron": "0 6 * * 1", "tz": "America/New_York" },
        "action": { "kind": "message", "to": "uid-jobs-owner", "brief": "check the docs" },
    });
    body.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    body
}

/// A definition is created on `/agentmux/jobs`, kept with its zone, listed
/// on both routes, and its next fire is 06:00 in New York.
#[tokio::test(flavor = "multi_thread")]
async fn a_definition_is_created_with_its_time_zone_and_listed_on_both_routes() {
    use chrono::Timelike;
    let (state, owner, _) = state();
    let (status, v) = send(&state, Method::POST, Some(&owner), "/agentmux/jobs", Some(definition(json!({})))).await;
    assert_eq!(status, StatusCode::CREATED, "{v}");
    let id = v["job"]["id"].as_str().unwrap().to_string();
    state.cron_scheduler.cancel_job(&id);
    assert_eq!((v["job"]["tz"].as_str(), v["job"]["trigger_kind"].as_str()), (Some("America/New_York"), Some("cron")));
    assert_eq!(v["trigger_id"], id.as_str(), "the trigger keeps the old job id");
    assert_eq!(v["job"]["action_kind"], "drone", "a prompt is a one-step drone now");
    let drone_id = v["drone_id"].as_str().unwrap();
    let drone = state.id_store.drone_get(drone_id).unwrap().unwrap();
    assert_eq!(drone.triggers()[0].id, id);
    let msg = drone.graph.nodes.iter().find(|n| n.data["kind"] == "message").expect("its one step is a Message block");
    assert_eq!((msg.data["to"].as_str(), msg.data["body"].as_str()), (Some("uid-jobs-owner"), Some("check the docs")));
    let job = state.mstore.cron_get(&id).unwrap().unwrap();
    assert_eq!((job.target.as_str(), job.target_uid.as_str()), ("jobs-owner", "uid-jobs-owner"), "a UID names its agent");
    assert_eq!(job.created_by, "jobs-owner");
    let next = chrono::DateTime::parse_from_rfc3339(v["job"]["next_fire"].as_str().unwrap()).unwrap();
    let local = next.with_timezone(&chrono_tz::America::New_York);
    assert_eq!((local.hour(), local.minute()), (6, 0));

    for route in ["/agentmux/jobs", "/agentmux/cron"] {
        let (_, v) = send(&state, Method::GET, None, route, None).await;
        assert!(v["jobs"].as_array().unwrap().iter().any(|j| j["id"] == id.as_str()), "{route}");
    }
}

/// What the definition refuses, the route refuses, with the reason.
#[tokio::test(flavor = "multi_thread")]
async fn refused_definitions_say_why() {
    let (state, owner, _) = state();
    let cases = [
        (definition(json!({ "trigger": { "kind": "event", "source": "github" } })), "event source \"github\" is not one of app_event, file_watch, webhook_local, poll, expect"),
        (definition(json!({ "action": { "kind": "drone", "drone_id": " " } })), "action: drone needs a drone_id"),
        (definition(json!({ "policy": { "approval": "operator" } })), "policy.approval"),
        (definition(json!({ "trigger": { "kind": "cron", "cron": "*/5 * * * *" } })), "at most every 15 minutes"),
        (definition(json!({ "template": { "id": "agentmux.not-installed", "version": "1.0.0" } })), "template"),
        (definition(json!({ "policy": { "max_turns": 50 } })), "policy.max_turns is available in a later version"),
        (definition(json!({ "policy": { "retries": 4 } })), "policy.retries: at most 3"),
    ];
    for (body, why) in cases {
        let (status, v) = send(&state, Method::POST, Some(&owner), "/agentmux/jobs", Some(body)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{why}: {v}");
        assert!(v["error"].as_str().unwrap().contains(why), "{why}: {v}");
    }
    // The cron shape the Schedule tool sends: the same rules.
    let body = json!({ "name": "n", "expression": "*/5 * * * *", "prompt": "p", "target": "jobs-target" });
    let (status, v) = send(&state, Method::POST, Some(&owner), "/agentmux/cron", Some(body)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{v}");
    let body = json!({ "name": "n", "expression": "0 9 * * *", "prompt": "p", "target": "t", "template": { "id": "a.b", "version": "1" } });
    let (status, v) = send(&state, Method::POST, Some(&owner), "/agentmux/cron", Some(body)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{v}");
    assert!(v["error"].as_str().unwrap().contains("template"), "a template that isn't installed and approved makes no job: {v}");
}

/// The Schedule tool's shape takes a zone and a policy too.
#[tokio::test(flavor = "multi_thread")]
async fn the_cron_shape_takes_a_time_zone_and_a_policy() {
    let (state, owner, _) = state();
    let id = create(&state, &owner, json!({ "tz": "Europe/Berlin", "policy": { "catch_up": "latest" } })).await;
    let job = state.mstore.cron_get(&id).unwrap().unwrap();
    assert_eq!((job.tz.as_str(), job.catch_up.as_str(), job.owner_uid()), ("Europe/Berlin", "latest", "uid-jobs-owner"));
    let body = json!({ "name": "n", "expression": "0 9 * * *", "prompt": "p", "target": "t", "tz": "Nowhere/Land" });
    let (status, v) = send(&state, Method::POST, Some(&owner), "/agentmux/cron", Some(body)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(v["error"].as_str().unwrap().contains("unknown time zone"), "{v}");
}

/// Section 7: an agent's job is its own; a spawn job needs the operator; a
/// container agent does what a native one does, but for the jobs whose runs
/// start things on the host.
#[tokio::test(flavor = "multi_thread")]
async fn agents_create_their_own_message_jobs_and_containers_do_the_same_but_for_host_jobs() {
    let (state, owner, _) = state();
    let (status, v) = send(&state, Method::POST, Some(&owner), "/agentmux/jobs", Some(definition(json!({ "owner": "uid-jobs-other" })))).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{v}");
    let spawn = json!({ "action": { "kind": "spawn", "leader": "uid-jobs-other", "brief": "go" } });
    let (status, v) = send(&state, Method::POST, Some(&owner), "/agentmux/jobs", Some(definition(spawn))).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{v}");
    assert!(v["error"].as_str().unwrap().contains("itself as the leader"), "{v}");
    let spawn = json!({ "action": { "kind": "spawn", "leader": "uid-jobs-owner", "brief": "go" } });
    let (status, v) = send(&state, Method::POST, Some(&owner), "/agentmux/jobs", Some(definition(spawn))).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{v}");
    assert!(v["error"].as_str().unwrap().contains("approval"), "{v}");

    let (status, v) = send(&state, Method::POST, Some(&owner), "/agentmux/jobs", Some(definition(json!({})))).await;
    assert_eq!(status, StatusCode::CREATED, "{v}");
    let id = v["job"]["id"].as_str().unwrap().to_string();
    state.cron_scheduler.cancel_job(&id);
    let job = state.mstore.cron_get(&id).unwrap().unwrap();
    assert_eq!((job.owner_uid(), job.created_by.as_str()), ("uid-jobs-owner", "jobs-owner"));

    let mut boxed = test_agent_def("uid-jobs-boxed", "jobs-boxed", "claude", "container", 1, "");
    boxed.slug = "jobs-boxed".into();
    state.mstore.agent_def_insert(&mut boxed).unwrap();
    let boxed = state.mstore.agent_token_ensure("uid-jobs-boxed").unwrap();

    // Not the owner's job: the owner rules are the same as a native agent's.
    for (method, uri, body) in [
        (Method::PATCH, format!("/agentmux/jobs/{id}"), Some(json!({ "name": "mine now" }))),
        (Method::POST, format!("/agentmux/jobs/{id}/run"), Some(json!({}))),
        (Method::DELETE, format!("/agentmux/jobs/{id}"), None),
    ] {
        let (status, v) = send(&state, method.clone(), Some(&boxed), &uri, body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method} {uri}: {v}");
        assert!(!v["error"].as_str().unwrap().contains("container"), "a refusal about the owner says so: {v}");
    }

    // Its own message job: create, edit, pause, run now, history, delete.
    let (status, v) = send(&state, Method::POST, Some(&boxed), "/agentmux/jobs", Some(definition(json!({})))).await;
    assert_eq!(status, StatusCode::CREATED, "{v}");
    let mine = v["job"]["id"].as_str().unwrap().to_string();
    state.cron_scheduler.cancel_job(&mine);
    let job = state.mstore.cron_get(&mine).unwrap().unwrap();
    assert_eq!((job.owner_uid(), job.created_by.as_str()), ("uid-jobs-boxed", "jobs-boxed"));
    let uri = format!("/agentmux/jobs/{mine}");
    let (status, v) = send(&state, Method::PATCH, Some(&boxed), &uri, Some(json!({ "name": "renamed" }))).await;
    assert_eq!(status, StatusCode::OK, "{v}");
    state.cron_scheduler.cancel_job(&mine);
    let (status, v) = send(&state, Method::PATCH, Some(&boxed), &uri, Some(json!({ "action": "pause" }))).await;
    assert_eq!(status, StatusCode::OK, "{v}");
    let (status, v) = send(&state, Method::POST, Some(&boxed), &format!("{uri}/run"), Some(json!({}))).await;
    assert_eq!(status, StatusCode::OK, "{v}");
    let (status, _) = send(&state, Method::GET, Some(&boxed), &format!("{uri}/runs"), None).await;
    assert_eq!(status, StatusCode::OK, "history is readable");

    // A spawn or Drone job starts things on the host: refused, with the reason
    // and what to do instead.
    let spawn = json!({ "action": { "kind": "spawn", "leader": "uid-jobs-boxed", "brief": "go" } });
    let drone = json!({ "action": { "kind": "drone", "drone_id": "a-drone" } });
    for action in [spawn, drone] {
        let (status, v) = send(&state, Method::POST, Some(&boxed), "/agentmux/jobs", Some(definition(action.clone()))).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{v}");
        let why = v["error"].as_str().unwrap();
        assert!(why.contains("on the host") && why.contains("one-step prompt or task drone") && why.contains("your leader"), "{why}");
        // The same edit onto its own message job.
        let (status, v) = send(&state, Method::PATCH, Some(&boxed), &uri, Some(action)).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{v}");
        assert!(v["error"].as_str().unwrap().contains("on the host"), "{v}");
    }

    // A spawn or Drone job it owns (made by someone else) isn't run by it.
    let mut host = crate::backend::cron::test_job("jobs-host", "tick", "jobs-boxed", "uid-jobs-boxed", "uid-jobs-boxed");
    host.action_kind = "drone".into();
    state.mstore.cron_create(&host).unwrap();
    let (status, v) = send(&state, Method::POST, Some(&boxed), "/agentmux/jobs/jobs-host/run", Some(json!({}))).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{v}");
    assert!(v["error"].as_str().unwrap().contains("on the host"), "{v}");

    let (status, v) = send(&state, Method::DELETE, Some(&boxed), &uri, None).await;
    assert_eq!(status, StatusCode::OK, "{v}");
}

/// An edit lays fields over the definition. The 15-minute minimum applies
/// when the edit sets the trigger, not to a job kept as it was; the agent a
/// job messages may pause it but not rewrite it.
#[tokio::test(flavor = "multi_thread")]
async fn an_edit_changes_the_definition_and_keeps_old_jobs_editable() {
    let (state, owner, other) = state();
    let mut old = crate::backend::cron::test_job("jobs-minutely", "tick", "jobs-other", "uid-jobs-other", "uid-jobs-owner");
    old.created_at = agentmux_common::time::now_ms() / 1000;
    state.mstore.cron_create(&old).unwrap();
    let uri = "/agentmux/jobs/jobs-minutely";

    let (status, v) = send(&state, Method::PATCH, Some(&owner), uri, Some(json!({ "name": "renamed" }))).await;
    assert_eq!(status, StatusCode::OK, "a one-minute job from before can still be renamed: {v}");
    state.cron_scheduler.cancel_job("jobs-minutely");
    let job = state.mstore.cron_get("jobs-minutely").unwrap().unwrap();
    assert_eq!((job.name.as_str(), job.expression.as_str(), job.target_uid.as_str()), ("renamed", "* * * * *", "uid-jobs-other"));

    let (status, v) = send(&state, Method::PATCH, Some(&owner), uri, Some(json!({ "trigger": { "kind": "cron", "cron": "*/5 * * * *" } }))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{v}");
    let edit = json!({ "trigger": { "kind": "cron", "cron": "30 2 * * *", "tz": "America/New_York" } });
    let (status, v) = send(&state, Method::PATCH, Some(&owner), uri, Some(edit)).await;
    assert_eq!(status, StatusCode::OK, "{v}");
    state.cron_scheduler.cancel_job("jobs-minutely");
    let job = state.mstore.cron_get("jobs-minutely").unwrap().unwrap();
    assert_eq!((job.expression.as_str(), job.tz.as_str()), ("30 2 * * *", "America/New_York"));
    assert_eq!(job.fire_count, 0, "fires and misses are not part of an edit");

    let (status, _) = send(&state, Method::PATCH, Some(&other), uri, Some(json!({ "name": "mine now" }))).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "the target may not rewrite it");
    let (status, _) = send(&state, Method::PATCH, Some(&other), uri, Some(json!({ "action": "pause" }))).await;
    assert_eq!(status, StatusCode::OK, "the target may pause it");
    let (status, v) = send(&state, Method::PATCH, Some(&owner), uri, Some(json!({ "id": "other-id" }))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{v}");
}

/// The target's lead may pause, resume and delete a job its agent is aimed at, even though the job is owned by someone
/// else; every action is audited under the calling lead.
#[tokio::test(flavor = "multi_thread")]
async fn a_leader_can_pause_resume_and_delete_a_job_aimed_at_its_agent() {
    let (state, owner, _other, _dir) = state_with_seats(&[("uid-jobs-lead", "jobs-lead"), ("uid-jobs-target", "jobs-target")]);
    let lead = state.mstore.agent_token_ensure("uid-jobs-lead").unwrap();
    seat(&state, "uid-jobs-target", "uid-jobs-lead");
    let id = create(&state, &owner, json!({})).await;
    let uri = format!("/agentmux/jobs/{id}");

    let (status, v) = send(&state, Method::PATCH, Some(&lead), &uri, Some(json!({ "action": "pause" }))).await;
    assert_eq!(status, StatusCode::OK, "the target's lead may pause it: {v}");
    assert!(!state.mstore.cron_get(&id).unwrap().unwrap().enabled);
    let (status, v) = send(&state, Method::PATCH, Some(&lead), &uri, Some(json!({ "action": "resume" }))).await;
    assert_eq!(status, StatusCode::OK, "the target's lead may resume it: {v}");
    assert!(state.mstore.cron_get(&id).unwrap().unwrap().enabled);
    let (status, v) = send(&state, Method::DELETE, Some(&lead), &uri, None).await;
    assert_eq!(status, StatusCode::OK, "the target's lead may delete it: {v}");
    assert!(state.mstore.cron_get(&id).unwrap().is_none());
    for action in ["schedule.pause", "schedule.resume", "schedule.delete"] {
        assert!(audited("jobs-lead", action), "{action} was recorded under the caller");
    }
}

/// The owner's lead may pause a job owned by its agent even when it targets another agent.
#[tokio::test(flavor = "multi_thread")]
async fn a_leader_can_pause_a_job_owned_by_its_agent() {
    let (state, owner, _other, _dir) = state_with_seats(&[("uid-jobs-lead", "jobs-lead")]);
    let lead = state.mstore.agent_token_ensure("uid-jobs-lead").unwrap();
    seat(&state, "uid-jobs-owner", "uid-jobs-lead");
    let id = create(&state, &owner, json!({ "target": "jobs-other", "target_uid": "uid-jobs-other" })).await;
    let uri = format!("/agentmux/jobs/{id}");
    let (status, v) = send(&state, Method::PATCH, Some(&lead), &uri, Some(json!({ "action": "pause" }))).await;
    assert_eq!(status, StatusCode::OK, "the owner's lead may pause it: {v}");
    assert!(!state.mstore.cron_get(&id).unwrap().unwrap().enabled);
    assert!(audited("jobs-lead", "schedule.pause"), "recorded under the caller");
}

/// A job whose owner has retired can be paused, resumed and deleted by any agent, recorded under that agent.
#[tokio::test(flavor = "multi_thread")]
async fn a_retired_owners_job_is_open_to_any_agent_and_audited() {
    let (state, _owner, other, _dir) = state_with_seats(&[]);
    let mut job = crate::backend::cron::test_job("retired-owner-job", "tick", "someone-else", "uid-someone-else", "uid-jobs-owner");
    job.created_at = agentmux_common::time::now_ms() / 1000;
    state.mstore.cron_create(&job).unwrap();
    mark_retired(&state, "uid-jobs-owner", "jobs-owner");

    let uri = "/agentmux/jobs/retired-owner-job";
    let (status, v) = send(&state, Method::PATCH, Some(&other), uri, Some(json!({ "action": "pause" }))).await;
    assert_eq!(status, StatusCode::OK, "any agent may pause a retired owner's job: {v}");
    assert_eq!(state.mstore.cron_get("retired-owner-job").unwrap().unwrap().paused_reason, "");
    let (status, v) = send(&state, Method::PATCH, Some(&other), uri, Some(json!({ "action": "resume" }))).await;
    assert_eq!(status, StatusCode::OK, "any agent may resume it: {v}");
    let (status, v) = send(&state, Method::DELETE, Some(&other), uri, None).await;
    assert_eq!(status, StatusCode::OK, "any agent may delete it: {v}");
    for action in ["schedule.pause", "schedule.resume", "schedule.delete"] {
        assert!(audited("jobs-other", action), "{action} was recorded under the caller");
    }
}

/// A job whose target has retired can be changed by an agent that is not its creator, owner or target.
#[tokio::test(flavor = "multi_thread")]
async fn a_retired_targets_job_is_open_to_any_agent() {
    let (state, owner, _other, _dir) = state_with_seats(&[("uid-jobs-stranger", "jobs-stranger")]);
    let stranger = state.mstore.agent_token_ensure("uid-jobs-stranger").unwrap();
    let id = create(&state, &owner, json!({ "target": "jobs-other", "target_uid": "uid-jobs-other" })).await;
    mark_retired(&state, "uid-jobs-other", "jobs-other");
    let uri = format!("/agentmux/jobs/{id}");
    let (status, v) = send(&state, Method::PATCH, Some(&stranger), &uri, Some(json!({ "action": "pause" }))).await;
    assert_eq!(status, StatusCode::OK, "any agent may change a retired target's job: {v}");
    assert!(!state.mstore.cron_get(&id).unwrap().unwrap().enabled);
    assert!(audited("jobs-stranger", "schedule.pause"), "recorded under the caller");
}

/// A job with no recorded creator is the operator's (the UI is unattributed,
/// and so are jobs from before creators were recorded): any agent may pause
/// it, but only the operator rewrites what it sends, and not through this route.
#[tokio::test(flavor = "multi_thread")]
async fn a_job_without_a_creator_is_rewritten_only_by_the_operator() {
    let (state, owner, _other) = state();
    let mut job = crate::backend::cron::test_job("jobs-nobody", "tick", "jobs-other", "uid-jobs-other", "");
    job.created_at = agentmux_common::time::now_ms() / 1000;
    state.mstore.cron_create(&job).unwrap();
    let uri = "/agentmux/jobs/jobs-nobody";
    let (status, _) = send(&state, Method::PATCH, Some(&owner), uri, Some(json!({ "name": "mine now" }))).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "an agent may not rewrite an operator's job");
    let (status, _) = send(&state, Method::PATCH, Some(&owner), uri, Some(json!({ "action": "pause" }))).await;
    assert_eq!(status, StatusCode::OK, "any caller may pause it");
    // The operator rewrites it in the app, over its RPC socket; this route needs an agent's token.
    let (status, v) = send(&state, Method::PATCH, None, uri, Some(json!({ "name": "renamed" }))).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "no token, no rewrite: {v}");
    state.cron_scheduler.cancel_job("jobs-nobody");
}

/// Pause calls off a one-time job's run that waits for its agent: the job, once fired, was switched off already.
#[tokio::test(flavor = "multi_thread")]
async fn pausing_a_one_time_job_ends_its_waiting_run() {
    let (state, owner, _other) = state();
    let now = agentmux_common::time::now_ms();
    let mut job = crate::backend::cron::test_job("jobs-once", "later", "jobs-other", "uid-jobs-other", "uid-jobs-owner");
    job.created_at = now / 1000;
    job.trigger_kind = "once".into();
    job.expression = String::new();
    job.once_at_ms = Some(now - 60_000);
    job.enabled = false;
    state.mstore.cron_create(&job).unwrap();
    let ledger = state.cron_scheduler.runs().unwrap().clone();
    let crate::backend::jobs::Begin::Run(run_id) = ledger.begin_cron(&job, "schedule", job.once_at_ms, "scheduler") else { panic!("no ledger row") };
    state.identity_store.job_run_set_undelivered(&run_id, "pending", "target_stopped", now).unwrap();

    let (status, v) = send(&state, Method::PATCH, Some(&owner), "/agentmux/jobs/jobs-once", Some(json!({ "action": "pause" }))).await;
    assert_eq!(status, StatusCode::OK, "{v}");
    let run = state.identity_store.job_run_get(&run_id).unwrap().unwrap();
    assert_eq!((run.reason.as_str(), run.ended_at_ms.is_some()), ("paused", true), "{run:?}");
}

// ── task and spawn jobs, and the other trigger kinds ────────────────────

fn spawn_definition(leader: &str) -> Value {
    definition(json!({ "action": { "kind": "spawn", "leader": leader, "brief": "work on the backlog" } }))
}

/// A request to the host route, with or without the host's token.
async fn host(state: &AppState, token: Option<&str>, body: Value) -> (StatusCode, Value) {
    let mut req = Request::builder()
        .method(Method::POST)
        .uri("/api/v1/host/jobs")
        .header("X-AuthKey", "test-secret-key")
        .header("Content-Type", "application/json");
    if let Some(t) = token {
        req = req.header("X-Host-Token", t);
    }
    let resp = crate::server::build_router(state.clone()).oneshot(req.body(Body::from(body.to_string())).unwrap()).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

/// A spawn job starts workers that spend until stopped, so no connection
/// of agent's or the app's ordinary one creates it, edits it into being, or
/// runs it: only the host, with its own token.
#[tokio::test]
async fn a_spawn_job_is_created_and_run_only_through_the_host() {
    let (state, owner, _) = state();
    *state.host_ipc.lock().await = Some(crate::server::state::HostIpc { port: 1, token: "host-ipc-token".into() });

    let (status, v) = send(&state, Method::POST, None, "/agentmux/jobs", Some(spawn_definition("uid-jobs-owner"))).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "even the instance key without a token: {v}");
    let (status, v) = send(&state, Method::POST, Some(&owner), "/agentmux/jobs", Some(spawn_definition("uid-jobs-owner"))).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(v["error"].as_str().unwrap().contains("needs the operator's approval"), "{v}");
    assert!(state.mstore.cron_list().unwrap().is_empty());

    let create_body = json!({ "action": "create", "definition": spawn_definition("uid-jobs-owner") });
    assert_eq!(host(&state, None, create_body.clone()).await.0, StatusCode::FORBIDDEN);
    assert_eq!(host(&state, Some("guess"), create_body.clone()).await.0, StatusCode::FORBIDDEN);
    assert!(state.mstore.cron_list().unwrap().is_empty());
    let (status, v) = host(&state, Some("host-ipc-token"), create_body).await;
    assert_eq!(status, StatusCode::CREATED, "{v}");
    let id = v["job"]["id"].as_str().unwrap().to_string();
    state.cron_scheduler.cancel_job(&id);
    let job = state.mstore.cron_get(&id).unwrap().unwrap();
    assert_eq!((job.action_kind.as_str(), job.created_by.as_str(), job.created_by_uid.as_str()), ("drone", "operator", ""));
    assert!(crate::server::job_actions::operator_made(&job));

    // It can't be run, rewritten or turned into a different job from the ordinary routes.
    let (status, _) = send(&state, Method::POST, Some(&owner), &format!("/agentmux/jobs/{id}/run"), Some(json!({}))).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = send(&state, Method::PATCH, Some(&owner), &format!("/agentmux/jobs/{id}"), Some(json!({ "name": "x" }))).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = send(&state, Method::PATCH, Some(&owner), &format!("/agentmux/jobs/{id}"), Some(json!({ "action": "pause" }))).await;
    assert_eq!(status, StatusCode::OK, "pausing and deleting stay open");
    let (status, _) = send(&state, Method::DELETE, Some(&owner), &format!("/agentmux/jobs/{id}"), None).await;
    assert_eq!(status, StatusCode::OK);

    // Another job can't be edited into a spawn job.
    let plain = create(&state, &owner, json!({})).await;
    let edit = json!({ "action": { "kind": "spawn", "leader": "uid-jobs-owner", "brief": "go" } });
    let (status, _) = send(&state, Method::PATCH, Some(&owner), &format!("/agentmux/jobs/{plain}"), Some(edit)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(state.mstore.cron_get(&plain).unwrap().unwrap().action_kind, "drone");

    // The host runs one now, subject to the same policy.
    let (status, v) = host(&state, Some("host-ipc-token"), json!({ "action": "create", "definition": spawn_definition("uid-jobs-owner") })).await;
    assert_eq!(status, StatusCode::CREATED, "{v}");
    let id = v["job"]["id"].as_str().unwrap().to_string();
    state.cron_scheduler.cancel_job(&id);
    let (status, v) = host(&state, Some("host-ipc-token"), json!({ "action": "run_now", "id": id })).await;
    assert_eq!(status, StatusCode::OK, "{v}");
    assert_eq!(v["outcome"], "delivered", "a spawn job's one-step drone starts");
    assert_eq!(host(&state, None, json!({ "action": "run_now", "id": id })).await.0, StatusCode::FORBIDDEN);
}

/// A task job is an ordinary job: an agent may create its own.
#[tokio::test]
async fn an_agent_creates_its_own_task_job_and_the_task_goes_on_the_board() {
    let (state, owner, _) = state();
    let task = definition(json!({
        "trigger": { "kind": "cron", "cron": "0 6 * * 1" },
        "action": { "kind": "task", "title": "Review the docs", "payload": "Look for drift.", "target": "uid-jobs-other" },
    }));
    let (status, v) = send(&state, Method::POST, Some(&owner), "/agentmux/jobs", Some(task)).await;
    assert_eq!(status, StatusCode::CREATED, "{v}");
    let id = v["trigger_id"].as_str().unwrap().to_string();
    state.cron_scheduler.cancel_job(&id);
    assert_eq!(v["job"]["action_kind"], "drone", "a task is a one-step drone now");
    let drone_id = v["drone_id"].as_str().unwrap();
    let drone = state.id_store.drone_get(drone_id).unwrap().unwrap();
    let step = drone.graph.nodes.iter().find(|n| n.id == "act").expect("the Task step");
    assert_eq!(step.data["kind"], "task");
    assert_eq!((step.data["title"].as_str(), step.data["target"].as_str()), (Some("Review the docs"), Some("uid-jobs-other")));

    crate::server::job_actions::install(&state);
    let (status, v) = send(&state, Method::POST, Some(&owner), &format!("/agentmux/jobs/{id}/run"), Some(json!({}))).await;
    assert_eq!(status, StatusCode::OK, "{v}");
    assert_eq!(v["outcome"], "delivered", "{v}");
    let ledger_id = v["run_id"].as_str().unwrap().to_string();
    let mut done = None;
    for _ in 0..200 {
        if let Some(run) = state.identity_store.job_run_get(&ledger_id).unwrap() {
            if run.state == "finished" {
                let drone_run_id = run.links["drone_run_id"].as_str().expect("linked to the drone run").to_string();
                if let Some(dr) = state.mstore.drone_run_get(&drone_run_id).unwrap() {
                    if dr.status == "done" {
                        done = Some((run, dr));
                        break;
                    }
                }
            }
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let (_run, drone_run) = done.expect("the one-step task drone finished");
    let out = &drone_run.block_states["act"].output;
    let num = out.as_ref().unwrap()["task"].as_i64().unwrap();
    let task = state.identity_store.work_board_get(&num.to_string()).unwrap().expect("the task is on the board");
    assert_eq!((task.item.title.as_str(), task.item.target_agent_uid.as_str(), task.item.target_agent.as_str()), ("Review the docs", "uid-jobs-other", "jobs-other"));
    assert_eq!((task.card.review_required, task.card.filed_by.as_str()), (false, "drone"));
}

/// A spawn run never starts for a job an agent made, whatever put it in the
/// store, and a leader that isn't running opens nothing.
#[tokio::test(flavor = "multi_thread")]
async fn a_spawn_action_runs_only_for_the_operators_job_with_a_running_leader() {
    use crate::backend::cron::ActionOutcome;
    let (state, _, _) = state();
    let mut job = crate::backend::cron::test_job("j-sp", "p", "", "", "uid-jobs-owner");
    job.action_kind = "spawn".into();
    job.action = json!({ "kind": "spawn", "leader": "uid-jobs-owner", "brief": "go" });
    let ActionOutcome::Failed(why) = crate::server::job_actions::run_action(&state, job.clone(), "r1").await else { panic!() };
    assert!(why.contains("only when the operator created it"), "{why}");

    (job.created_by, job.created_by_uid) = ("operator".into(), String::new());
    let ActionOutcome::Failed(why) = crate::server::job_actions::run_action(&state, job, "r1").await else { panic!() };
    assert!(why.contains("leader isn't running"), "{why}");
}

/// A refused run whose next try reaches nobody still waits as refused, so a drone that changed owner since sends nothing.
#[tokio::test(flavor = "multi_thread")]
async fn a_refused_run_that_reached_nobody_still_checks_the_drones_owner() {
    use crate::backend::cron::{ActionOutcome, FireOutcome};
    use crate::drone::access::DroneAccessStore;
    let (state, _, _) = state();
    let drone: crate::drone::types::DroneDefinition = serde_json::from_value(json!({
        "id": "", "name": "Note", "created_at": 0, "updated_at": 0,
        "graph": { "nodes": [
            { "id": "act", "position": { "x": 0, "y": 0 }, "data": { "kind": "message", "to": "nobody-here", "body": "hi" } },
            { "id": "response", "position": { "x": 0, "y": 0 }, "data": { "kind": "response" } }
        ], "edges": [] }
    }))
    .unwrap();
    let drone = crate::server::drone_handlers::upsert_drone(&state, drone).unwrap();
    let mut job = crate::backend::cron::test_job("j-refused", "Note", "", "", "uid-jobs-owner");
    job.action_kind = "drone".into();
    job.action = json!({ "kind": "drone", "drone_id": drone.id });
    let ledger = state.cron_scheduler.runs().unwrap().clone();
    let crate::backend::jobs::Begin::Run(run_id) = ledger.begin_cron(&job, "manual", None, "operator") else { panic!("no ledger row") };
    let store = &state.identity_store;

    // The first fire notes the drone's owner; its turn is then refused.
    crate::server::job_actions::run_action(&state, job.clone(), &run_id).await;
    store.job_run_mark_running(&run_id, "", "b-target", "", "", 1).unwrap();
    assert!(ledger.turn_refused(&run_id, "Not signed in", true));
    // The next try starts the drone, which marks the run running, and reaches nobody.
    let waiting = store.job_run_get(&run_id).unwrap().unwrap();
    store.job_run_mark_running(&run_id, "", "", "", "", 2).unwrap();
    ledger.record_pending_delivery(&waiting, &FireOutcome::Failed { error: "agent unavailable: signed out".into() }, 0);
    let run = store.job_run_get(&run_id).unwrap().unwrap();
    assert_eq!((run.state.as_str(), run.reason.as_str(), run.ended_at_ms), ("pending", "refused", None));

    state.id_store.access_set_owner(&drone.id, "someone-else", 1).unwrap();
    let outcome = crate::server::job_actions::run_action(&state, job, &run_id).await;
    assert_eq!(outcome, ActionOutcome::Failed("not sent again: the drone changed owner".to_string()));
}

/// A drone action runs the job's drone with the job as its trigger, ends the
/// job's row when the drone ends, and runs for an agent's own non-spending
/// drone too; a drone that spends stays refused until the notice and limits land.
#[tokio::test(flavor = "multi_thread")]
async fn a_drone_action_runs_the_drone_and_closes_the_jobs_row_when_it_ends() {
    use crate::backend::cron::ActionOutcome;
    use crate::drone::access::DroneAccessStore;
    use crate::drone::storage::DroneStore;
    let (state, _, _) = state();
    let drone: crate::drone::types::DroneDefinition = serde_json::from_value(json!({
        "id": "", "name": "Echo", "created_at": 0, "updated_at": 0,
        "graph": { "nodes": [{
            "id": "r1", "position": { "x": 0, "y": 0 },
            "data": { "kind": "response", "template": "{{trigger.kind}} of {{trigger.job.name}}" }
        }], "edges": [] }
    }))
    .unwrap();
    let drone = crate::server::drone_handlers::upsert_drone(&state, drone).unwrap();
    state.id_store.access_set_owner(&drone.id, "creator", 1).unwrap();

    let mut job = crate::backend::cron::test_job("j-dr", "Nightly echo", "", "", "uid-jobs-owner");
    job.action_kind = "drone".into();
    job.action = json!({ "kind": "drone", "drone_id": drone.id });
    let ledger = state.cron_scheduler.runs().unwrap().clone();
    let crate::backend::jobs::Begin::Run(run_id) = ledger.begin_cron(&job, "manual", None, "operator") else { panic!("no ledger row") };

    assert_eq!(crate::server::job_actions::run_action(&state, job.clone(), &run_id).await, ActionOutcome::Drone);
    let mut row = state.identity_store.job_run_get(&run_id).unwrap().unwrap();
    for _ in 0..100 {
        if row.ended_at_ms.is_some() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        row = state.identity_store.job_run_get(&run_id).unwrap().unwrap();
    }
    assert_eq!((row.state.as_str(), row.infra.as_str()), ("finished", "ok"), "{row:?}");
    let runs = state.mstore.drone_runs_for(&drone.id, 10).unwrap();
    assert_eq!(runs.len(), 1);
    assert_eq!(row.links["drone_run_id"], runs[0].id.as_str());
    assert_eq!(runs[0].output, format!("manual of {}", job.name));
    assert!(row.links["trigger"]["sha256"].as_str().is_some_and(|h| h.len() == 64), "{}", row.links);

    // A drone with an Agent step spends: an agent's job that runs it is refused.
    let spending: crate::drone::types::DroneDefinition = serde_json::from_value(json!({
        "id": "", "name": "Spend", "created_at": 0, "updated_at": 0,
        "graph": { "nodes": [{
            "id": "a1", "position": { "x": 0, "y": 0 },
            "data": { "kind": "agent", "task": "say hi" }
        }], "edges": [] }
    }))
    .unwrap();
    let spending = crate::server::drone_handlers::upsert_drone(&state, spending).unwrap();
    state.id_store.access_set_owner(&spending.id, "creator", 1).unwrap();
    job.action = json!({ "kind": "drone", "drone_id": spending.id });
    let crate::backend::jobs::Begin::Run(spend_run) = ledger.begin_cron(&job, "manual", None, "operator") else { panic!("no ledger row") };
    let ActionOutcome::Failed(why) = crate::server::job_actions::run_action(&state, job, &spend_run).await else { panic!() };
    assert!(why.contains("a drone an agent made doesn't run yet"), "{why}");
    assert!(state.mstore.drone_runs_for(&spending.id, 10).unwrap().is_empty(), "nothing ran");
}

/// A drone job takes no retries until a failed run can be run again. A timeout
/// and cancel_other stop the run through the engine, so they are allowed.
#[tokio::test(flavor = "multi_thread")]
async fn a_drone_job_takes_a_timeout_and_cancel_other_but_not_retries() {
    use crate::drone::access::DroneAccessStore;
    let (state, owner, _) = state();
    let drone: crate::drone::types::DroneDefinition = serde_json::from_value(json!({
        "id": "", "name": "Timeout", "created_at": 0, "updated_at": 0,
        "graph": { "nodes": [{
            "id": "r", "position": { "x": 0, "y": 0 },
            "data": { "kind": "response", "template": "ok" }
        }], "edges": [] }
    }))
    .unwrap();
    let drone = crate::server::drone_handlers::upsert_drone(&state, drone).unwrap();
    state.id_store.access_set_owner(&drone.id, "jobs-owner", 1).unwrap();
    let drone_id = drone.id.clone();
    let make = |policy: Value| definition(json!({ "trigger": { "kind": "manual" }, "action": { "kind": "drone", "drone_id": drone_id.as_str() }, "policy": policy }));
    let (status, v) = send(&state, Method::POST, Some(&owner), "/agentmux/jobs", Some(make(json!({ "retries": 1 })))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{v}");
    for policy in [json!({ "timeout_minutes": 5 }), json!({ "overlap": "cancel_other" }), json!({})] {
        let (status, v) = send(&state, Method::POST, Some(&owner), "/agentmux/jobs", Some(make(policy.clone()))).await;
        assert_eq!(status, StatusCode::CREATED, "{policy}: {v}");
    }
}

/// Manual, one-time and interval triggers.
#[tokio::test]
async fn manual_once_and_every_triggers() {
    let (state, owner, _) = state();
    let target_uid = "uid-manual-target";
    let mut def = test_agent_def(target_uid, "manual-target", "claude", "agent", 1, "");
    def.slug = "manual-target".into();
    state.mstore.agent_def_insert(&mut def).unwrap();
    state.reactive_handler.register_agent_full("manual-target", "b-manual-target", None, 0, None, Some(target_uid), "test").unwrap();
    let now = agentmux_common::time::now_ms();
    let make = |trigger: Value| {
        let mut body = definition(json!({}));
        body["trigger"] = trigger;
        body["action"] = json!({ "kind": "message", "to": target_uid, "brief": "check the docs" });
        body
    };

    let (status, v) = send(&state, Method::POST, Some(&owner), "/agentmux/jobs", Some(make(json!({ "kind": "manual" })))).await;
    assert_eq!(status, StatusCode::CREATED, "{v}");
    let manual = v["job"]["id"].as_str().unwrap().to_string();
    assert!(!state.cron_scheduler.is_scheduled(&manual), "a manual job has no timer");
    assert!(v["job"]["next_fire"].is_null());
    let (status, v) = send(&state, Method::POST, Some(&owner), &format!("/agentmux/jobs/{manual}/run"), Some(json!({}))).await;
    assert_eq!((status, v["outcome"].as_str()), (StatusCode::OK, Some("delivered")), "Run now is how it runs: {v}");

    let at = now + 3_600_000;
    let (status, v) = send(&state, Method::POST, Some(&owner), "/agentmux/jobs", Some(make(json!({ "kind": "once", "at": at })))).await;
    assert_eq!(status, StatusCode::CREATED, "{v}");
    let once = v["job"]["id"].as_str().unwrap().to_string();
    state.cron_scheduler.cancel_job(&once);
    let next = chrono::DateTime::parse_from_rfc3339(v["job"]["next_fire"].as_str().unwrap()).unwrap();
    assert_eq!(next.timestamp_millis(), at);
    assert_eq!(state.mstore.cron_get(&once).unwrap().unwrap().once_at_ms, Some(at));
    let (status, v) = send(&state, Method::POST, Some(&owner), "/agentmux/jobs", Some(make(json!({ "kind": "once", "at": now - 1000 })))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "a time that has passed: {v}");

    let (status, v) = send(&state, Method::POST, Some(&owner), "/agentmux/jobs", Some(make(json!({ "kind": "every", "seconds": 3600 })))).await;
    assert_eq!(status, StatusCode::CREATED, "{v}");
    let every = v["job"]["id"].as_str().unwrap().to_string();
    state.cron_scheduler.cancel_job(&every);
    let next = chrono::DateTime::parse_from_rfc3339(v["job"]["next_fire"].as_str().unwrap()).unwrap().timestamp_millis();
    assert!((now + 3_500_000..=now + 3_700_000).contains(&next), "one period after creation: {}", next - now);
    let (status, v) = send(&state, Method::POST, Some(&owner), "/agentmux/jobs", Some(make(json!({ "kind": "every", "seconds": 600 })))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "10 minutes is under the agent minimum: {v}");
    // A request with no token is refused before any rule applies.
    let (status, _) = send(&state, Method::POST, None, "/agentmux/jobs", Some(make(json!({ "kind": "every", "seconds": 600 })))).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "a request with no token never gets as far as the rule");
    let _ = state.reactive_handler.unregister_block("b-manual-target");
}

/// The Rule of Two is checked where a drone job is turned on: made, edited or resumed while enabled. A graph that reads
/// outside text and then writes outside is refused with the node and the way out; a paused job is not checked until it
/// resumes; an Approval on the path lets it through.
#[tokio::test(flavor = "multi_thread")]
async fn a_drone_job_that_breaks_the_rule_of_two_is_not_turned_on() {
    use crate::drone::access::DroneAccessStore;
    let (state, owner, _) = state();
    let post = json!({ "kind": "api", "method": "POST", "url": "https://api.example.com/comments", "body": "{{trigger.title}}" });
    let graph = |nodes: Vec<Value>, edges: Vec<Value>| -> crate::drone::types::DroneDefinition {
        let nodes: Vec<Value> = nodes.into_iter().map(|(data)| json!({ "id": data["id"], "position": { "x": 0, "y": 0 }, "data": data })).collect();
        serde_json::from_value(json!({ "id": "", "name": "Comment", "created_at": 0, "updated_at": 0, "graph": { "nodes": nodes, "edges": edges } })).unwrap()
    };
    let mut risky = post.clone();
    risky["id"] = json!("post");
    let drone = crate::server::drone_handlers::upsert_drone(&state, graph(vec![risky], vec![])).unwrap();
    state.id_store.access_set_owner(&drone.id, "jobs-owner", 1).unwrap();
    let make = |extra: Value| definition(json!({ "trigger": { "kind": "manual" }, "action": { "kind": "drone", "drone_id": drone.id } })).as_object().cloned().map(|mut m| { m.extend(extra.as_object().unwrap().clone()); Value::Object(m) }).unwrap();

    let (status, v) = send(&state, Method::POST, Some(&owner), "/agentmux/jobs", Some(make(json!({})))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{v}");
    let why = v["error"].as_str().unwrap();
    assert!(why.contains("cannot be turned on") && why.contains("post:") && why.contains("{{trigger.title}}") && why.contains("Approval"), "{why}");

    let (status, v) = send(&state, Method::POST, Some(&owner), "/agentmux/jobs", Some(make(json!({ "enabled": false })))).await;
    assert_eq!(status, StatusCode::CREATED, "a paused job is not checked: {v}");
    let uri = format!("/agentmux/jobs/{}", v["job"]["id"].as_str().unwrap());
    let (status, v) = send(&state, Method::PATCH, Some(&owner), &uri, Some(json!({ "action": "resume" }))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "turning it on is where it is checked: {v}");

    // An Approval before the write: the same drone saved again, and it resumes.
    let mut ok = json!({ "kind": "approval", "title": "Post the comment" });
    ok["id"] = json!("ok");
    let mut fixed = graph(vec![ok, json!({ "id": "post", "kind": "api", "method": "POST", "url": "https://api.example.com/comments", "body": "{{trigger.title}}" })], vec![json!({ "id": "e1", "source": "ok", "target": "post" })]);
    fixed.id = drone.id.clone();
    let fixed_hash = crate::drone::versions::graph_hash(&fixed.graph);
    crate::server::drone_handlers::upsert_drone(&state, fixed).unwrap();
    state.id_store.approval_set(&drone.id, "uid-jobs-owner", &fixed_hash, 0).unwrap();
    let (status, v) = send(&state, Method::PATCH, Some(&owner), &uri, Some(json!({ "action": "resume" }))).await;
    assert_eq!(status, StatusCode::OK, "{v}");
    // The job is on now: saving the risky graph again is refused, and the saved one stays.
    let mut back = graph(vec![json!({ "id": "post", "kind": "api", "method": "POST", "url": "https://api.example.com/comments", "body": "{{trigger.title}}" })], vec![]);
    back.id = drone.id.clone();
    let why = crate::server::drone_handlers::upsert_drone(&state, back).unwrap_err();
    assert!(why.contains("Comment") || why.contains("is on"), "{why}");
    assert!(why.contains("post:") && why.contains("Approval"), "{why}");
    assert_eq!(agentmux_srv_core::backend::storage::drone_store::DroneStore::drone_get(&*state.id_store, &drone.id).unwrap().unwrap().graph.nodes.len(), 2, "the graph that passes is still the saved one");
    // A drone this one calls is checked too, in what it is saved as and when it changes.
    let mut inner = graph(vec![json!({ "id": "post", "kind": "api", "method": "POST", "url": "https://api.example.com/comments", "body": "{{trigger.title}}" })], vec![]);
    inner.id = "inner".to_string();
    inner.name = "Inner".to_string();
    let inner = crate::server::drone_handlers::upsert_drone(&state, inner).unwrap();
    let mut outer = graph(vec![json!({ "id": "call", "kind": "drone", "drone": inner.id })], vec![]);
    outer.id = "outer".to_string();
    outer.name = "Outer".to_string();
    let outer = crate::server::drone_handlers::upsert_drone(&state, outer).unwrap();
    let (status, v) = send(&state, Method::POST, Some(&owner), "/agentmux/jobs", Some(definition(json!({ "trigger": { "kind": "manual" }, "action": { "kind": "drone", "drone_id": outer.id } })))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "the drone it calls breaks the rule: {v}");
    assert!(v["error"].as_str().unwrap().contains("Inner"), "{v}");
    state.cron_scheduler.cancel_job(uri.rsplit('/').next().unwrap());
}

/// The operator turning on a drone that changes things outside AgentMux is asked first: the answer lists what it will do,
/// and a second save that says yes makes the job. A drone that only works inside asks nothing, and a paused job asks
/// nothing until it is turned on.
#[tokio::test(flavor = "multi_thread")]
async fn turning_on_a_drone_that_writes_outside_asks_the_operator_first() {
    use crate::server::job_caps::Origin;
    let (state, _, _) = state();
    let node = |id: &str, data: Value| json!({ "id": id, "position": { "x": 0, "y": 0 }, "data": data });
    let save = |nodes: Vec<Value>| {
        let drone: crate::drone::types::DroneDefinition =
            serde_json::from_value(json!({ "id": "", "name": "D", "created_at": 0, "updated_at": 0, "graph": { "nodes": nodes, "edges": [] } })).unwrap();
        crate::server::drone_handlers::upsert_drone(&state, drone).unwrap().id
    };
    let make = |id: &str, extra: Value| definition(json!({ "trigger": { "kind": "manual" }, "action": { "kind": "drone", "drone_id": id } })).as_object().cloned().map(|mut m| { m.extend(extra.as_object().unwrap().clone()); Value::Object(m) }).unwrap();
    let host = |confirm: bool| Origin { from_host: true, confirm_turn_on: confirm, ..Default::default() };

    let writes = save(vec![node("merge", json!({ "kind": "api", "method": "POST", "url": "https://api.example.com/merge", "body": "go" }))]);
    let (status, axum::Json(v)) = crate::server::cron::create_job(&state, None, make(&writes, json!({})), host(false));
    assert_eq!(status, StatusCode::CONFLICT, "{v}");
    assert_eq!(v["needs_confirmation"], "turn_on");
    let lines: Vec<&str> = v["lines"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    assert_eq!(lines, ["Starts only when someone runs it", "merge: sends POST https://api.example.com/merge"]);
    let (status, axum::Json(v)) = crate::server::cron::create_job(&state, None, make(&writes, json!({})), host(true));
    assert_eq!(status, StatusCode::CREATED, "{v}");
    let (status, axum::Json(v)) = crate::server::cron::create_job(&state, None, make(&writes, json!({ "enabled": false })), host(false));
    assert_eq!(status, StatusCode::CREATED, "a paused job asks nothing: {v}");

    let inside = save(vec![node("t", json!({ "kind": "task", "title": "x", "target": "opaz" }))]);
    let (status, axum::Json(v)) = crate::server::cron::create_job(&state, None, make(&inside, json!({})), host(false));
    assert_eq!(status, StatusCode::CREATED, "nothing to ask about: {v}");
}

/// `Schedule create` refuses an agent's drone job up front when its drone could never run (an Agent or spawn step
/// spends), allows one whose drone has nothing that spends, and holds it to the same check `Drone fire` has before an
/// agent's first run of a graph that reaches outside AgentMux. Nothing refused is saved.
#[tokio::test(flavor = "multi_thread")]
async fn schedule_create_validates_an_agents_drone_job_up_front() {
    use crate::drone::access::DroneAccessStore;
    let (state, owner, _) = state();
    let node = |id: &str, data: Value| json!({ "id": id, "position": { "x": 0, "y": 0 }, "data": data });
    let save = |name: &str, nodes: Vec<Value>| {
        let drone: crate::drone::types::DroneDefinition = serde_json::from_value(json!({
            "id": "", "name": name, "created_at": 0, "updated_at": 0,
            "graph": { "nodes": nodes, "edges": [] }
        }))
        .unwrap();
        crate::server::drone_handlers::upsert_drone(&state, drone).unwrap()
    };
    let own = |drone: &crate::drone::types::DroneDefinition| {
        state.id_store.access_set_owner(&drone.id, "jobs-owner", 1).unwrap();
    };
    let make = |drone_id: &str| {
        definition(json!({
            "trigger": { "kind": "cron", "cron": "0 6 1 1 *" },
            "action": { "kind": "drone", "drone_id": drone_id }
        }))
    };
    let saved_jobs = || state.mstore.cron_list().unwrap().len();

    // An Agent step starts an agent, which spends: refused at once, with the reason and no job saved.
    let spending = save("Spends", vec![node("a", json!({ "kind": "agent", "task": "say hi" }))]);
    own(&spending);
    let before = saved_jobs();
    let (status, v) = send(&state, Method::POST, Some(&owner), "/agentmux/jobs", Some(make(&spending.id))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{v}");
    let why = v["error"].as_str().unwrap();
    assert!(why.contains("a drone an agent made doesn't run yet") && why.contains("Agent step") && why.contains("Drones tab"), "{why}");
    assert_eq!(saved_jobs(), before, "no job was saved");

    // A spawn step starts a worker, which spends: refused the same way.
    let spawning = save("Spawns", vec![node("s", json!({ "kind": "spawn", "leader": "jobs-owner", "brief": "go" }))]);
    own(&spawning);
    let (status, v) = send(&state, Method::POST, Some(&owner), "/agentmux/jobs", Some(make(&spawning.id))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{v}");
    assert!(v["error"].as_str().unwrap().contains("spawn step"), "{v}");
    assert_eq!(saved_jobs(), before, "no job was saved");

    // Nothing that spends (an api read, a condition and a message): the agent can schedule it.
    let harmless = save(
        "Harmless",
        vec![
            node("read", json!({ "kind": "api", "method": "GET", "url": "https://example.com/x" })),
            node("cond", json!({ "kind": "condition", "expr": "true" })),
            node("tell", json!({ "kind": "message", "to": "jobs-other", "body": "hello" })),
        ],
    );
    own(&harmless);
    let (status, v) = send(&state, Method::POST, Some(&owner), "/agentmux/jobs", Some(make(&harmless.id))).await;
    assert_eq!(status, StatusCode::CREATED, "{v}");
    let id = v["job"]["id"].as_str().unwrap().to_string();
    state.cron_scheduler.cancel_job(&id);

    // A graph that reaches outside AgentMux needs the person's first run, the same check `Drone fire` has, before an
    // agent can schedule it. Fire once so the person lets that graph run, then scheduling it is allowed.
    let writes = save("Writes", vec![node("post", json!({ "kind": "api", "method": "POST", "url": "https://example.com/x", "body": "hi" }))]);
    own(&writes);
    let (status, v) = send(&state, Method::POST, Some(&owner), "/agentmux/jobs", Some(make(&writes.id))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{v}");
    assert!(v["error"].as_str().unwrap().contains("first run"), "{v}");
    let hash = crate::drone::versions::graph_hash(&writes.graph);
    state.id_store.approval_set(&writes.id, "uid-jobs-owner", &hash, 0).unwrap();
    let (status, v) = send(&state, Method::POST, Some(&owner), "/agentmux/jobs", Some(make(&writes.id))).await;
    assert_eq!(status, StatusCode::CREATED, "once the person let this graph run: {v}");
    state.cron_scheduler.cancel_job(v["job"]["id"].as_str().unwrap());

    // Another agent's drone is not the agent's to schedule without the person.
    let theirs = save("Theirs", vec![]);
    state.id_store.access_set_owner(&theirs.id, "jobs-other", 1).unwrap();
    let (status, v) = send(&state, Method::POST, Some(&owner), "/agentmux/jobs", Some(make(&theirs.id))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{v}");
    assert!(v["error"].as_str().unwrap().contains("isn't yours"), "{v}");
}

/// Over a real connection: the caller of Run now hangs up while the message is being delivered. The run ends as any other
/// and doesn't hold the job's place, so its next slot isn't skipped as an overlap.
#[tokio::test(flavor = "multi_thread")]
async fn run_now_ends_its_run_when_the_caller_hangs_up() {
    let mut state = crate::server::tests::test_state();
    crate::server::cron::use_test_store_for_jobs(&mut state);
    let ledger = RunLedger::new(state.identity_store.clone(), Some(state.mstore.clone()), state.broker.clone());
    ledger.install_jobs(state.mstore.clone());
    state.cron_scheduler.install_runs(ledger);
    let (go, wait) = tokio::sync::watch::channel(false);
    let (reached, mut at_delivery) = tokio::sync::mpsc::unbounded_channel();
    state.cron_scheduler.install_delivery(Arc::new(move |_, _| {
        let (mut wait, reached) = (wait.clone(), reached.clone());
        Box::pin(async move {
            let _ = reached.send(());
            let _ = wait.wait_for(|go| *go).await;
            json!({ "success": true, "block_id": "b-target" })
        })
    }));
    let job = crate::backend::cron::test_job("j-hang-up", "p", "AgentY", "uid-y", "");
    state.mstore.cron_create(&job).unwrap();

    // The handler as the route calls it, without the route's sign-in.
    let asked = (state.clone(), job.clone());
    let app = axum::Router::new().route(
        "/run",
        axum::routing::post(move || {
            let (state, job) = asked.clone();
            async move { crate::server::cron::run_job_now(&state, &job, "operator").await }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let mut caller = tokio::net::TcpStream::connect(addr).await.unwrap();
    tokio::io::AsyncWriteExt::write_all(&mut caller, b"POST /run HTTP/1.1\r\nHost: x\r\nContent-Length: 0\r\n\r\n").await.unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(10), at_delivery.recv()).await.expect("it is delivered").unwrap();
    drop(caller);
    // Long enough for the server to see the closed connection.
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    go.send(true).unwrap();
    for _ in 0..100 {
        if state.identity_store.job_runs_for_job(&job.id, 1, None).unwrap()[0].state != "scheduled" {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    panic!("the run still holds the job's place: {:?}", state.identity_store.job_runs_for_job(&job.id, 1, None).unwrap());
}
