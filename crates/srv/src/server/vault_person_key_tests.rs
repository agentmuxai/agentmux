// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The route's own tests: what it writes, what it reads back, what it refuses, and that the key never comes back. The
//! route's class (the confirmed browser session, and the instance key refused) is held by
//! `tests/local_session_route_tests.rs`, which asks every person-only route the same way.

use std::collections::BTreeMap;
use std::sync::atomic::Ordering;

use super::*;

fn state() -> AppState {
    crate::backend::vault::seal::use_test_key();
    crate::server::tests::test_state()
}

fn body(key: &str, request_id: &str) -> KeyBody {
    KeyBody { op: "save".to_string(), key: key.to_string(), request_id: request_id.to_string() }
}

async fn said(response: Response) -> (StatusCode, Value) {
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX).await.unwrap_or_default();
    (status, serde_json::from_slice(&bytes).unwrap_or_default())
}

/// An agent's request, filed the way the pane files one: the person answers it under `id`.
fn ask(agent: &str, kind: &str, label: &str, id: &str) -> String {
    let request = requests::VaultRequest {
        id: id.to_string(),
        agent: agent.to_string(),
        kind: kind.to_string(),
        label: label.to_string(),
        why: "it needs one".to_string(),
        requested_ms: agentmux_common::time::now_ms_u64(),
        block_id: "block".to_string(),
        pane: "pane".to_string(),
        vault: String::new(),
        fields: None::<BTreeMap<String, String>>,
    };
    match requests::requests().ask(request, true) {
        requests::Asked::Waiting { request_id, .. } => request_id,
        requests::Asked::Answered { request_id, .. } => request_id,
    }
}

fn labels(state: &AppState) -> Vec<String> {
    vault::list_for_pane(&state.identity_store).map(|(entries, _)| entries.into_iter().map(|e| e.label).collect()).unwrap_or_default()
}

const KEY: &str = "sk-deepseek-test-0123456789";

#[tokio::test]
async fn the_key_becomes_the_vaults_deepseek_entry_and_answers_the_request() {
    let state = state();
    let request = ask("test-key-agent", "api-key", crate::backend::dsh_balance::KEY_LABEL, "req-key-1");
    let (status, answer) = said(save(&state, body(&format!("  {KEY}\n"), &request)).await).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let id = answer["data"]["id"].as_str().expect("the new entry's id").to_string();
    assert!(labels(&state).contains(&crate::backend::dsh_balance::KEY_LABEL.to_string()), "the key is a Vault entry");
    assert!(requests::requests().get(&request).is_none(), "the agent's request is answered");
    // What comes back names the entry and holds nothing of the key.
    assert!(!answer.to_string().contains("sk-deepseek"), "{answer}");
    assert!(!id.is_empty(), "{answer}");
}

#[tokio::test]
async fn a_request_for_another_entry_is_left_for_the_desktop_app() {
    let state = state();
    let request = ask("test-key-agent-login", "login", "Work login", "req-key-2");
    let before = labels(&state).len();
    let (status, answer) = said(save(&state, body(KEY, &request)).await).await;
    assert_eq!(status, StatusCode::CONFLICT, "{answer}");
    assert!(answer.to_string().contains("needs the AgentMux desktop app"), "{answer}");
    assert_eq!(labels(&state).len(), before, "nothing was written");
    assert!(requests::requests().get(&request).is_some(), "the request still waits");
    requests::requests().answer(&request, requests::Answer::Declined);
}

#[tokio::test]
async fn the_pending_requests_read_back_for_every_agent_and_only_the_keys() {
    // Another entry's request is never one the read names; two DeepSeek agents' are both there (task #49949).
    let login = ask("test-key-agent-read-login", "login", "Another login", "req-key-read-login");
    let one = ask("test-key-agent-read-1", "api-key", crate::backend::dsh_balance::KEY_LABEL, "req-key-read-1");
    let two = ask("test-key-agent-read-2", "api-key", crate::backend::dsh_balance::KEY_LABEL, "req-key-read-2");
    let waiting = pending_key_requests();
    assert!(waiting.iter().any(|r| r.id == one), "the first agent's request is answerable");
    assert!(waiting.iter().any(|r| r.id == two), "and so is the second's");
    assert!(!waiting.iter().any(|r| r.id == login), "another entry's request is not");
    // The answer carries their records and nothing of any entry or value.
    let (status, answer) = said(pending_answer()).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let listed = answer["data"]["requests"].as_array().expect("a list of requests");
    assert!(listed.iter().all(|r| r["kind"] == json!("api-key") && r["label"] == json!(crate::backend::dsh_balance::KEY_LABEL)));
    assert!(listed.iter().any(|r| r["id"] == json!(one)) && listed.iter().any(|r| r["id"] == json!(two)), "{answer}");
    assert!(listed.iter().all(|r| r.get("value").is_none()), "{answer}");
    requests::requests().answer(&one, requests::Answer::Declined);
    requests::requests().answer(&two, requests::Answer::Declined);
    requests::requests().answer(&login, requests::Answer::Declined);
}

#[tokio::test]
async fn a_decline_answers_the_request_and_writes_nothing() {
    let state = state();
    let request = ask("test-key-agent-decline", "api-key", crate::backend::dsh_balance::KEY_LABEL, "req-key-3");
    let before = labels(&state).len();
    let (status, answer) = said(decline(&state, &request)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["data"]["declined"], json!(true));
    assert!(requests::requests().get(&request).is_none(), "the request is answered");
    assert_eq!(labels(&state).len(), before, "no entry was made");
}

#[tokio::test]
async fn a_refused_key_never_takes_the_writes_slot_and_two_writes_wait_for_each_other() {
    let state = state();
    GATE_ENABLED.store(true, Ordering::Relaxed);
    *LAST.get_or_init(|| Mutex::new(None)).lock().unwrap_or_else(|e| e.into_inner()) = None;
    let long = "x".repeat(MAX_KEY_CHARS + 1);
    for bad in ["", "   ", "two\nlines", long.as_str()] {
        let (status, answer) = said(save(&state, body(bad, "")).await).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{bad:?}: {answer}");
        assert!(!answer.to_string().contains("two"), "{answer}");
    }
    // A refused attempt never took the slot: the person's corrected key goes through at once...
    let (first, answer) = said(save(&state, body(KEY, "")).await).await;
    assert_eq!(first, StatusCode::OK, "{answer}");
    // ...and the write right after that one waits.
    let (second, answer) = said(save(&state, body(KEY, "")).await).await;
    assert_eq!(second, StatusCode::TOO_MANY_REQUESTS, "{answer}");
    *LAST.get_or_init(|| Mutex::new(None)).lock().unwrap_or_else(|e| e.into_inner()) = None;
    GATE_ENABLED.store(false, Ordering::Relaxed);
}
