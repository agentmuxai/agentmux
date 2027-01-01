// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A seat lead, and the super seat, can search another agent's recorded history while that agent
//! is stopped, including after it is handed over. Anyone else is refused before a session is read.
//! These plant a folder session only, which is not that record, so a lead does not receive it.

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use serde_json::{json, Value};
use tower::ServiceExt;

use crate::backend::history::{
    claude_adapter::ClaudeHistoryAdapter, index::SessionIndex, HistoryService,
};
use crate::backend::storage::agents::test_agent_def;
use crate::backend::storage::AgentDefinition;
use crate::registry::{AgentSeat, DefinitionStore, Handover};
use crate::server::routes::build_router;
use crate::server::tests::{test_state, M4_ACTOR_COUNTERS};
use crate::server::AppState;

use super::HISTORY_SEARCH_OTHER_AGENT;

struct World {
    state: AppState,
    _keep: tempfile::TempDir,
    _shared: tempfile::TempDir,
    lead_token: String,
    owner_token: String,
    stranger_token: String,
    /// An agent that leads a different worker, not the owner.
    other_lead_token: String,
    super_token: String,
    lead_id: String,
    id: String,
    slug: String,
    phrase: String,
}

fn seated() -> (AppState, tempfile::TempDir) {
    let state = test_state();
    let dir = tempfile::tempdir().unwrap();
    state.mstore.set_def_registry(Arc::new(
        DefinitionStore::open(dir.path().join("definitions")).unwrap(),
    ));
    (state, dir)
}

fn agent(state: &AppState, cwd: &str) -> AgentDefinition {
    let id = uuid::Uuid::new_v4().simple().to_string();
    let mut def = test_agent_def(&id, &id, "claude", "agent", 1, "");
    def.working_directory = cwd.to_string();
    state.mstore.agent_def_insert(&mut def).unwrap();
    state.mstore.agent_def_get(&id).unwrap().unwrap()
}

/// A Claude session under `cwd`, never a running agent. The folder name is the path with `/` written as `-`.
fn plant(shared: &std::path::Path, cwd: &str, phrase: &str) {
    let project = shared
        .join("identities")
        .join("acct")
        .join("claude")
        .join("projects")
        .join(cwd.replace('/', "-"));
    std::fs::create_dir_all(&project).unwrap();
    let line = format!(
        r#"{{"type":"user","message":{{"role":"user","content":"{phrase}"}},"timestamp":"2026-09-24T10:00:00Z","cwd":"{cwd}","sessionId":"sess"}}"#
    );
    std::fs::write(project.join("sess.jsonl"), format!("{line}\n")).unwrap();
}

fn world() -> World {
    let (mut state, keep) = seated();
    let shared = tempfile::tempdir().unwrap();
    let phrase = format!("ph{}", uuid::Uuid::new_v4().simple());
    let cwd = format!("/work/hs{}", uuid::Uuid::new_v4().simple());
    state.history_service = Arc::new(HistoryService::from_index(SessionIndex::new(vec![
        Box::new(ClaudeHistoryAdapter::with_roots(
            None,
            Some(shared.path().to_path_buf()),
            None,
        )),
    ])));
    plant(shared.path(), &cwd, &phrase);
    let owner = agent(&state, &cwd);
    let lead = agent(&state, "/work/lead");
    let stranger = agent(&state, "/work/stranger");
    let holder = agent(&state, "/work/super");
    let other_lead = agent(&state, "/work/other-lead");
    let other_worker = agent(&state, "/work/other-worker");
    let other_seat = AgentSeat {
        role: "worker".into(),
        lead: Some(other_lead.id.clone()),
        ..AgentSeat::default()
    };
    state
        .mstore
        .agent_seat_set(&other_worker.id, Some(&other_seat))
        .unwrap();
    let worker = AgentSeat {
        role: "worker".into(),
        lead: Some(lead.id.clone()),
        ..AgentSeat::default()
    };
    let super_seat = AgentSeat {
        role: "super".into(),
        ..AgentSeat::default()
    };
    state
        .mstore
        .agent_seat_set(&owner.id, Some(&worker))
        .unwrap();
    state
        .mstore
        .agent_seat_set(&holder.id, Some(&super_seat))
        .unwrap();
    state.mstore.attach_token_index().unwrap();
    World {
        lead_token: state.mstore.agent_token_ensure(&lead.id).unwrap(),
        owner_token: state.mstore.agent_token_ensure(&owner.id).unwrap(),
        stranger_token: state.mstore.agent_token_ensure(&stranger.id).unwrap(),
        other_lead_token: state.mstore.agent_token_ensure(&other_lead.id).unwrap(),
        super_token: state.mstore.agent_token_ensure(&holder.id).unwrap(),
        lead_id: lead.id.clone(),
        id: owner.id,
        slug: owner.slug,
        phrase,
        state,
        _keep: keep,
        _shared: shared,
    }
}

async fn search(state: &AppState, token: &str, query: &str) -> (StatusCode, Value) {
    let req = Request::builder()
        .method(Method::GET)
        .uri(format!("/agentmux/reactive/history/search?{query}"))
        .header("X-AuthKey", "test-secret-key")
        .header("X-Agent-Token", token)
        .body(Body::empty())
        .unwrap();
    let resp = build_router(state.clone()).oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

fn found(body: &Value, phrase: &str) -> bool {
    body["hits"].as_array().is_some_and(|hits| {
        hits.iter()
            .any(|hit| hit["snippet"].as_str().unwrap_or("").contains(phrase))
    })
}

#[tokio::test]
async fn a_lead_searches_a_stopped_agent_and_a_shared_folder_stays_out() {
    let _counters = M4_ACTOR_COUNTERS.lock().await;
    let world = world();
    // Naming its own slug still reads its own row, including a folder session. The slug is not resolved.
    let (status, body) = search(
        &world.state,
        &world.owner_token,
        &format!("agent={}&query={}", world.slug, world.phrase),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(found(&body, &world.phrase), "{body}");

    let (status, body) = search(
        &world.state,
        &world.lead_token,
        &format!(
            "agent={}&query={}&include_inferred=true",
            world.slug, world.phrase
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(
        !body.to_string().contains(&world.phrase),
        "a shared folder is not the stopped agent's record: {body}"
    );
    assert_eq!(body["inferred_sessions_excluded"], json!(1), "{body}");
}

#[tokio::test]
async fn an_agent_with_no_lead_relation_is_refused_and_learns_nothing() {
    let _counters = M4_ACTOR_COUNTERS.lock().await;
    let world = world();
    let (status, body) = search(
        &world.state,
        &world.stranger_token,
        &format!("agent={}&query={}", world.slug, world.phrase),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(body["error"], json!(HISTORY_SEARCH_OTHER_AGENT), "{body}");
    assert!(!body.to_string().contains(&world.phrase), "{body}");
}

#[tokio::test]
async fn a_handed_over_agent_stays_searchable_by_its_lead() {
    let _counters = M4_ACTOR_COUNTERS.lock().await;
    let world = world();
    let mark = Handover {
        state: Handover::HANDED_OVER.to_string(),
        to: "another computer".into(),
        at_ms: 1,
        manifest_hash: String::new(),
    };
    world
        .state
        .mstore
        .agent_handover_set(&world.id, Some(&mark))
        .unwrap();

    let (status, body) = search(
        &world.state,
        &world.lead_token,
        &format!(
            "agent={}&query={}&include_inferred=true",
            world.id, world.phrase
        ),
    )
    .await;

    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(
        !body.to_string().contains(&world.phrase),
        "a handed-over agent stays searchable, and a shared folder stays out: {body}"
    );
    assert!(
        world
            .state
            .mstore
            .agent_handover_get(&world.id)
            .unwrap()
            .is_some(),
        "the search does not clear the mark"
    );
}

#[tokio::test]
async fn a_search_that_names_nobody_reads_the_callers_own_history() {
    let _counters = M4_ACTOR_COUNTERS.lock().await;
    let world = world();
    let (status, body) = search(
        &world.state,
        &world.owner_token,
        &format!("query={}", world.phrase),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(found(&body, &world.phrase), "{body}");
}

#[tokio::test]
async fn a_shared_slug_still_reads_the_callers_own_history() {
    let _counters = M4_ACTOR_COUNTERS.lock().await;
    let world = world();
    let other_id = uuid::Uuid::new_v4().simple().to_string();
    let mut other = test_agent_def(&other_id, "other", "claude", "agent", 1, "");
    other.slug = world.slug.clone();
    world.state.mstore.agent_def_insert(&mut other).unwrap();

    let (status, body) = search(
        &world.state,
        &world.owner_token,
        &format!("agent={}&query={}", world.slug, world.phrase),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(
        found(&body, &world.phrase),
        "a slug another row also has still reads the caller: {body}"
    );

    let (by_id, id_body) = search(
        &world.state,
        &world.lead_token,
        &format!("agent={}&query={}", world.id, world.phrase),
    )
    .await;
    assert_eq!(by_id, StatusCode::OK, "{id_body}");
    assert!(
        !id_body.to_string().contains(&world.phrase),
        "the lead's search by id still leaves the shared folder out: {id_body}"
    );
}

#[tokio::test]
async fn the_super_seat_searches_a_stopped_agent_and_a_shared_folder_stays_out() {
    let _counters = M4_ACTOR_COUNTERS.lock().await;
    let world = world();
    let (status, body) = search(
        &world.state,
        &world.super_token,
        &format!(
            "agent={}&query={}&include_inferred=true",
            world.slug, world.phrase
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(
        !body.to_string().contains(&world.phrase),
        "the super seat does not read a shared folder: {body}"
    );
    assert_eq!(body["inferred_sessions_excluded"], json!(1), "{body}");
}

#[tokio::test]
async fn the_lead_of_a_different_agent_is_refused() {
    let _counters = M4_ACTOR_COUNTERS.lock().await;
    let world = world();
    let (status, body) = search(
        &world.state,
        &world.other_lead_token,
        &format!("agent={}&query={}", world.slug, world.phrase),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(body["error"], json!(HISTORY_SEARCH_OTHER_AGENT), "{body}");
    assert!(!body.to_string().contains(&world.phrase), "{body}");
}

/// The Audit rows of searches for `phrase`: who searched, whose history, and whether it went ahead.
fn audit_rows(phrase: &str) -> Vec<(Option<String>, String, bool, Option<String>)> {
    crate::backend::reactive::get_global_handler()
        .get_audit_log(5000)
        .into_iter()
        .filter(|e| e.outcome.as_deref() == Some("history.search") && e.reason.as_deref().is_some_and(|r| r.contains(phrase)))
        .map(|e| (e.source_agent, e.target_agent, e.success, e.error_message))
        .collect()
}

#[tokio::test]
async fn a_search_of_another_agent_is_recorded_and_so_is_a_refusal_but_not_a_search_of_oneself() {
    let _counters = M4_ACTOR_COUNTERS.lock().await;
    let world = world();
    let query = format!("agent={}&query={}", world.slug, world.phrase);

    let (own, _) = search(&world.state, &world.owner_token, &query).await;
    assert_eq!(own, StatusCode::OK);
    assert!(audit_rows(&world.phrase).is_empty(), "an agent searching its own history is not recorded");

    let (status, body) = search(&world.state, &world.lead_token, &query).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, _) = search(&world.state, &world.stranger_token, &query).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let rows = audit_rows(&world.phrase);
    assert_eq!(rows.len(), 2, "{rows:?}");
    let allowed = rows.iter().find(|r| r.2).expect("the lead's search is recorded");
    assert_eq!((allowed.0.as_deref(), allowed.1.as_str()), (Some(world.lead_id.as_str()), world.id.as_str()));
    let refused = rows.iter().find(|r| !r.2).expect("the refusal is recorded");
    assert_eq!(refused.1, world.id);
    assert_eq!(refused.3.as_deref(), Some(HISTORY_SEARCH_OTHER_AGENT));
}
