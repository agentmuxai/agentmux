// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The route's own tests: what it writes, what it refuses, and that the key never comes back. The route's class (the
//! confirmed browser session, and the instance key refused) is held by `tests/local_session_route_tests.rs`, which asks
//! every person-only route the same way.

use std::collections::BTreeMap;

use super::*;

fn state() -> AppState {
    crate::backend::vault::seal::use_test_key();
    crate::server::tests::test_state()
}

fn body(key: &str, request_id: &str, decline: bool) -> KeyBody {
    KeyBody { key: key.to_string(), request_id: request_id.to_string(), decline }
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
    let (status, answer) = said(save(&state, body(&format!("  {KEY}\n"), &request, false)).await).await;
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
    let (status, answer) = said(save(&state, body(KEY, &request, false)).await).await;
    assert_eq!(status, StatusCode::CONFLICT, "{answer}");
    assert!(answer.to_string().contains("needs the AgentMux desktop app"), "{answer}");
    assert_eq!(labels(&state).len(), before, "nothing was written");
    assert!(requests::requests().get(&request).is_some(), "the request still waits");
    requests::requests().answer(&request, requests::Answer::Declined);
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
async fn what_is_not_a_key_is_refused() {
    let state = state();
    let long = "x".repeat(MAX_KEY_CHARS + 1);
    for bad in ["", "   ", "two\nlines", long.as_str()] {
        let (status, answer) = said(save(&state, body(bad, "", false)).await).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{bad:?}: {answer}");
        assert!(!answer.to_string().contains("two"), "{answer}");
    }
}

#[test]
fn one_write_at_a_time() {
    // The gate is process-wide: the first call opens it, a second within the gap waits, and a page cannot loop the Vault.
    *LAST.get_or_init(|| Mutex::new(None)).lock().unwrap_or_else(|e| e.into_inner()) = None;
    assert!(!too_soon(), "the first write is taken");
    assert!(too_soon(), "the one right after it waits");
    *LAST.get_or_init(|| Mutex::new(None)).lock().unwrap_or_else(|e| e.into_inner()) = None;
}
