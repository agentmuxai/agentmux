// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The route's own tests: what it writes, what it reads back, what it refuses, and that the key never comes back. The
//! route's class (the confirmed browser session, and the instance key refused) is held by
//! `tests/local_session_route_tests.rs`, which asks every person-only route the same way.

use std::collections::BTreeMap;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agentmux_common::time::now_secs_u64;

use super::*;

fn state() -> AppState {
    crate::backend::vault::seal::use_test_key();
    crate::server::tests::test_state()
}

fn body(key: &str, request_id: &str) -> KeyBody {
    KeyBody { op: "save".to_string(), key: Zeroizing::new(key.to_string()), request_id: request_id.to_string() }
}

async fn said(outcome: Outcome) -> (StatusCode, Value) {
    let response = respond(outcome);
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
        requests::Asked::Waiting { request_id, .. } | requests::Asked::Answered { request_id, .. } | requests::Asked::OnItsWay { request_id } => request_id,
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

// ---- One request is answered once ----

fn key_request(agent: &str, id: &str) -> String {
    ask(agent, "api-key", crate::backend::dsh_balance::KEY_LABEL, id)
}

#[tokio::test]
async fn two_saves_for_one_request_at_once_make_one_entry() {
    let state = state();
    let request = key_request("test-key-agent-twice", "req-key-twice");
    let before = labels(&state).len();
    // Whichever is polled first holds the request; its write cannot end before the other has been polled.
    let (first, second) = tokio::join!(save(&state, body(KEY, &request)), save(&state, body(KEY, &request)));
    let outcomes = [first, second];
    assert_eq!(outcomes.iter().filter(|o| o.is_ok()).count(), 1, "{outcomes:?}");
    assert!(outcomes.iter().any(|o| o.as_ref().err() == Some(&BEING_SAVED)), "{outcomes:?}");
    assert_eq!(labels(&state).len(), before + 1, "one entry");
}

#[tokio::test]
async fn a_decline_during_a_save_is_refused_and_a_save_whose_caller_has_gone_still_answers() {
    let state = state();
    let request = key_request("test-key-agent-during", "req-key-during");
    let before = labels(&state).len();
    {
        let saving = save(&state, body(KEY, &request));
        tokio::pin!(saving);
        // One poll: the request is taken and the write is on its way.
        tokio::select! {
            biased;
            _ = &mut saving => panic!("the write cannot have ended yet"),
            _ = std::future::ready(()) => {}
        }
        assert_eq!(decline(&state, &request), Err(BEING_SAVED));
    }
    // The caller is gone; the write goes on and answers the request.
    for _ in 0..500 {
        if requests::requests().get(&request).is_none() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(requests::requests().get(&request).is_none(), "the request is answered");
    assert_eq!(labels(&state).len(), before + 1, "one entry");
}

#[tokio::test]
async fn a_failed_write_lets_the_next_save_through() {
    let state = state();
    let request = key_request("test-key-agent-failed", "req-key-failed");
    state.identity_store.vault_run_sql_for_tests("CREATE TRIGGER no_new_entry BEFORE INSERT ON db_vault_entries BEGIN SELECT RAISE(ABORT, 'refused by the test'); END;");
    let failed = save(&state, body(KEY, &request)).await;
    assert_eq!(failed.err().map(|(_, why)| why), Some("the Vault could not save the key"));
    assert!(requests::requests().get(&request).is_some(), "the request still waits");
    state.identity_store.vault_run_sql_for_tests("DROP TRIGGER no_new_entry;");
    let again = save(&state, body(KEY, &request)).await;
    assert!(again.is_ok(), "{again:?}");
}

// ---- The command, over the page's connection ----

use crate::backend::rpc_types::RpcMessage;

/// A connection with the command on it, as a page's has.
struct Page {
    engine: Arc<WshRpcEngine>,
    rx: tokio::sync::mpsc::UnboundedReceiver<RpcMessage>,
}

fn page(state: &AppState) -> Page {
    let (engine, rx) = WshRpcEngine::new();
    register(&engine, state);
    Page { engine, rx }
}

impl Page {
    fn proven(state: &AppState) -> Page {
        let page = page(state);
        assert!(page.engine.mark_operator_proven_for("person", now_secs_u64() + 300));
        page
    }

    /// The call's answer, and the Audit lines it left as text.
    async fn call(&mut self, data: Value) -> (Result<Value, String>, String) {
        let reqid = format!("req-{}", uuid::Uuid::new_v4());
        self.engine.handle_message(RpcMessage {
            command: "vault.deepseek_key".to_string(),
            reqid: reqid.clone(),
            data: Some(data),
            ..Default::default()
        });
        let resp = tokio::time::timeout(Duration::from_secs(10), self.rx.recv()).await.unwrap().unwrap();
        let rows: Vec<_> = crate::backend::reactive::get_global_handler()
            .get_audit_log(usize::MAX)
            .into_iter()
            .filter(|row| row.request_id == reqid)
            .collect();
        let answer = if resp.error.is_empty() { Ok(resp.data.unwrap_or_default()) } else { Err(resp.error) };
        (answer, serde_json::to_string(&rows).unwrap())
    }
}

#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Log {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Log {
    type Writer = Log;
    fn make_writer(&'a self) -> Log {
        self.clone()
    }
}

#[tokio::test]
async fn only_the_persons_own_window_may_call_the_command() {
    let state = state();
    let request = ask("test-key-agent-command-refused", "api-key", crate::backend::dsh_balance::KEY_LABEL, "req-key-command-refused");
    let before = labels(&state).len();

    let unproven = page(&state);
    let agent = page(&state);
    agent.engine.set_rpc_context(RpcContext { agent_id: "AgentX".to_string(), ..Default::default() });
    assert!(!agent.engine.mark_operator_proven_for("person", now_secs_u64() + 300), "a registered agent is never proven");
    let lapsed = page(&state);
    assert!(lapsed.engine.mark_operator_proven_for("person", now_secs_u64() - 1));
    // What a sign-out does to a connection that was proven.
    let signed_out = Page::proven(&state);
    signed_out.engine.clear_operator_proof();

    for (who, mut page) in [("unproven", unproven), ("agent", agent), ("lease over", lapsed), ("signed out", signed_out)] {
        for data in [json!({ "op": "save", "key": KEY }), json!({ "op": "decline", "request_id": request }), json!({ "op": "request" })] {
            let (answer, rows) = page.call(data).await;
            let why = answer.expect_err(who);
            assert!(why.starts_with("FORBIDDEN"), "{who}: {why}");
            assert!(!why.contains("sk-deepseek") && !rows.contains("sk-deepseek"), "{who}: {why} {rows}");
        }
    }
    assert_eq!(labels(&state).len(), before, "nothing was written");
    assert!(requests::requests().get(&request).is_some(), "the request still waits");
    requests::requests().answer(&request, requests::Answer::Declined);
}

#[tokio::test]
async fn the_persons_window_saves_and_declines_and_the_audit_names_the_operation_and_request_only() {
    let state = state();
    let mut page = Page::proven(&state);
    let save_id = uuid::Uuid::new_v4().to_string();
    let decline_id = uuid::Uuid::new_v4().to_string();
    ask("test-key-agent-command-save", "api-key", crate::backend::dsh_balance::KEY_LABEL, &save_id);
    ask("test-key-agent-command-decline", "api-key", crate::backend::dsh_balance::KEY_LABEL, &decline_id);

    let (answer, rows) = page.call(json!({ "op": "request" })).await;
    let listed = answer.expect("the waiting requests");
    assert!(listed["requests"].as_array().unwrap().iter().any(|r| r["id"] == json!(save_id)), "{listed}");
    assert_eq!(rows, "[]", "a read leaves no Audit line");

    let (answer, rows) = page.call(json!({ "op": "save", "key": KEY, "request_id": save_id })).await;
    let saved = answer.expect("saved");
    assert!(saved["id"].as_str().is_some_and(|id| !id.is_empty()), "{saved}");
    assert!(requests::requests().get(&save_id).is_none(), "the agent's request is answered");
    assert!(rows.contains(&format!("op=save request={save_id}")), "{rows}");
    assert!(!saved.to_string().contains("sk-deepseek") && !rows.contains("sk-deepseek"), "{saved} {rows}");

    let (answer, rows) = page.call(json!({ "op": "decline", "request_id": decline_id })).await;
    assert_eq!(answer.expect("declined")["declined"], json!(true));
    assert!(rows.contains(&format!("op=decline request={decline_id}")), "{rows}");
    assert!(requests::requests().get(&decline_id).is_none());
}

#[tokio::test]
async fn a_key_sent_in_the_wrong_field_or_shape_is_never_quoted_or_recorded() {
    let state = state();
    let log = Log::default();
    let subscriber = tracing_subscriber::fmt().with_writer(log.clone()).with_max_level(tracing::Level::TRACE).finish();
    let _guard = tracing::subscriber::set_default(subscriber);
    let mut page = Page::proven(&state);
    let before = labels(&state).len();
    let too_long = KEY.repeat(40);
    let too_big = KEY.repeat(200);
    let wrong = [
        json!(KEY),
        json!([KEY]),
        json!({ KEY: "x" }),
        json!({ "op": KEY }),
        json!({ "op": { "x": KEY } }),
        json!({ "op": "save", "key": [KEY] }),
        json!({ "op": "save", "key": { "value": KEY } }),
        json!({ "request_id": [KEY] }),
        json!({ "op": "decline", "request_id": KEY }),
        json!({ "op": "save", "key": KEY, "request_id": KEY }),
        json!({ "op": "save", "key": KEY, "extra": KEY }),
        json!({ "id": KEY, "name": KEY, "agent_id": KEY, "block_id": KEY, "path": KEY }),
        json!({ "op": "save", "key": too_long }),
        json!({ "op": "save", "key": too_big }),
    ];
    for data in wrong {
        let shown = data.to_string().chars().take(60).collect::<String>();
        let (answer, rows) = page.call(data).await;
        let why = answer.expect_err(&shown);
        assert!(!why.contains("sk-deepseek"), "{shown}: {why}");
        assert!(!rows.contains("sk-deepseek"), "{shown}: {rows}");
    }
    assert_eq!(labels(&state).len(), before, "nothing was written");
    let logged = String::from_utf8_lossy(&log.0.lock().unwrap()).into_owned();
    assert!(!logged.contains("sk-deepseek"), "{logged}");
}
