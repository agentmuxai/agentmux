// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! Who may raise a job's caps, and the operator's confirmation of a job on a
//! provider that reports no cost, through the real router
//! (SPEC_JOBS_AND_TEMPLATES_2026_10_24.md §5.3, §7, §8).

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use serde_json::{json, Value};
use tower::ServiceExt;

use crate::backend::jobs::RunLedger;
use crate::backend::storage::agents::test_agent_def;
use crate::server::AppState;

const HOST_TOKEN: &str = "host-ipc-token";

/// A state with a job store and ledger, two agents on claude (one owns the
/// jobs) and one on codex, which reports no cost.
fn state() -> (AppState, String) {
    let mut state = crate::server::tests::test_state();
    crate::server::cron::use_test_store_for_jobs(&mut state);
    for (uid, slug, provider) in [("uid-caps-owner", "caps-owner", "claude"), ("uid-caps-claude", "caps-claude", "claude"), ("uid-caps-codex", "caps-codex", "codex")] {
        let mut def = test_agent_def(uid, slug, provider, "agent", 1, "");
        def.slug = slug.to_string();
        state.mstore.agent_def_insert(&mut def).unwrap();
    }
    state.mstore.attach_token_index().unwrap();
    let owner = state.mstore.agent_token_ensure("uid-caps-owner").unwrap();
    let ledger = RunLedger::new(state.identity_store.clone(), Some(state.mstore.clone()), state.broker.clone());
    ledger.install_jobs(state.mstore.clone());
    state.cron_scheduler.install_runs(ledger);
    (state, owner)
}

async fn call(state: &AppState, method: Method, uri: &str, headers: &[(&str, &str)], body: Option<Value>) -> (StatusCode, Value) {
    let mut req = Request::builder().method(method).uri(uri).header("X-AuthKey", "test-secret-key");
    for (k, v) in headers {
        req = req.header(*k, *v);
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

/// An ordinary route: with an agent's token, or without one (the app's window
/// looks the same as an agent that left its token out).
async fn send(state: &AppState, token: Option<&str>, method: Method, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
    match token {
        Some(t) => call(state, method, uri, &[("X-Agent-Token", t)], body).await,
        None => call(state, method, uri, &[], body).await,
    }
}

/// The host route, with the host's token.
async fn host(state: &AppState, body: Value) -> (StatusCode, Value) {
    call(state, Method::POST, "/api/v1/host/jobs", &[("X-Host-Token", HOST_TOKEN)], Some(body)).await
}

fn definition(target: &str, caps: Value) -> Value {
    json!({
        "jobVersion": 1, "name": "caps-job",
        "trigger": { "kind": "cron", "cron": "0 6 * * *" },
        "action": { "kind": "message", "to": target, "brief": "check the build" },
        "policy": { "caps": caps },
    })
}

fn caps_of(state: &AppState, id: &str) -> Value {
    let job = state.mstore.cron_get(id).unwrap().unwrap();
    serde_json::to_value(&job.policy.caps).unwrap()
}

fn created_id(v: &Value) -> String {
    v["job"]["id"].as_str().unwrap().to_string()
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agents_higher_caps_are_clamped_to_the_defaults_and_the_reply_says_so() {
    let (state, owner) = state();
    let body = definition("uid-caps-claude", json!({ "run_usd": 50, "day_usd": 400, "messages_per_day": 1000 }));
    let (status, v) = send(&state, Some(&owner), Method::POST, "/agentmux/jobs", Some(body)).await;
    assert_eq!(status, StatusCode::CREATED, "{v}");
    let id = created_id(&v);
    state.cron_scheduler.cancel_job(&id);
    assert_eq!(caps_of(&state, &id), json!({ "run_usd": 5.0, "day_usd": 20.0, "messages_per_day": 24 }));
    let notes = v["notes"].as_array().unwrap();
    assert_eq!(notes.len(), 3, "{v}");
    assert!(notes[0].as_str().unwrap().contains("only the operator raises a cap"), "{v}");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agents_lower_caps_are_kept() {
    let (state, owner) = state();
    let body = definition("uid-caps-claude", json!({ "run_usd": 1, "day_usd": 3 }));
    let (status, v) = send(&state, Some(&owner), Method::POST, "/agentmux/jobs", Some(body)).await;
    assert_eq!(status, StatusCode::CREATED, "{v}");
    let id = created_id(&v);
    state.cron_scheduler.cancel_job(&id);
    assert_eq!(caps_of(&state, &id), json!({ "run_usd": 1.0, "day_usd": 3.0 }));
    assert!(v["notes"].as_array().unwrap().is_empty(), "{v}");
}

/// The ordinary routes serve agents, never the app's window, so a request on
/// them (or one without the host's token) raises no cap.
#[tokio::test(flavor = "multi_thread")]
async fn a_request_without_the_hosts_token_cannot_raise_a_cap() {
    let (state, owner) = state();
    *state.host_ipc.lock().await = Some(crate::server::state::HostIpc { port: 1, token: HOST_TOKEN.into() });
    let body = definition("uid-caps-claude", json!({ "run_usd": 50 }));
    let (status, _) = send(&state, None, Method::POST, "/agentmux/jobs", Some(body.clone())).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "a request with no token is refused");
    let (status, v) = send(&state, Some(&owner), Method::POST, "/agentmux/jobs", Some(body.clone())).await;
    assert_eq!(status, StatusCode::CREATED, "{v}");
    let id = created_id(&v);
    state.cron_scheduler.cancel_job(&id);
    assert_eq!(caps_of(&state, &id)["run_usd"], 5.0, "a create is held to the defaults");

    let (status, v) = send(&state, Some(&owner), Method::PATCH, &format!("/agentmux/jobs/{id}"), Some(json!({ "policy": { "caps": { "run_usd": 80 } } }))).await;
    assert_eq!(status, StatusCode::OK, "{v}");
    assert_eq!(caps_of(&state, &id)["run_usd"], 5.0);

    // A guessed token raises nothing either.
    let create = json!({ "action": "create", "definition": body });
    let (status, _) = call(&state, Method::POST, "/api/v1/host/jobs", &[("X-Host-Token", "guess")], Some(create.clone())).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = call(&state, Method::POST, "/api/v1/host/jobs", &[], Some(create)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let update = json!({ "action": "update", "id": id, "fields": { "policy": { "caps": { "run_usd": 80 } } } });
    let (status, _) = call(&state, Method::POST, "/api/v1/host/jobs", &[], Some(update)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(caps_of(&state, &id)["run_usd"], 5.0);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_operator_raises_a_cap_through_the_host_and_an_agents_edits_keep_it() {
    let (state, owner) = state();
    *state.host_ipc.lock().await = Some(crate::server::state::HostIpc { port: 1, token: HOST_TOKEN.into() });
    let create = json!({ "action": "create", "definition": definition("uid-caps-claude", json!({ "run_usd": 50, "day_usd": 400 })) });
    let (status, v) = host(&state, create).await;
    assert_eq!(status, StatusCode::CREATED, "{v}");
    let id = created_id(&v);
    state.cron_scheduler.cancel_job(&id);
    assert_eq!(caps_of(&state, &id), json!({ "run_usd": 50.0, "day_usd": 400.0 }), "the operator's figures stand");
    assert!(v["notes"].as_array().unwrap().is_empty());

    // An agent that owns the job edits its brief: the raised caps are untouched.
    let mut job = state.mstore.cron_get(&id).unwrap().unwrap();
    (job.created_by_uid, job.owner) = ("uid-caps-owner".into(), "uid-caps-owner".into());
    state.mstore.cron_update_definition(&job).unwrap();
    let edit = json!({ "action": { "kind": "message", "to": "uid-caps-claude", "brief": "check the build twice" } });
    let (status, v) = send(&state, Some(&owner), Method::PATCH, &format!("/agentmux/jobs/{id}"), Some(edit)).await;
    assert_eq!(status, StatusCode::OK, "{v}");
    assert_eq!(caps_of(&state, &id), json!({ "run_usd": 50.0, "day_usd": 400.0 }));

    // The agent asking for more than it had is held to the default.
    let more = json!({ "policy": { "caps": { "run_usd": 99, "day_usd": 400 } } });
    let (status, v) = send(&state, Some(&owner), Method::PATCH, &format!("/agentmux/jobs/{id}"), Some(more)).await;
    assert_eq!(status, StatusCode::OK, "{v}");
    assert_eq!(caps_of(&state, &id), json!({ "run_usd": 5.0, "day_usd": 400.0 }));
    assert_eq!(v["notes"].as_array().unwrap().len(), 1);

    // The operator raises it again, through the host.
    let update = json!({ "action": "update", "id": id, "fields": { "policy": { "caps": { "run_usd": 80, "day_usd": 400 } } } });
    let (status, v) = host(&state, update).await;
    assert_eq!(status, StatusCode::OK, "{v}");
    assert_eq!(caps_of(&state, &id), json!({ "run_usd": 80.0, "day_usd": 400.0 }));
}

#[tokio::test(flavor = "multi_thread")]
async fn settings_move_the_defaults_an_agent_is_held_to() {
    let (state, owner) = state();
    let mut settings = state.config_watcher.get_settings();
    settings.jobs_cap_run_usd = Some(2.0);
    settings.jobs_cap_messages_day = Some(3);
    state.config_watcher.update_settings(settings);
    let body = definition("uid-caps-claude", json!({ "run_usd": 3, "messages_per_day": 10 }));
    let (status, v) = send(&state, Some(&owner), Method::POST, "/agentmux/jobs", Some(body)).await;
    assert_eq!(status, StatusCode::CREATED, "{v}");
    let id = created_id(&v);
    state.cron_scheduler.cancel_job(&id);
    assert_eq!(caps_of(&state, &id), json!({ "run_usd": 2.0, "messages_per_day": 3 }));
}

// ── a provider that reports no cost ─────────────────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn a_job_on_a_provider_with_no_cost_needs_the_operators_confirmation() {
    let (state, owner) = state();
    *state.host_ipc.lock().await = Some(crate::server::state::HostIpc { port: 1, token: HOST_TOKEN.into() });
    let body = definition("uid-caps-codex", json!({}));

    // An agent can't confirm it.
    let (status, v) = send(&state, Some(&owner), Method::POST, "/agentmux/jobs", Some(body.clone())).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{v}");
    let why = v["error"].as_str().unwrap();
    assert!(why.contains("codex") && why.contains("doesn't report what a run costs") && why.contains("operator"), "{why}");
    let (status, _) = send(&state, None, Method::POST, "/agentmux/jobs", Some(body.clone())).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "nor a request without the host's token");
    assert!(state.mstore.cron_list().unwrap().is_empty());

    // The host, without the confirmation, is told what to confirm.
    let create = json!({ "action": "create", "definition": body });
    let (status, v) = host(&state, create.clone()).await;
    assert_eq!(status, StatusCode::CONFLICT, "{v}");
    assert_eq!((v["needs_confirmation"].as_str(), v["provider"].as_str()), (Some("no_cost"), Some("codex")));
    assert!(v["error"].as_str().unwrap().contains("confirm_no_cost"));
    assert!(state.mstore.cron_list().unwrap().is_empty());

    // Confirmed: created, with a timeout, since it is all that limits the job.
    let mut confirmed = create;
    confirmed["confirm_no_cost"] = json!(true);
    let (status, v) = host(&state, confirmed).await;
    assert_eq!(status, StatusCode::CREATED, "{v}");
    let id = created_id(&v);
    state.cron_scheduler.cancel_job(&id);
    assert_eq!(state.mstore.cron_get(&id).unwrap().unwrap().policy.timeout_minutes, Some(60));
    assert!(v["notes"][0].as_str().unwrap().contains("timeout_minutes"), "{v}");

    // The job is marked for the tab.
    let job = state.mstore.cron_get(&id).unwrap().unwrap();
    assert_eq!(super::no_cost_provider(&state, &job).as_deref(), Some("codex"));

    // Its owner may still change the brief (the same agent), not point it at another no-cost agent.
    let mut owned = job.clone();
    (owned.created_by_uid, owned.owner) = ("uid-caps-owner".into(), "uid-caps-owner".into());
    state.mstore.cron_update_definition(&owned).unwrap();
    let edit = json!({ "action": { "kind": "message", "to": "uid-caps-codex", "brief": "check it again" } });
    let (status, v) = send(&state, Some(&owner), Method::PATCH, &format!("/agentmux/jobs/{id}"), Some(edit)).await;
    assert_eq!(status, StatusCode::OK, "{v}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_job_on_a_provider_that_reports_cost_needs_no_confirmation_and_no_timeout() {
    let (state, owner) = state();
    let (status, v) = send(&state, Some(&owner), Method::POST, "/agentmux/jobs", Some(definition("uid-caps-claude", json!({})))).await;
    assert_eq!(status, StatusCode::CREATED, "{v}");
    let id = created_id(&v);
    state.cron_scheduler.cancel_job(&id);
    let job = state.mstore.cron_get(&id).unwrap().unwrap();
    assert_eq!(job.policy.timeout_minutes, None);
    assert_eq!(super::no_cost_provider(&state, &job), None);
}

/// The drone's own save fills in the timeout the job routes would: only for a drone of one step to an agent whose runs
/// report no cost, and without making the trigger look changed.
#[tokio::test(flavor = "multi_thread")]
async fn a_drones_trigger_on_a_provider_with_no_cost_is_saved_with_a_timeout() {
    use crate::drone::types::{DroneDefinition, DroneGraph, DroneTrigger};
    let (state, _) = state();
    let graph_to = |to: &str| {
        crate::drone::types::one_step_graph(&crate::backend::storage::cron::CronJob { target: to.to_string(), prompt: "go".to_string(), ..Default::default() })
    };
    let drone = |graph: DroneGraph| DroneDefinition {
        id: String::new(),
        name: "Nightly".to_string(),
        description: String::new(),
        graph,
        viewport: Default::default(),
        triggers: Some(vec![DroneTrigger {
            name: "nightly".into(),
            kind: "cron".into(),
            cron: "0 2 * * *".into(),
            tz: "UTC".into(),
            enabled: true,
            ..Default::default()
        }]),
        created_at: 0,
        updated_at: 0,
    };
    let save = |def: DroneDefinition| crate::server::drone_handlers::upsert_drone(&state, def).unwrap();
    let timeout = |def: &DroneDefinition| def.triggers()[0].policy.timeout_minutes;

    assert_eq!(timeout(&save(drone(graph_to("uid-caps-claude")))), None);
    let mut own_shape = graph_to("uid-caps-codex");
    own_shape.nodes.iter_mut().find(|n| n.id == "act").unwrap().id = "n1".to_string();
    own_shape.edges.clear();
    assert_eq!(timeout(&save(drone(own_shape))), None, "a timeout bounds no other shape's spending");

    let saved = save(drone(graph_to("uid-caps-codex")));
    assert_eq!(timeout(&saved), Some(60));
    let mut again = saved.clone();
    let trigger = &mut again.triggers.as_mut().unwrap()[0];
    trigger.policy.timeout_minutes = None;
    trigger.last_written_by = "someone".to_string();
    let after = save(again);
    assert_eq!(timeout(&after), Some(60));
    assert_eq!(after.triggers()[0].last_written_by, "someone", "not counted as a change of definition");
}

/// Saving a trigger off and resuming it through Schedule is turning it on: held to the same rule.
#[tokio::test(flavor = "multi_thread")]
async fn an_agent_cannot_resume_a_drone_trigger_that_messages_a_provider_with_no_cost() {
    let (state, owner) = state();
    for (target, expected) in [("uid-caps-codex", StatusCode::BAD_REQUEST), ("uid-caps-claude", StatusCode::OK)] {
        let graph = crate::drone::types::one_step_graph(&crate::backend::storage::cron::CronJob {
            target: target.to_string(),
            prompt: "go".to_string(),
            ..Default::default()
        });
        // Off: a trigger is on unless it says otherwise, and one already on is not being turned on.
        let trigger = crate::drone::types::DroneTrigger { name: "nightly".into(), enabled: false, kind: "cron".into(), cron: "0 2 * * *".into(), tz: "UTC".into(), ..Default::default() };
        let drone = crate::drone::types::DroneDefinition {
            id: String::new(),
            name: format!("To {target}"),
            description: String::new(),
            graph,
            viewport: Default::default(),
            triggers: Some(vec![trigger]),
            created_at: 0,
            updated_at: 0,
        };
        let saved = crate::server::drone_handlers::upsert_drone_as(&state, drone, "agent:caps-owner").unwrap();
        let id = saved.triggers()[0].id.clone();

        let (status, v) = send(&state, Some(&owner), Method::PATCH, &format!("/agentmux/jobs/{id}"), Some(json!({ "action": "resume" }))).await;

        assert_eq!(status, expected, "{target}: {v}");
        if expected == StatusCode::BAD_REQUEST {
            let error = v["error"].as_str().unwrap_or("");
            assert!(error.contains("press Resume on this trigger"), "{error}");
            assert!(!error.contains("create it from the drone's When to run editor"), "{error}");
        }
        state.cron_scheduler.cancel_job(&id);
    }
}

/// The other way to turn a trigger on, an edit that says `enabled`, is held to the same rule; and the person can turn on
/// the trigger an agent saved off for them.
#[tokio::test(flavor = "multi_thread")]
async fn a_saved_off_drone_trigger_is_turned_on_by_the_person_and_not_by_an_agents_edit() {
    let (state, owner) = state();
    let saved_off = |target: &str, name: &str, by: &str| {
        let graph = crate::drone::types::one_step_graph(&crate::backend::storage::cron::CronJob {
            target: target.to_string(),
            prompt: "go".to_string(),
            ..Default::default()
        });
        let trigger = crate::drone::types::DroneTrigger { name: "nightly".into(), enabled: false, kind: "cron".into(), cron: "0 2 * * *".into(), tz: "UTC".into(), ..Default::default() };
        let drone = crate::drone::types::DroneDefinition {
            id: String::new(),
            name: name.to_string(),
            description: String::new(),
            graph,
            viewport: Default::default(),
            triggers: Some(vec![trigger]),
            created_at: 0,
            updated_at: 0,
        };
        crate::server::drone_handlers::upsert_drone_as(&state, drone, by).unwrap().triggers()[0].id.clone()
    };

    for (target, expected) in [("uid-caps-codex", StatusCode::FORBIDDEN), ("uid-caps-claude", StatusCode::OK)] {
        let id = saved_off(target, &format!("Edit {target}"), "agent:caps-owner");
        let (status, v) = send(&state, Some(&owner), Method::PATCH, &format!("/agentmux/jobs/{id}"), Some(json!({ "enabled": true }))).await;
        assert_eq!(status, expected, "{target}: {v}");
        if expected == StatusCode::FORBIDDEN {
            let error = v["error"].as_str().unwrap_or("");
            assert!(error.contains("press Resume on this trigger"), "{error}");
            assert!(!error.contains("create it from the drone's When to run editor"), "{error}");
        }
        state.cron_scheduler.cancel_job(&id);
    }

    let person = crate::server::job_caps::Origin { from_host: true, confirm_turn_on: true, ..Default::default() };
    // Whoever saved it off, an agent's Resume is refused and the person's is not.
    for (name, by) in [("Person", "agent:caps-owner"), ("Own", crate::backend::jobs::BY_OPERATOR)] {
        let id = saved_off("uid-caps-codex", name, by);
        let (status, v) = send(&state, Some(&owner), Method::PATCH, &format!("/agentmux/jobs/{id}"), Some(json!({ "action": "resume" }))).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{by}: {v}");
        let error = v["error"].as_str().unwrap_or("");
        assert!(error.contains("press Resume on this trigger"), "{by}: {error}");
        assert!(!error.contains("create it from the drone's When to run editor"), "{by}: {error}");
        let (status, v) = crate::server::cron::patch_job(&state, None, &id, json!({ "action": "resume" }), person);
        assert_eq!(status, StatusCode::OK, "{by}: {}", v.0);
        state.cron_scheduler.cancel_job(&id);
    }
}

/// A scheduled prompt is stored as a one-step drone. It is weighed as the message it sends: its target's account, and
/// the messages-a-day limit.
#[tokio::test(flavor = "multi_thread")]
async fn a_one_step_drone_is_weighed_as_the_message_it_sends() {
    let (state, token) = state();
    // What turns a prompt into a one-step drone, as in cron_tests.
    crate::drone::host::install(&state);
    crate::server::job_actions::install(&state);
    let mut block = crate::backend::obj::Block {
        oid: "b-caps-claude".to_string(),
        meta: serde_json::from_value(json!({ "view": "agent", "agentId": "uid-caps-claude", "agent:run_account": "acct-caps" })).unwrap(),
        ..Default::default()
    };
    state.mstore.insert(&mut block).unwrap();
    state.reactive_handler.register_agent_full("caps-claude", "b-caps-claude", None, 0, None, Some("uid-caps-claude"), "test.caps").unwrap();

    let (status, v) = send(&state, Some(&token), Method::POST, "/agentmux/jobs", Some(definition("uid-caps-claude", json!({})))).await;
    assert_eq!(status, StatusCode::CREATED, "{v}");
    let id = created_id(&v);
    state.cron_scheduler.cancel_job(&id);
    let job = state.mstore.cron_get(&id).unwrap().unwrap();
    assert_eq!(job.action_kind, "drone", "a prompt is stored as a one-step drone");

    let target = super::target_of(&state, &job);
    assert!(target.sends_to_another);
    assert_eq!((target.account.as_str(), target.provider.as_str()), ("acct-caps", "claude"));

    let (status, v) = send(&state, Some(&token), Method::POST, "/agentmux/jobs", Some(definition("uid-caps-owner", json!({})))).await;
    assert_eq!(status, StatusCode::CREATED, "{v}");
    let id = created_id(&v);
    state.cron_scheduler.cancel_job(&id);
    let own = state.mstore.cron_get(&id).unwrap().unwrap();
    assert!(!super::target_of(&state, &own).sends_to_another, "a prompt to itself is not counted");
}

/// A job that runs on another machine uses that machine's agent and account: the drone of its name here is not weighed.
#[tokio::test(flavor = "multi_thread")]
async fn a_drone_job_that_runs_on_another_machine_is_not_weighed_as_the_drone_here() {
    let (state, _) = state();
    crate::drone::host::install(&state);
    crate::server::job_actions::install(&state);
    *state.host_ipc.lock().await = Some(crate::server::state::HostIpc { port: 1, token: HOST_TOKEN.into() });
    let create = json!({ "action": "create", "definition": definition("uid-caps-codex", json!({})), "confirm_no_cost": true });
    let (status, v) = host(&state, create).await;
    assert_eq!(status, StatusCode::CREATED, "{v}");
    let id = created_id(&v);
    state.cron_scheduler.cancel_job(&id);
    let mut job = state.mstore.cron_get(&id).unwrap().unwrap();
    assert_eq!(super::no_cost_provider(&state, &job).as_deref(), Some("codex"), "here it is the drone's agent");

    job.action["run_on"] = json!({ "host": "elsewhere" });
    assert_eq!(super::no_cost_provider(&state, &job), None);
    let target = super::target_of(&state, &job);
    assert_eq!((target.account.as_str(), target.provider.as_str(), target.sends_to_another), ("", "", false));
}
