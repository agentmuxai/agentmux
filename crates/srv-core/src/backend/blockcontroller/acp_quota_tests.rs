// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! Tests of `acp_quota`: a provider out of balance or quota, per harness, and the turn that clears it.

use serde_json::json;

use super::*;
use crate::agents::failure::{ROUTE_CREDITS_TITLE, STARTER_QUOTA_TITLE};
use crate::backend::agent_state::{failure_of_block, StoredFailure};
use crate::backend::obj::Block;

/// A pane in a session whose reader writes to a store, broker and transcript.
struct Pane {
    block_id: String,
    store: Arc<Store>,
    broker: Arc<mps::Broker>,
    filestore: Arc<FileStore>,
    controller: AcpController,
    reader: AcpStdoutReader,
    sent: mpsc::Receiver<String>,
}

fn pane(provider: &str) -> Pane {
    pane_with(provider, None)
}

/// `pane`, launched with `cmd_env` as its environment.
fn pane_with(provider: &str, cmd_env: Option<Value>) -> Pane {
    let block_id = uuid::Uuid::new_v4().to_string();
    let store = Arc::new(Store::open_in_memory().unwrap());
    let broker = Arc::new(mps::Broker::new());
    let filestore = Arc::new(FileStore::open_in_memory().unwrap());
    let mut block = Block { oid: block_id.clone(), ..Default::default() };
    block.meta.insert("agentProvider".into(), json!(provider));
    if let Some(env) = cmd_env {
        block.meta.insert("cmd:env".into(), env);
    }
    store.insert(&mut block).unwrap();
    let controller = AcpController::new("tab".into(), block_id.clone(), Some(broker.clone()), None, Some(store.clone()), Some(filestore.clone()));
    let (tx, sent) = mpsc::channel(32);
    controller.set_session_for_test(tx, "sess-1");
    let reader = AcpStdoutReader {
        block_id_stdout: block_id.clone(),
        broker_clone: Some(broker.clone()),
        filestore_clone: Some(filestore.clone()),
        inner_clone: controller.inner.clone(),
        health_clone: controller.health_monitor.clone(),
        rpc_id_clone: controller.next_rpc_id.clone(),
        outstanding_prompt_ids_clone: controller.outstanding_prompt_ids.clone(),
        srv_cancelled_prompts_clone: controller.srv_cancelled_prompts.clone(),
        mstore_clone: Some(store.clone()),
        identity_store_clone: None,
        event_bus_clone: None,
        global_output_zone: None,
        watch: Default::default(),
    };
    Pane { block_id, store, broker, filestore, controller, reader, sent }
}

impl Pane {
    /// Send a prompt and answer it with `answer` (`result` or `error`).
    fn turn(&mut self, answer: (&str, Value)) {
        self.controller.submit_input(BlockInputUnion::data(b"work".to_vec())).unwrap();
        let prompt: Value = serde_json::from_str(&self.sent.try_recv().expect("a session/prompt")).unwrap();
        let mut line = json!({ "jsonrpc": "2.0", "id": prompt["id"] });
        line[answer.0] = answer.1;
        self.reader.handle_line(line.to_string());
    }

    fn failure(&self) -> Option<StoredFailure> {
        failure_of_block(&self.store.must_get::<Block>(&self.block_id).unwrap())
    }

    fn failure_events(&self) -> Vec<Value> {
        self.broker
            .read_event_history(mps::EVENT_AGENT_FAILURE, &format!("block:{}", self.block_id), 10)
            .into_iter()
            .filter_map(|e| e.data)
            .collect()
    }

    fn transcript(&self) -> String {
        let bytes = self.filestore.read_file(&self.block_id, ACP_OUTPUT_SUBJECT).unwrap().unwrap_or_default();
        String::from_utf8(bytes).unwrap()
    }
}

fn assert_held(failure: Option<StoredFailure>) {
    let failure = failure.expect("a stored failure");
    assert_eq!((failure.code, failure.title.as_str()), (FailureClass::UsageLimit, ROUTE_CREDITS_TITLE));
    assert!(failure.resets_at_ms.is_some(), "a reset time is what holds routine messages");
}

fn ended() -> (&'static str, Value) {
    ("result", json!({ "stopReason": "end_turn" }))
}

/// Grok Build's recorded answer when the plan's balance is used up; the next answered turn clears it.
#[tokio::test]
async fn grok_out_of_balance_is_limited_until_a_turn_is_answered() {
    let mut p = pane("grok");
    p.turn(("error", json!({ "code": -32603, "message": "Internal error", "data": { "message": "API error (status 402 Payment Required): Grok Build usage balance exhausted", "http_status": 402 } })));
    assert_held(p.failure());

    p.turn(ended());
    assert_eq!(p.failure(), None);
}

/// DeepSeek Harness passes on the API's message, or its own words when the 402 had no JSON body.
#[tokio::test]
async fn deepseek_out_of_balance_is_limited() {
    for said in ["Internal error: turn failed: Insufficient Balance", "Internal error: turn failed: DeepSeek Messages request failed (402)"] {
        let mut p = pane("dsh");
        p.turn(("error", json!({ "code": -32603, "message": said })));
        assert_held(p.failure());
    }
}

/// Any ACP harness: the HTTP status alone, or a route's own words.
#[tokio::test]
async fn another_harness_reporting_402_or_no_credits_is_limited() {
    for error in [
        json!({ "code": -32000, "message": "request failed", "data": { "status": 402 } }),
        json!({ "code": -32603, "message": "This request would exceed your available credits" }),
    ] {
        let mut p = pane("opencode");
        p.turn(("error", error));
        assert_held(p.failure());
    }
}

/// Hermes Agent before its first sign-in answers the first prompt with an internal error that says it has no provider.
/// That is the harness's sign-in: the pane stores an Auth failure (so it offers the login), and the next answered turn
/// clears it.
#[tokio::test]
async fn hermes_with_no_provider_stores_a_sign_in_failure_until_a_turn_is_answered() {
    let mut p = pane("hermes");
    p.turn(("error", json!({ "code": -32603, "message": "Internal error", "data": { "details": "No LLM provider configured. Run `hermes model` to select a provider, or run `hermes setup` for first-time configuration." } })));
    let failure = p.failure().expect("a stored failure");
    assert_eq!((failure.code, failure.title.as_str()), (FailureClass::Auth, "Not signed in"));

    p.turn(ended());
    assert_eq!(p.failure(), None);
}

/// An Antigravity agent on a Google Workspace account whose quota is used up is on the free starter quota: its stored failure says
/// so (the panel matches the title). A personal account's, and any other harness's, is the plain usage limit.
#[tokio::test]
async fn a_workspace_antigravity_quota_is_named_the_starter_quota() {
    let quota = json!({ "code": -32603, "message": "Individual quota reached. Please upgrade your subscription to increase your usage limit.", "data": { "http_status": 403 } });
    for (address, starter) in [("me@example-corp.com", true), ("me@gmail.com", false)] {
        let folder = tempfile::tempdir().unwrap();
        let logs = folder.path().join("antigravity-cli").join("log");
        std::fs::create_dir_all(&logs).unwrap();
        std::fs::write(logs.join("cli-1.log"), format!("I1212 09:50:22 99 server_oauth.go:314] applyAuthResult: email={address}, authMethod=consumer
")).unwrap();
        let env = json!({ "AGENTMUX_AGY_HOME": folder.path().to_string_lossy(), "AGY_CLI_FORCE_FILE_TOKEN_STORAGE": "1" });
        let mut p = pane_with("agy", Some(env));
        p.turn(("error", quota.clone()));
        let failure = p.failure().expect("a stored failure");
        assert_eq!(failure.code, FailureClass::UsageLimit, "{address}");
        assert_eq!(failure.title == STARTER_QUOTA_TITLE, starter, "{address}: {}", failure.title);
    }
    let mut other = pane("grok");
    other.turn(("error", quota));
    assert_ne!(other.failure().map(|f| f.title), Some(STARTER_QUOTA_TITLE.to_string()));
}

#[tokio::test]
async fn other_errors_store_nothing() {
    for said in ["model error", "429 Too Many Requests", "a prompt is already in flight"] {
        let mut p = pane("grok");
        p.turn(("error", json!({ "code": -32603, "message": said })));
        assert_eq!(p.failure(), None, "{said}");
    }
}

/// A prompt error that is not a quota/sign-in failure still classifies like a failed Claude turn and publishes one
/// live failure event so the pane offers Retry, without storing `agent:last_failure` in block meta.
#[tokio::test]
async fn a_plain_prompt_error_publishes_one_failure_event_without_storing_it() {
    let mut p = pane("agy");
    p.turn(("error", json!({ "code": -32000, "message": "stand-in refuses this." })));
    assert_eq!(p.failure(), None);
    let events = p.failure_events();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["code"], "unknown_non_zero");
    assert_eq!(events[0]["title"], "Agent reported an error");
    assert_eq!(events[0]["stderrTail"], "stand-in refuses this.");
}

/// A refused model/effort switch (`session/set_config_option`) on an idle pane is not a prompt error: it must
/// publish no failure event and write no `TURN_ENDED_BY_ERROR` / `ATTEMPT_ENDED_BY_ERROR`.
#[tokio::test]
async fn a_refused_option_switch_on_an_idle_pane_does_not_end_a_turn_as_failed() {
    let p = pane("agy");
    let (tx, _rx) = tokio::sync::oneshot::channel();
    p.controller.inner.lock().unwrap().option_switches.insert(77, (tx, None));
    p.reader.handle_line(json!({ "jsonrpc": "2.0", "id": 77, "error": { "code": -32603, "message": "model not allowed" } }).to_string());
    assert!(p.failure_events().is_empty());
    assert_eq!(p.failure(), None);
    assert!(p.transcript().contains("\"stopReason\":\"notice\""), "closes the error text and settles the idle pane");
    assert!(!p.transcript().contains("\"stopReason\":\"error\""));
    assert!(!p.transcript().contains("\"stopReason\":\"attempt_error\""));
}

/// A refused model/effort switch when a queued prompt is flushed in the same `on_prompt_resolved` call (`next_in_flight`):
/// writes `ATTEMPT_ENDED_BY_ERROR` (not `NON_TURN_ERROR_END`) so the pane stays working while the queued prompt runs.
#[tokio::test]
async fn a_refused_option_switch_with_a_queued_prompt_closes_the_attempt_without_settling_idle() {
    let mut p = pane("agy");
    let (tx, _rx) = tokio::sync::oneshot::channel();
    {
        let mut inner = p.controller.inner.lock().unwrap();
        inner.option_switches.insert(77, (tx, None));
        inner.pending_prompt = Some("queued".to_string().into());
    }
    p.reader.handle_line(json!({ "jsonrpc": "2.0", "id": 77, "error": { "code": -32000, "message": "model not allowed" } }).to_string());

    let queued_line = p.sent.try_recv().expect("queued prompt flushed");
    assert!(queued_line.contains("queued"));
    assert!(p.controller.health_monitor.is_active_turn(), "queued prompt is running");
    assert!(p.failure_events().is_empty());
    assert_eq!(p.failure(), None);
    assert!(p.transcript().contains("\"stopReason\":\"attempt_error\""), "closes error text without settling idle");
    assert!(!p.transcript().contains("\"stopReason\":\"notice\""));
    assert!(!p.transcript().contains("\"stopReason\":\"error\""));

    p.answer_line(&queued_line, "done");
    assert!(p.transcript().contains("\"stopReason\":\"end_turn\""));
}

/// A refused handshake (`session/new`) has no outstanding prompt: no failure event is published.
#[tokio::test]
async fn a_refused_handshake_publishes_no_failure_event() {
    let p = pane("agy");
    p.controller.inner.lock().unwrap().session_request_id = Some(99);
    p.reader.handle_line(json!({ "jsonrpc": "2.0", "id": 99, "error": { "code": -32603, "message": "handshake refused" } }).to_string());
    assert!(p.controller.inner.lock().unwrap().session_failed);
    assert!(p.failure_events().is_empty());
    assert_eq!(p.failure(), None);
}

/// A busy error whose prompt was superseded by a newer message queued via `submit_input` (`Busy::Superseded`):
/// the newer prompt is flushed and runs, no failure event is published, no `TURN_ENDED_BY_ERROR` is written, the
/// error text itself stays in the transcript, and the newer prompt ends cleanly with `end_turn`.
#[tokio::test]
async fn a_superseded_busy_error_publishes_no_failure_event() {
    let mut p = pane("agy");
    p.controller.submit_input(BlockInputUnion::data(b"first".to_vec())).unwrap();
    let prompt: Value = serde_json::from_str(&p.sent.try_recv().expect("first prompt")).unwrap();
    // Person sent a newer message while the first was in flight (queued until the first resolves).
    p.controller.submit_input(BlockInputUnion::data(b"second".to_vec())).unwrap();
    assert!(p.sent.try_recv().is_err(), "second prompt waits while first is in flight");

    let busy_err = json!({ "jsonrpc": "2.0", "id": prompt["id"], "error": { "code": -32603, "message": "429 Too Many Requests" } });
    p.reader.handle_line(busy_err.to_string());

    let second_line = p.sent.try_recv().expect("second prompt flushed when first resolved");
    assert!(second_line.contains("second"));
    assert!(p.controller.health_monitor.is_active_turn(), "second turn is running");
    assert!(p.failure_events().is_empty());
    assert_eq!(p.failure(), None);
    assert!(p.transcript().contains("429 Too Many Requests"), "error text stays in the conversation");
    assert!(p.transcript().contains("\"stopReason\":\"attempt_error\""), "closes the failed attempt's text/tools");
    assert!(!p.transcript().contains("\"stopReason\":\"error\""), "no late failed end line over the running second turn");

    p.answer_line(&second_line, "done");
    assert!(p.failure_events().is_empty());
    assert!(p.transcript().contains("\"stopReason\":\"end_turn\""));
    assert!(!p.transcript().contains("\"stopReason\":\"error\""));
}

/// A plain prompt error while a newer message is already queued via `submit_input`: the queued prompt is flushed
/// and runs without being ended by a failure event or late `TURN_ENDED_BY_ERROR`, the error text stays in the
/// transcript, and the newer turn ends cleanly with `end_turn`.
#[tokio::test]
async fn a_plain_error_with_a_queued_next_prompt_does_not_fail_the_new_turn() {
    let mut p = pane("agy");
    p.controller.submit_input(BlockInputUnion::data(b"first".to_vec())).unwrap();
    let prompt: Value = serde_json::from_str(&p.sent.try_recv().expect("first prompt")).unwrap();
    p.controller.submit_input(BlockInputUnion::data(b"second".to_vec())).unwrap();
    assert!(p.sent.try_recv().is_err(), "second prompt waits while first is in flight");

    let plain_err = json!({ "jsonrpc": "2.0", "id": prompt["id"], "error": { "code": -32000, "message": "stand-in refuses this." } });
    p.reader.handle_line(plain_err.to_string());

    let second_line = p.sent.try_recv().expect("second prompt flushed when first resolved");
    assert!(second_line.contains("second"));
    assert!(p.controller.health_monitor.is_active_turn(), "second turn is running");
    assert!(p.failure_events().is_empty());
    assert_eq!(p.failure(), None);
    assert!(p.transcript().contains("stand-in refuses this."), "error text stays in the conversation");
    assert!(p.transcript().contains("\"stopReason\":\"attempt_error\""), "closes the failed attempt's text/tools");
    assert!(!p.transcript().contains("\"stopReason\":\"error\""), "no late failed end line over the running second turn");

    p.answer_line(&second_line, "done");
    assert!(p.failure_events().is_empty());
    assert!(p.transcript().contains("\"stopReason\":\"end_turn\""));
    assert!(!p.transcript().contains("\"stopReason\":\"error\""));
}

/// A failed `/compact` prompt (auto or manual) publishes no `AgentFailed` event: arming auto-retry on a failed
/// compaction would resend the already-completed last user message.
#[tokio::test]
async fn a_failed_compaction_prompt_publishes_no_failure_event() {
    let mut p = pane("agy");
    crate::backend::context_reading::begin_acp_compaction(&p.block_id);
    p.controller.submit_input(BlockInputUnion::data(b"/compact".to_vec())).unwrap();
    let prompt: Value = serde_json::from_str(&p.sent.try_recv().expect("a /compact prompt")).unwrap();
    p.reader.handle_line(json!({ "jsonrpc": "2.0", "id": prompt["id"], "error": { "code": -32603, "message": "connection reset by peer" } }).to_string());
    assert!(p.failure_events().is_empty());
    assert_eq!(p.failure(), None);
}

/// An error answering a prompt srv itself cancelled (`srv_cancelled_prompts`) publishes no failure event.
#[tokio::test]
async fn a_cancelled_prompt_error_publishes_no_failure_event() {
    let mut p = pane("agy");
    p.controller.submit_input(BlockInputUnion::data(b"work".to_vec())).unwrap();
    let prompt: Value = serde_json::from_str(&p.sent.try_recv().expect("a session/prompt")).unwrap();
    let id = prompt["id"].as_u64().unwrap();
    p.controller.srv_cancelled_prompts.lock().unwrap().insert(id);
    p.reader.handle_line(json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32603, "message": "cancelled" } }).to_string());
    assert!(p.failure_events().is_empty());
    assert_eq!(p.failure(), None);
    assert!(p.transcript().contains("\"stopReason\":\"cancelled\""), "ends the cancelled turn without failed: true");
    assert!(!p.transcript().contains("\"stopReason\":\"error\""), "must not mark a srv-cancelled turn as failed");
}

/// A busy JSON-RPC error that srv retries (`Busy::Retrying`): no `TURN_ENDED_BY_ERROR` and no failure event during
/// the wait, the resend starts a new turn id as active, and its answer ends cleanly with `end_turn`.
#[tokio::test(start_paused = true)]
async fn a_retrying_busy_error_does_not_end_the_turn_as_failed_and_works_on_resend() {
    let mut p = pane("agy");
    p.controller.submit_input(BlockInputUnion::data(b"work".to_vec())).unwrap();
    let first_line = p.sent.try_recv().expect("first prompt");
    let first: Value = serde_json::from_str(&first_line).unwrap();
    let first_turn_id = p.controller.health_monitor.ledger().expect("first turn").turn_id;

    let busy_err = json!({ "jsonrpc": "2.0", "id": first["id"], "error": { "code": -32603, "message": "429 Too Many Requests" } });
    p.reader.handle_line(busy_err.to_string());
    assert!(p.failure_events().is_empty(), "no failure event while waiting to resend");
    assert!(p.transcript().contains("\"stopReason\":\"retrying\""), "closes the failed attempt and settles idle during the wait");
    assert!(!p.transcript().contains("\"stopReason\":\"error\""), "must not write TURN_ENDED_BY_ERROR during the wait");

    p.past_the_wait().await;
    assert!(p.controller.health_monitor.is_active_turn(), "resend marks the turn active again");
    let resend_turn_id = p.controller.health_monitor.ledger().expect("resend turn").turn_id;
    assert!(resend_turn_id > first_turn_id, "resend starts a new turn id ({resend_turn_id} > {first_turn_id})");

    assert_eq!(p.answer_sent("done"), first["params"]);
    assert!(p.failure_events().is_empty());
    assert!(p.transcript().contains("\"stopReason\":\"end_turn\""));
    assert!(!p.transcript().contains("\"stopReason\":\"error\""));
}

/// A turn that was cancelled, or ended in another error, says nothing about the balance.
#[tokio::test]
async fn only_an_answered_turn_clears_the_limit() {
    let mut p = pane("dsh");
    p.turn(("error", json!({ "code": -32603, "message": "Insufficient Balance" })));
    p.turn(("result", json!({ "stopReason": "cancelled" })));
    assert_held(p.failure());
    p.turn(("error", json!({ "code": -32603, "message": "model error" })));
    assert_held(p.failure());
}

impl Pane {
    /// The agent says `text` while its turn runs, then the turn is answered as ended.
    fn say_then_end(&mut self, text: &str) {
        self.controller.submit_input(BlockInputUnion::data(b"work".to_vec())).unwrap();
        self.answer_sent(text);
    }

    /// The prompt srv sent last is answered with `text` and the turn ends. Returns what the prompt asked.
    fn answer_sent(&mut self, text: &str) -> Value {
        let line = self.sent.try_recv().expect("a session/prompt");
        self.answer_line(&line, text)
    }

    /// The prompt `line` is answered with `text` and the turn ends.
    fn answer_line(&mut self, line: &str, text: &str) -> Value {
        let prompt: Value = serde_json::from_str(line).unwrap();
        let chunk = json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "sessionId": "sess-1", "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": text } } } });
        self.reader.handle_line(chunk.to_string());
        self.reader.handle_line(json!({ "jsonrpc": "2.0", "id": prompt["id"], "result": { "stopReason": "end_turn" } }).to_string());
        prompt["params"].clone()
    }

    /// The clock runs past the longest wait, so a prompt srv held back for a busy provider goes out.
    async fn past_the_wait(&self) {
        // The waiting task starts its sleep when it is first polled: let it, then run the clock past it.
        for _ in 0..5 {
            tokio::task::yield_now().await;
        }
        tokio::time::advance(std::time::Duration::from_secs(900)).await;
        for _ in 0..5 {
            tokio::task::yield_now().await;
        }
    }
}

const VERTEX_BUSY: &str = "\u{26a0} Resource exhausted. Please try again later. Please refer to https://cloud.google.com/vertex-ai/generative-ai/docs/error-code-429 for more details.";

/// A busy provider that answers on the third try: the same prompt goes out again after each wait, the turn ends well, and no
/// failure is stored (the agent is never limited).
#[tokio::test(start_paused = true)]
async fn a_busy_provider_that_then_answers_gets_the_same_prompt_again() {
    let mut p = pane("agy");
    p.controller.submit_input(BlockInputUnion::data(b"work".to_vec())).unwrap();
    let first = p.answer_sent(VERTEX_BUSY);
    assert!(p.sent.try_recv().is_err(), "it waits before it sends again");
    assert_eq!(p.failure(), None, "a busy answer is not a failure");

    p.past_the_wait().await;
    assert_eq!(p.answer_sent(VERTEX_BUSY), first, "the same prompt");
    p.past_the_wait().await;
    assert_eq!(p.answer_sent("done"), first, "the same prompt");
    assert!(p.sent.try_recv().is_err(), "the turn that works is the last send");
    assert_eq!(p.failure(), None);
}

impl Pane {
    /// The harness lists `listed` as its models, the session being on `current`.
    fn on_model(&mut self, current: &str, listed: &[&str]) {
        use crate::backend::harness_options::{Choice, Select};
        let choices = listed.iter().map(|m| Choice { value: (*m).into(), name: format!("Name of {m}") }).collect();
        self.controller.inner.lock().unwrap().harness.model = Some(Select { config_id: "model".into(), current: current.into(), choices });
    }
}

/// The harness's answer to a switch it took: its model select, now on `current`.
fn on_the_model(current: &str) -> Value {
    let options: Vec<Value> = ["gemini-4-neon", "gemini-4-carbon"].iter().map(|m| json!({ "value": m, "name": format!("Name of {m}") })).collect();
    json!({ "jsonrpc": "2.0", "result": { "configOptions": [{ "id": "model", "category": "model", "type": "select", "currentValue": current, "options": options }] } })
}

impl Pane {
    /// The pool stays busy and every switch gets `switch_answer`, until srv stops sending. With `moves_back`, the harness is
    /// on its first model again before each busy answer. Returns how many prompts and switches were sent.
    async fn stays_busy(&mut self, switch_answer: Value, moves_back: bool) -> (usize, usize) {
        let (mut prompts, mut switches) = (0, 0);
        let mut next = self.sent.try_recv().ok();
        while let Some(line) = next {
            let sent: Value = serde_json::from_str(&line).unwrap();
            if sent["method"] == "session/prompt" {
                prompts += 1;
                assert!(prompts <= 2 * busy::MAX_ATTEMPTS, "it must stop sending");
                if moves_back {
                    self.on_model("gemini-4-neon", &["gemini-4-neon", "gemini-4-carbon"]);
                }
                self.answer_line(&line, VERTEX_BUSY);
            } else {
                switches += 1;
                let mut answer = switch_answer.clone();
                answer["id"] = sent["id"].clone();
                self.reader.handle_line(answer.to_string());
            }
            // What is sent at once (a switch) is answered before the clock moves, or it times out unanswered.
            next = self.sent.try_recv().ok();
            if next.is_none() {
                self.past_the_wait().await;
                next = self.sent.try_recv().ok();
            }
        }
        (prompts, switches)
    }
}

/// A pool that stays busy through the first sends: the agent is moved to its fallback model (one `session/set_config_option`),
/// the turn goes again a moment later, and a turn that works there ends well with no failure stored.
#[tokio::test(start_paused = true)]
async fn a_pool_that_stays_busy_moves_the_agent_to_its_fallback_model_and_sends_the_turn_there() {
    let mut p = pane("agy");
    p.on_model("gemini-4-neon", &["gemini-4-neon", "gemini-4-carbon"]);
    p.controller.submit_input(BlockInputUnion::data(b"work".to_vec())).unwrap();
    let first = p.answer_sent(VERTEX_BUSY);
    for _ in 0..busy::FALLBACK_AFTER {
        p.past_the_wait().await;
        assert_eq!(p.answer_sent(VERTEX_BUSY), first, "the same prompt, on the agent's own model");
    }
    let switch: Value = serde_json::from_str(&p.sent.try_recv().expect("the switch to the fallback model")).unwrap();
    assert_eq!(switch["method"], "session/set_config_option");
    assert_eq!((switch["params"]["configId"].as_str(), switch["params"]["value"].as_str()), (Some("model"), Some("gemini-4-carbon")));
    assert!(p.sent.try_recv().is_err(), "the turn waits for the harness to take the switch");

    let mut taken = on_the_model("gemini-4-carbon");
    taken["id"] = switch["id"].clone();
    p.reader.handle_line(taken.to_string());
    p.past_the_wait().await;
    assert_eq!(p.answer_sent("done"), first, "the same prompt, now on the fallback model");
    assert!(p.sent.try_recv().is_err());
    assert_eq!(p.failure(), None);
}

/// A harness that refuses the switch leaves the agent on its own model: the ladder is not started again, so a pool that
/// stays busy still ends in the held busy failure.
#[tokio::test(start_paused = true)]
async fn a_refused_fallback_switch_keeps_the_ladder_and_ends_in_the_busy_failure() {
    let mut p = pane("agy");
    p.on_model("gemini-4-neon", &["gemini-4-neon", "gemini-4-carbon"]);
    p.controller.submit_input(BlockInputUnion::data(b"work".to_vec())).unwrap();
    let (prompts, switches) = p.stays_busy(json!({ "jsonrpc": "2.0", "error": { "code": -32603, "message": "not allowed" } }), false).await;
    assert_eq!(prompts, busy::MAX_ATTEMPTS + 1, "the ladder must not start again");
    assert!(switches > 1, "it is asked again at each later busy answer");
    assert_eq!(p.failure().map(|f| f.title), Some(crate::agents::failure::PROVIDER_BUSY_TITLE.to_string()));
}

/// A success that does not show the new model is not a move: the ladder goes on to its end and is not started again.
#[tokio::test(start_paused = true)]
async fn a_switch_answered_with_no_change_of_model_does_not_start_the_ladder_again() {
    let mut p = pane("agy");
    p.on_model("gemini-4-neon", &["gemini-4-neon", "gemini-4-carbon"]);
    p.controller.submit_input(BlockInputUnion::data(b"work".to_vec())).unwrap();
    let (prompts, _) = p.stays_busy(json!({ "jsonrpc": "2.0", "result": {} }), false).await;
    assert_eq!(prompts, busy::MAX_ATTEMPTS + 1);
    assert_eq!(p.failure().map(|f| f.title), Some(crate::agents::failure::PROVIDER_BUSY_TITLE.to_string()));
}

/// A turn is moved to the fallback model once, even by a harness that says it moved and is on its first model again.
#[tokio::test(start_paused = true)]
async fn a_turn_is_moved_to_the_fallback_model_only_once() {
    let mut p = pane("agy");
    p.on_model("gemini-4-neon", &["gemini-4-neon", "gemini-4-carbon"]);
    p.controller.submit_input(BlockInputUnion::data(b"work".to_vec())).unwrap();
    let (_, switches) = p.stays_busy(on_the_model("gemini-4-carbon"), true).await;
    assert_eq!(switches, 1);
    assert_eq!(p.failure().map(|f| f.title), Some(crate::agents::failure::PROVIDER_BUSY_TITLE.to_string()));
}

/// An agent already on the fallback model, or on one with none, keeps waiting on its own: the ladder is not cut short and no
/// switch is sent.
#[tokio::test(start_paused = true)]
async fn an_agent_with_no_fallback_model_keeps_the_ladder() {
    let mut p = pane("agy");
    p.on_model("gemini-4-carbon", &["gemini-4-neon", "gemini-4-carbon"]);
    p.controller.submit_input(BlockInputUnion::data(b"work".to_vec())).unwrap();
    let first = p.answer_sent(VERTEX_BUSY);
    for _ in 0..=busy::FALLBACK_AFTER {
        p.past_the_wait().await;
        assert_eq!(p.answer_sent(VERTEX_BUSY), first, "only the prompt is sent again, never a switch");
    }
    assert!(p.sent.try_recv().is_err(), "it waits before it sends again");
}

/// A provider that is always busy: srv sends again once per wait, then stops, and stores the busy failure with a reset ahead, which
/// is what holds messages to the agent (`agent_state::decide`).
#[tokio::test(start_paused = true)]
async fn a_provider_that_stays_busy_is_given_up_on_and_the_agent_is_held() {
    use crate::backend::agent_state::{decide, AgentState, StateInputs};
    let mut p = pane("agy");
    p.controller.submit_input(BlockInputUnion::data(b"work".to_vec())).unwrap();
    let mut sends = 0;
    let mut next = p.sent.try_recv().ok();
    while let Some(line) = next {
        sends += 1;
        assert!(sends <= 40, "it must stop sending");
        p.answer_line(&line, VERTEX_BUSY);
        p.past_the_wait().await;
        next = p.sent.try_recv().ok();
    }
    assert_eq!(sends, 1 + busy::MAX_ATTEMPTS, "the turn and one send again per wait");

    let failure = p.failure().expect("the busy failure");
    assert_eq!((failure.code, failure.title.as_str()), (FailureClass::RateLimited, crate::agents::failure::PROVIDER_BUSY_TITLE));
    let now = agentmux_common::time::now_ms_u64();
    let resets = failure.resets_at_ms.expect("a reset ahead");
    assert!(resets > now && resets <= now + crate::agents::failure::PROVIDER_BUSY_HOLD_MS, "held for ten minutes");
    let inputs = StateInputs {
        controller_type: crate::backend::blockcontroller::BLOCK_CONTROLLER_ACP,
        process_status: crate::backend::blockcontroller::STATUS_RUNNING,
        failure: Some((failure.code, failure.resets_at_ms)),
        now_ms: now,
        ..Default::default()
    };
    assert_eq!(decide(&inputs), Some(AgentState::Limited), "a message waits");
    assert_eq!(decide(&StateInputs { now_ms: resets, ..inputs }), Some(AgentState::Idle), "and goes through once the hold is over");

    // The next turn that works clears it.
    p.say_then_end("done");
    assert_eq!(p.failure(), None);
}

/// Hermes shows the gateway's 401 as its reply and ends the turn as answered: the pane must not read as idle and well.
#[tokio::test]
async fn a_reply_that_is_the_gateways_refusal_of_the_token_is_a_failure_until_a_turn_works() {
    let mut p = pane("hermes");
    p.say_then_end("HTTP 401: the model gateway needs the agent's gateway token, not another credential");
    let failure = p.failure().expect("a stored failure");
    assert_eq!((failure.code, failure.title.as_str()), (FailureClass::RouteRefused, crate::agents::failure::ROUTE_REFUSED_TITLE));

    p.say_then_end("done");
    assert_eq!(p.failure(), None, "a turn that works clears it");
}

/// Antigravity says its quota is used up as a reply that opens with a warning mark, and the turn ends as answered: the pane is
/// limited (not idle), and the next turn that works clears it. An agent talking about quotas is not a failure.
#[tokio::test]
async fn an_antigravity_reply_that_is_the_quota_warning_is_a_limit_until_a_turn_works() {
    let mut p = pane("agy");
    p.say_then_end("\n\u{26a0} Individual quota reached. Please upgrade your subscription to increase your limits. Resets in 51h25m18s.\n");
    let failure = p.failure().expect("a stored failure");
    assert_eq!(failure.code, FailureClass::UsageLimit);

    p.say_then_end("done");
    assert_eq!(p.failure(), None, "a turn that works clears it");

    for said in ["Individual quota reached. Please upgrade your subscription.", "I read about the individual quota reached message in the docs."] {
        p.say_then_end(said);
        assert_eq!(p.failure(), None, "{said}");
    }
    let mut other = pane("hermes");
    other.say_then_end("\u{26a0} Individual quota reached. Please upgrade your subscription to increase your limits.");
    assert_eq!(other.failure(), None, "only an Antigravity agent's warning counts");
}

/// A long reply, or one that only mentions the words, is the agent talking.
#[tokio::test]
async fn an_agent_talking_about_the_gateway_is_not_a_failure() {
    let mut p = pane("hermes");
    p.say_then_end(&format!("{} {}", "Here is how it works: ".repeat(10), "the model gateway needs the agent's gateway token. ".repeat(10)));
    assert_eq!(p.failure(), None);
    p.say_then_end("done");
    assert_eq!(p.failure(), None);
}

/// A short answer that explains the refusal is still the agent talking.
#[tokio::test]
async fn a_short_reply_that_quotes_the_refusal_is_not_a_failure() {
    let mut p = pane("hermes");
    for said in [
        "That error, \"this gateway token is not current\", means AgentMux started again. Relaunch the agent.",
        "If you see 'Bedrock refused the request', change the model.",
        "Here is what it says: the model gateway needs the agent's gateway token.",
    ] {
        p.say_then_end(said);
        assert_eq!(p.failure(), None, "{said}");
    }
}

/// A harness marks its error line: the refusal behind the mark is still one. A quoted one is not.
#[test]
fn a_refusal_behind_a_warning_sign_is_still_one() {
    use crate::agents::failure::leads_with_route_refusal;
    for said in [
        "\u{26A0}\u{FE0F} HTTP 401: the model gateway needs the agent's gateway token",
        "\u{274C} API Error: 403 {\"message\":\"Bedrock refused the request\"}",
        "Non-retryable error: HTTP 401: this gateway token is not current",
    ] {
        assert!(leads_with_route_refusal(said), "{said}");
    }
    for said in ["> \u{26A0} HTTP 401: this gateway token is not current", "\"Bedrock refused\" is what it said"] {
        assert!(!leads_with_route_refusal(said), "{said}");
    }
}

/// The words of one turn do not carry into the next.
#[tokio::test]
async fn the_reply_of_one_turn_is_not_the_next_ones() {
    let mut p = pane("hermes");
    p.say_then_end("HTTP 401: the model gateway needs the agent's gateway token, not another credential");
    p.say_then_end("fine");
    assert_eq!(p.failure(), None);
}

/// An error answer, and a warning said as an ordinary answer, mark the pane before the turn is published as ended; a turn
/// that works does not.
#[tokio::test]
async fn a_failed_turn_is_marked_before_its_end_is_published() {
    let mut p = pane("agy");
    let marked = crate::backend::turn_failed::marks_at_end(&p.controller.health_monitor, &p.block_id);
    p.turn(("error", json!({ "code": -32603, "message": "boom" })));
    p.say_then_end("\u{26a0} Individual quota reached. Please upgrade your subscription to increase your limits. Resets in 51h25m18s.");
    p.say_then_end("done");
    assert_eq!(*marked.lock().unwrap(), [true, true, false]);
}

/// When a busy wait finishes and resends the prompt, srv must publish `controllerstatus` (`turn_active: true`) before
/// clearing `agent-api-retry` (`retry: null`): otherwise the frontend sees the retry clear while the pane still looks
/// idle and releases a message typed during the wait ahead of the resent turn's answer.
#[tokio::test(start_paused = true)]
async fn a_busy_wait_publishes_turn_active_before_clearing_retry_state() {
    let mut p = pane("agy");
    p.controller.submit_input(BlockInputUnion::data(b"first".to_vec())).unwrap();
    let prompt: Value = serde_json::from_str(&p.sent.try_recv().expect("first prompt")).unwrap();
    let busy_err = json!({ "jsonrpc": "2.0", "id": prompt["id"], "error": { "code": -32603, "message": "429 Too Many Requests" } });
    p.reader.handle_line(busy_err.to_string());

    let events = Arc::new(Mutex::new(Vec::<(String, Option<Value>)>::new()));
    let sink = events.clone();
    p.broker.add_observer(Arc::new(move |ev| {
        sink.lock().unwrap().push((ev.event.clone(), ev.data.clone()));
    }));

    p.past_the_wait().await;
    let resent = p.sent.try_recv().expect("resent prompt");
    assert!(resent.contains("first"));

    let recorded = events.lock().unwrap();
    let active_pos = recorded.iter().position(|(name, data)| {
        name == mps::EVENT_CONTROLLER_STATUS && data.as_ref().and_then(|d| d.get("turn_active")).and_then(Value::as_bool) == Some(true)
    });
    let cleared_pos = recorded.iter().position(|(name, data)| {
        name == mps::EVENT_AGENT_API_RETRY && data.as_ref().and_then(|d| d.get("retry")).is_some_and(Value::is_null)
    });
    assert!(active_pos.is_some(), "expected controllerstatus turn_active: true on resend: {recorded:?}");
    assert!(cleared_pos.is_some(), "expected agent-api-retry clear on resend: {recorded:?}");
    assert!(active_pos.unwrap() < cleared_pos.unwrap(), "turn_active: true must be published before retry clears: {recorded:?}");
}

/// An Antigravity 429 that arrives as an ordinary reply (`stopReason: "end_turn"`) writes `retrying` instead of
/// `end_turn` while waiting, so the working row does not show as "Worked" during the wait; the resent turn's real
/// reply ends with `end_turn`.
#[tokio::test(start_paused = true)]
async fn an_ordinary_reply_busy_warning_writes_retrying_not_end_turn() {
    let mut p = pane("agy");
    p.controller.submit_input(BlockInputUnion::data(b"work".to_vec())).unwrap();
    let first = p.answer_sent(VERTEX_BUSY);
    assert!(p.sent.try_recv().is_err(), "it waits before sending again");
    let during_wait = p.transcript();
    assert!(during_wait.contains("\"stopReason\":\"retrying\""), "wait writes retrying: {during_wait}");
    assert!(!during_wait.contains("\"stopReason\":\"end_turn\""), "wait must not write end_turn: {during_wait}");

    p.past_the_wait().await;
    assert_eq!(p.answer_sent("done"), first, "the same prompt");
    assert!(p.transcript().contains("\"stopReason\":\"end_turn\""), "resent turn ends cleanly");
}
