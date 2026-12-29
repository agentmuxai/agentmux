// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The `Supervisor` tool through its handler: who may read and set what, and that every refusal names its reason.

use super::*;
use crate::backend::storage::supervisor_log::SupervisorLogRow;
use crate::sagas::park_agents_tests::{seed_agent_block, seed_workspace};
use crate::server::tests::test_state;

async fn call(state: &AppState, caller: Option<&str>, body: Value) -> (StatusCode, Value) {
    let caller = caller.map(|uid| Extension(Caller::Agent { uid: uid.to_string() }));
    let resp = handle_agent_supervisor(State(state.clone()), caller, Json(body)).await;
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

/// `worker` is a spawned worker of `lead`.
fn make_worker(state: &AppState, worker: &str, lead: &str) {
    state
        .mstore
        .agent_content_set(&crate::backend::storage::store::AgentContent {
            agent_id: worker.to_string(),
            content_type: crate::backend::agent_seat::WORKER_OF_CONTENT.into(),
            content: json!({ "agent": lead, "id": lead }).to_string(),
            updated_at: 1,
        })
        .unwrap();
}

/// A lead, its worker, and a third agent that leads neither.
async fn team(state: &AppState, tag: &str) -> (String, String, String) {
    let (_ws, tabs) = seed_workspace(state, 1).await;
    let (lead, worker, other) = (format!("sv-lead-{tag}"), format!("sv-worker-{tag}"), format!("sv-other-{tag}"));
    for id in [&lead, &worker, &other] {
        seed_agent_block(state, &tabs[0], id).await;
    }
    make_worker(state, &worker, &lead);
    (lead, worker, other)
}

fn error_of(body: &Value) -> &str {
    body["error"].as_str().unwrap_or_default()
}

#[tokio::test]
async fn a_request_with_no_agent_token_is_refused_and_so_is_an_unknown_action() {
    let state = test_state();
    let (status, body) = call(&state, None, json!({ "action": "status" })).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
    let (_lead, worker, _other) = team(&state, "a").await;
    let (status, body) = call(&state, Some(&worker), json!({ "action": "restart" })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(error_of(&body).contains("use status, set_mode, decisions, mute, limits"), "{body}");
}

#[tokio::test]
async fn the_fleets_defaults_are_the_persons_and_are_not_set_from_here() {
    let state = test_state();
    let (_lead, worker, _other) = team(&state, "b").await;
    let (status, body) = call(&state, Some(&worker), json!({ "action": "default", "mode": "drive" })).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert!(error_of(&body).contains("PERSON_ONLY"), "{body}");
}

#[tokio::test]
async fn an_agent_reads_its_own_status_and_its_lead_reads_its_workers_but_no_other_agent_does() {
    let state = test_state();
    let (lead, worker, other) = team(&state, "c").await;
    let (status, body) = call(&state, Some(&worker), json!({ "action": "status" })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["agent_id"], worker);
    assert_eq!(body["fleet"]["daily_cap"], 2000, "the fleet's caps are shown");
    assert_eq!(body["fleet"]["daily_cap_per_agent"], 200);
    let (status, body) = call(&state, Some(&lead), json!({ "action": "status", "agent": worker })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["agent_id"], worker);
    let (status, body) = call(&state, Some(&other), json!({ "action": "status", "agent": worker })).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert!(error_of(&body).contains("NOT_ITS_LEAD"), "{body}");
}

#[tokio::test]
async fn the_decision_log_is_the_agents_and_its_leads_newest_first() {
    let state = test_state();
    let (lead, worker, other) = team(&state, "d").await;
    for (at_ms, outcome) in [(1_000, "sent"), (2_000, "blocked")] {
        let row = SupervisorLogRow { at_ms, agent_id: worker.clone(), block_id: "b".into(), mode: "steady".into(), outcome: outcome.into(), reason: "why".into(), runner: "claude-haiku".into(), ..Default::default() };
        state.mstore.supervisor_log_add(&row).unwrap();
    }
    let (status, body) = call(&state, Some(&lead), json!({ "action": "decisions", "agent": worker })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let outcomes: Vec<&str> = body["decisions"].as_array().unwrap().iter().filter_map(|d| d["outcome"].as_str()).collect();
    assert_eq!(outcomes, ["blocked", "sent"]);
    assert_eq!(body["decisions"][0]["judge"], "claude-haiku");
    let (_, body) = call(&state, Some(&worker), json!({ "action": "decisions", "limit": 1, "since_ms": 1_500 })).await;
    assert_eq!(body["count"], 1, "{body}");
    let (status, _) = call(&state, Some(&other), json!({ "action": "decisions", "agent": worker })).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn health_counts_the_last_day_for_the_agents_a_lead_leads_and_not_for_other_agents() {
    let state = test_state();
    let (lead, worker, other) = team(&state, "h").await;
    let now = agentmux_common::time::now_ms_u64() as i64;
    for (at_ms, outcome, verdict) in [(now - 1_000, "sent", "continue"), (now - 2_000, "no_verdict", ""), (now - 3_000, "waited", "waiting"), (now - 3 * 24 * 3_600_000, "no_verdict", "")] {
        let row = SupervisorLogRow { at_ms, agent_id: worker.clone(), block_id: "b".into(), mode: "steady".into(), outcome: outcome.into(), verdict: verdict.into(), ..Default::default() };
        state.mstore.supervisor_log_add(&row).unwrap();
    }
    let (status, body) = call(&state, Some(&lead), json!({ "action": "health" })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["fleet"]["judged"], 3, "the one from three days ago is outside the window: {body}");
    assert_eq!(body["fleet"]["no_verdict"], 1);
    assert_eq!(body["healthy"], false, "a third of the turns were not judged");
    assert_eq!(body["agents"].as_array().unwrap().len(), 1);
    let (status, body) = call(&state, Some(&other), json!({ "action": "health" })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["agents"].as_array().unwrap().len(), 0, "an agent that leads nobody sees none of them: {body}");
    assert_eq!(body["fleet"]["judged"], 0);
}

#[tokio::test]
async fn a_bad_mode_a_bad_time_and_a_bad_limit_are_refused_before_anything_is_touched() {
    let state = test_state();
    let (lead, worker, _other) = team(&state, "e").await;
    let (status, body) = call(&state, Some(&worker), json!({ "action": "set_mode", "mode": "turbo" })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(error_of(&body).contains("not off, steady or drive"), "{body}");
    let (status, body) = call(&state, Some(&lead), json!({ "action": "mute", "agent": worker, "minutes": 241 })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(error_of(&body).contains("240"), "{body}");
    let (status, body) = call(&state, Some(&lead), json!({ "action": "mute", "agent": worker })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let (status, body) = call(&state, Some(&lead), json!({ "action": "limits", "agent": worker, "continuations": 500 })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(error_of(&body).contains("continuations"), "{body}");
    let (status, body) = call(&state, Some(&lead), json!({ "action": "limits", "agent": worker })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
}

#[tokio::test]
async fn limits_are_for_the_lead_alone_and_never_the_agent_itself_or_a_stranger() {
    let state = test_state();
    let (_lead, worker, other) = team(&state, "f").await;
    for caller in [&worker, &other] {
        let (status, body) = call(&state, Some(caller), json!({ "action": "limits", "agent": worker, "continuations": 3 })).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
        assert!(error_of(&body).contains("NOT_ITS_LEAD"), "{body}");
    }
}

#[tokio::test]
async fn a_stranger_cannot_mute_or_set_the_mode_of_an_agent_it_does_not_lead() {
    let state = test_state();
    let (_lead, worker, other) = team(&state, "g").await;
    let (status, body) = call(&state, Some(&other), json!({ "action": "mute", "agent": worker, "minutes": 10 })).await;
    assert_eq!((status, error_of(&body).contains("NOT_ITS_LEAD")), (StatusCode::FORBIDDEN, true), "{body}");
    let (status, body) = call(&state, Some(&other), json!({ "action": "set_mode", "agent": worker, "mode": "drive" })).await;
    assert_eq!((status, error_of(&body).contains("NOT_ITS_LEAD")), (StatusCode::FORBIDDEN, true), "{body}");
}

/// The audit entries (action, success, text) the agent `uid` left through the Supervisor tool.
fn audited(state: &AppState, uid: &str) -> Vec<(String, bool, String)> {
    state
        .reactive_handler
        .get_audit_log(5000)
        .into_iter()
        .filter(|e| e.reason.as_deref().is_some_and(|r| r.contains(&format!("(uid {uid})"))))
        .filter_map(|e| Some((e.outcome.filter(|o| o.starts_with("supervisor_"))?, e.success, e.reason.unwrap_or_default())))
        .collect()
}

#[tokio::test]
async fn every_call_of_an_identified_agent_is_audited_once_a_read_and_an_early_refusal_included() {
    let state = test_state();
    let (_lead, worker, other) = team(&state, "i").await;
    let _ = call(&state, Some(&worker), json!({ "action": "status" })).await;
    let _ = call(&state, Some(&worker), json!({ "action": "decisions" })).await;
    let _ = call(&state, Some(&worker), json!({ "action": "health" })).await;
    let _ = call(&state, Some(&worker), json!({ "action": "default", "mode": "drive" })).await;
    let _ = call(&state, Some(&worker), json!({ "action": "set_mode", "mode": "turbo" })).await;
    let _ = call(&state, Some(&worker), json!({ "action": "restart" })).await;
    let _ = call(&state, Some(&other), json!({ "action": "mute", "agent": worker, "minutes": 10 })).await;

    let mine: Vec<(String, bool)> = audited(&state, &worker).into_iter().map(|(a, ok, _)| (a, ok)).collect();
    let expected = [("supervisor_status", true), ("supervisor_decisions", true), ("supervisor_health", true), ("supervisor_default", false), ("supervisor_set_mode", false), ("supervisor_unknown", false)];
    for want in expected {
        assert_eq!(mine.iter().filter(|(a, ok)| (a.as_str(), *ok) == want).count(), 1, "{want:?} once in {mine:?}");
    }
    assert_eq!(mine.len(), expected.len(), "nothing twice: {mine:?}");

    let theirs = audited(&state, &other);
    assert_eq!(theirs.len(), 1, "{theirs:?}");
    assert_eq!((theirs[0].0.as_str(), theirs[0].1), ("supervisor_mute", false), "a refusal by rank is audited as the caller");
    assert!(theirs[0].2.contains("refused"), "{theirs:?}");
}

#[tokio::test]
async fn a_change_is_audited_once_by_the_one_place_that_audits() {
    let state = test_state();
    let (lead, worker, _other) = team(&state, "j").await;
    let _ = call(&state, Some(&lead), json!({ "action": "limits", "agent": worker, "continuations": 3 })).await;
    let rows = audited(&state, &lead);
    assert_eq!(rows.iter().filter(|(a, _, _)| a == "supervisor_limits").count(), 1, "{rows:?}");
}

#[tokio::test]
async fn an_agent_with_no_lead_does_not_turn_on_its_own_supervisor_but_may_turn_it_off() {
    let state = test_state();
    let (_lead, worker, other) = team(&state, "k").await;
    let (status, body) = call(&state, Some(&other), json!({ "action": "set_mode", "mode": "steady" })).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert!(error_of(&body).contains("NO_LEAD"), "{body}");
    let (status, body) = call(&state, Some(&other), json!({ "action": "set_mode", "mode": "drive" })).await;
    assert_eq!((status, error_of(&body).contains("NO_LEAD")), (StatusCode::FORBIDDEN, true), "{body}");
    let (status, body) = call(&state, Some(&other), json!({ "action": "set_mode", "mode": "off" })).await;
    assert!(!error_of(&body).contains("NO_LEAD"), "turning it off is its own to do ({status}): {body}");
    let (status, body) = call(&state, Some(&other), json!({ "action": "status" })).await;
    assert_eq!(status, StatusCode::OK, "reads stay self-service: {body}");
    // A spawned worker has its spawner as its lead: it is not stopped by this check.
    let (_, body) = call(&state, Some(&worker), json!({ "action": "set_mode", "mode": "steady" })).await;
    assert!(!error_of(&body).contains("NO_LEAD"), "{body}");
}

#[tokio::test]
async fn an_initiative_is_written_at_the_callers_rank_and_a_lower_rank_cannot_change_it() {
    let state = test_state();
    let (lead, worker, other) = team(&state, "aims").await;
    let add = |name: &str| json!({ "action": "initiative_add", "name": name, "aim": "It stays green." });

    let (status, body) = call(&state, Some(&worker), add("Own aim")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["initiative"]["set_by"], "self", "{body}");
    let id = body["initiative"]["id"].as_str().unwrap().to_string();

    let change = |to: &str| json!({ "action": "initiative_set", "agent": worker, "id": id, "state": to });
    let (status, body) = call(&state, Some(&lead), change("paused")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = call(&state, Some(&worker), change("ended")).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert!(error_of(&body).contains("SET_BY_HIGHER"), "{body}");

    let (status, body) = call(&state, Some(&other), json!({ "action": "initiatives", "agent": worker })).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert!(error_of(&body).contains("NOT_ITS_LEAD"), "{body}");
    let (status, body) = call(&state, Some(&worker), json!({ "action": "initiative_set", "id": "none", "state": "ended" })).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    let (status, body) = call(&state, Some(&lead), json!({ "action": "initiatives", "agent": worker })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["initiatives"][0]["state"], "paused", "{body}");
}
