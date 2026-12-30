// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! Tests of `acp_spawn`: the ACP stdout reader, its turn ends, its brakes and its harness options.

use super::*;
use serde_json::json;

fn reader_of(c: &AcpController) -> AcpStdoutReader {
    AcpStdoutReader {
        block_id_stdout: "brake-block".into(),
        broker_clone: None,
        filestore_clone: None,
        inner_clone: c.inner.clone(),
        health_clone: c.health_monitor.clone(),
        rpc_id_clone: c.next_rpc_id.clone(),
        outstanding_prompt_ids_clone: c.outstanding_prompt_ids.clone(),
        srv_cancelled_prompts_clone: c.srv_cancelled_prompts.clone(),
        mstore_clone: None,
        identity_store_clone: None,
        event_bus_clone: None,
        global_output_zone: None,
        watch: Default::default(),
    }
}

fn reader() -> (AcpStdoutReader, mpsc::Receiver<String>) {
    let c = AcpController::new("tab".into(), "brake-block".into(), None, None, None, None);
    let (tx, rx) = mpsc::channel(32);
    {
        let mut inner = c.inner.lock().unwrap();
        inner.stdin_tx = Some(tx);
        inner.session_id = Some("sess-1".into());
    }
    (reader_of(&c), rx)
}

fn failing_round(r: &AcpStdoutReader, n: usize) {
    let call = json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "update": { "sessionUpdate": "tool_call", "toolCallId": format!("c{n}"), "title": "web_fetch", "status": "in_progress", "rawInput": { "url": "https://x.test" } } } });
    let ended = json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "update": { "sessionUpdate": "tool_call_update", "toolCallId": format!("c{n}"), "status": "failed" } } });
    r.handle_line(call.to_string());
    r.handle_line(ended.to_string());
}

/// What the DeepSeek Harness answers `session/new` with (0.2.2-rc.5, recorded; with AgentMux's seeded model default): its
/// model is a choice whose value is an opaque pair and whose name is the model id when signed out, or its display name when
/// its catalog is loaded.
#[test]
fn the_model_a_harness_runs_is_the_name_of_the_choice_its_config_selects() {
    let dsh = serde_json::json!({"jsonrpc":"2.0","id":2,"result":{"sessionId":"s","configOptions":[
        {"id":"model","name":"Model","category":"model","type":"select","currentValue":"[\"deepseek-official\",\"deepseek-v4-flash\"]","options":[
            {"group":"deepseek-official","name":"DeepSeek","options":[{"value":"[\"deepseek-official\",\"deepseek-v4-flash\"]","name":"deepseek-v4-flash"}]}]},
        {"id":"reasoning_effort","name":"Reasoning effort","category":"thought_level","type":"select","currentValue":"high","options":[{"value":"high","name":"High"}]}]}});
    assert_eq!(model_of_config_options(&dsh).as_deref(), Some("deepseek-v4-flash"));
    assert_eq!(model_the_harness_reports("dsh", &dsh).as_deref(), Some("deepseek-v4-flash"));
    let new = serde_json::json!({"result":{"sessionId":"s","configOptions":[
        {"id":"model","name":"Model","category":"model","type":"select","currentValue":"[\"deepseek-official\",\"deepseek-flash\"]","options":[
            {"group":"deepseek-official","name":"DeepSeek","options":[
                {"value":"[\"deepseek-official\",\"deepseek-flash\"]","name":"DeepSeek-V4.1-Flash"},
                {"value":"[\"deepseek-official\",\"deepseek-v4-pro\"]","name":"DeepSeek-V4-Pro"}]}]}]}});
    assert_eq!(model_of_config_options(&new).as_deref(), Some("DeepSeek-V4.1-Flash"), "the choice's display name");
    assert_eq!(model_the_harness_reports("dsh", &new).as_deref(), Some("deepseek-flash"), "dsh's model id is in its opaque pair, not the display name");
    let flat = serde_json::json!({"result":{"configOptions":[{"id":"model","category":"model","currentValue":"m2","options":[{"value":"m1","name":"Model One"},{"value":"m2","name":"Model Two"}]}]}});
    assert_eq!(model_of_config_options(&flat).as_deref(), Some("Model Two"));
    let plain = serde_json::json!({"result":{"configOptions":[{"id":"model","category":"model","currentValue":"gpt-x","options":[]}]}});
    assert_eq!(model_of_config_options(&plain).as_deref(), Some("gpt-x"), "no named choice: the value itself, when it is text");
    let opaque = serde_json::json!({"result":{"configOptions":[{"id":"model","category":"model","currentValue":"[\"a\",\"b\"]","options":[]}]}});
    assert_eq!(model_of_config_options(&opaque), None, "an opaque pair with no name is no model");
    assert_eq!(model_of_config_options(&serde_json::json!({"result":{"sessionId":"s"}})), None, "an answer with no options");
    let listed = serde_json::json!({"result":{"configOptions":[{"id":"model","category":"model","currentValue":"m","options":[{"value":"m","name":"Gemini 2.5 Pro"}]}]}});
    assert_eq!(model_the_harness_reports("dsh", &listed).as_deref(), Some("Gemini 2.5 Pro"));
    assert_eq!(model_the_harness_reports("gemini", &listed), None, "another harness's display name is not a model id");
    assert_eq!(model_the_harness_reports("opencode", &dsh), None);
    crate::backend::context_reading::observe_acp_model("brake-model-block", "deepseek-flash");
    assert_eq!(crate::backend::context_reading::get("brake-model-block").and_then(|r| r.model).as_deref(), Some("deepseek-flash"));
    crate::backend::context_reading::forget("brake-model-block");
}

/// An agent whose saved choice is the retired `deepseek-v4-flash` (its opaque pair or bare id) is moved onto the listed
/// `deepseek-flash` without a "harness does not list that model" note; `deepseek-v4-pro` is offered and switchable.
#[test]
fn a_saved_retired_deepseek_choice_maps_to_deepseek_flash_and_v4_pro_is_offered() {
    let answer = serde_json::json!({"result":{"sessionId":"s","configOptions":[{
        "id":"model","name":"Model","category":"model","type":"select",
        "currentValue":"[\"deepseek-official\",\"deepseek-flash\"]",
        "options":[{"group":"deepseek-official","name":"DeepSeek","options":[
            {"value":"[\"deepseek-official\",\"deepseek-flash\"]","name":"DeepSeek-V4.1-Flash"},
            {"value":"[\"deepseek-official\",\"deepseek-v4-pro\"]","name":"DeepSeek-V4-Pro"}]}]
    }]}});
    let options = harness_options::options_in(&answer).unwrap();
    for retired in [serde_json::json!({"model":"[\"deepseek-official\",\"deepseek-v4-flash\"]"}), serde_json::json!({"model":"deepseek-v4-flash"})] {
        assert!(harness_options::switches_to_apply(&options, Some(&retired)).is_empty(), "already on deepseek-flash: {retired}");
        assert_eq!(model_fallback_warning(&retired, &options), None, "the retired id is not a missing model: {retired}");
    }
    let pro = serde_json::json!({"model":"[\"deepseek-official\",\"deepseek-v4-pro\"]"});
    assert_eq!(harness_options::switches_to_apply(&options, Some(&pro)), vec![("model".to_string(), "[\"deepseek-official\",\"deepseek-v4-pro\"]".to_string())]);
    assert_eq!(model_fallback_warning(&pro, &options), None, "deepseek-v4-pro is offered");
    let warned = model_fallback_warning(&serde_json::json!({"model":"deepseek-chat"}), &options).expect("an unlisted model is named");
    assert!(warned.contains("DeepSeek-V4.1-Flash") && warned.contains("deepseek-chat"), "{warned}");
}

fn grok_rows() -> Vec<String> {
    include_str!("acp_fixtures/grok-1.0.92-signed-in-model-options.jsonl").lines().map(str::to_string).collect()
}

/// An open session on a Grok Build that has said what it lists; `rx` is what the controller writes to it.
fn grok_session() -> (AcpController, AcpStdoutReader, mpsc::Receiver<String>) {
    let c = AcpController::new("tab".into(), "brake-grok-block".into(), None, None, None, None);
    let (tx, rx) = mpsc::channel(32);
    c.set_session_for_test(tx, "sess-1");
    let r = reader_of(&c);
    r.handle_line(grok_rows()[0].clone());
    (c, r, rx)
}

#[tokio::test]
async fn a_switch_is_sent_as_plain_text_and_ends_when_the_harness_answers() {
    let (c, r, mut rx) = grok_session();
    let answered = grok_rows()[2].replace("\"id\":4", "\"id\":99");
    let switch = c.switch_harness_option("model", "grok-4.6");
    let harness = async {
        let sent: serde_json::Value = serde_json::from_str(&rx.recv().await.unwrap()).unwrap();
        assert_eq!(sent["method"], "session/set_config_option");
        assert_eq!(sent["params"], json!({ "sessionId": "sess-1", "configId": "model", "value": "grok-4.6" }));
        r.handle_line(answered.replace("\"id\":99", &format!("\"id\":{}", sent["id"])));
    };
    let (result, ()) = tokio::join!(switch, harness);
    assert_eq!(result, Ok(()));
    assert!(c.inner.lock().unwrap().option_switches.is_empty(), "nothing is left waiting");
}

/// A harness that takes longer than 15 s is waited for: the switch ends with its answer, not with a clock.
#[tokio::test(start_paused = true)]
async fn a_slow_harness_still_answers_the_switch() {
    let (c, r, mut rx) = grok_session();
    let answered = grok_rows()[2].replace("\"id\":4", "\"id\":99");
    let switch = c.switch_harness_option("model", "grok-4.6");
    let harness = async {
        let sent: serde_json::Value = serde_json::from_str(&rx.recv().await.unwrap()).unwrap();
        tokio::time::sleep(std::time::Duration::from_secs(70)).await;
        r.handle_line(answered.replace("\"id\":99", &format!("\"id\":{}", sent["id"])));
    };
    let (result, ()) = tokio::join!(switch, harness);
    assert_eq!(result, Ok(()));
    assert!(c.inner.lock().unwrap().option_switches.is_empty(), "nothing is left waiting");
}

#[tokio::test(start_paused = true)]
async fn a_switch_ends_when_the_agent_is_stopped_before_the_harness_answers() {
    use crate::backend::blockcontroller::{Controller as _, STATUS_DONE};
    let (c, _r, mut rx) = grok_session();
    let switch = c.switch_harness_option("model", "grok-4.6");
    let stop = async {
        rx.recv().await.unwrap();
        c.stop(true, STATUS_DONE).unwrap();
    };
    let both = async { tokio::join!(switch, stop) };
    let (result, ()) = tokio::time::timeout(std::time::Duration::from_secs(600), both).await.expect("the switch is still waiting");
    assert_eq!(result.unwrap_err(), "the agent stopped before it answered");
}

#[tokio::test]
async fn the_harness_refusing_a_switch_gives_its_reason() {
    let (c, r, mut rx) = grok_session();
    let refusal = grok_rows()[3].clone();
    let switch = c.switch_harness_option("effort", "low");
    let harness = async {
        let sent: serde_json::Value = serde_json::from_str(&rx.recv().await.unwrap()).unwrap();
        assert_eq!(sent["params"]["configId"], "reasoning_effort");
        r.handle_line(refusal.replace("\"id\":5", &format!("\"id\":{}", sent["id"])));
    };
    let (result, ()) = tokio::join!(switch, harness);
    assert_eq!(result, Err("Invalid params".to_string()));
}

#[tokio::test]
async fn a_value_the_harness_never_listed_is_refused_before_anything_is_sent() {
    let (c, _r, mut rx) = grok_session();
    assert!(c.switch_harness_option("model", "opus").await.unwrap_err().contains("does not list"));
    assert!(c.switch_harness_option("mode", "x").await.unwrap_err().contains("unknown setting"));
    assert!(rx.try_recv().is_err());
    let fresh = AcpController::new("tab".into(), "brake-none".into(), None, None, None, None);
    assert_eq!(fresh.switch_harness_option("model", "grok-4.6").await.unwrap_err(), SESSION_NOT_OPEN, "before a session opens the pick is only kept, not refused");
    let (tx, _rx) = mpsc::channel(4);
    fresh.set_session_for_test(tx, "s");
    assert!(fresh.switch_harness_option("model", "grok-4.6").await.unwrap_err().contains("lists no model"), "an open session whose harness lists nothing");
}

#[test]
fn an_update_from_the_harness_replaces_what_it_is_known_to_run() {
    let (c, r, _rx) = grok_session();
    let before = c.inner.lock().unwrap().harness.clone();
    assert_eq!(before.model.as_ref().unwrap().current, "grok-4.7");
    r.handle_line(grok_rows()[1].replace("\"currentValue\":\"grok-4.7\"", "\"currentValue\":\"grok-4.6\""));
    assert_eq!(c.inner.lock().unwrap().harness.model.as_ref().unwrap().current, "grok-4.6");
}

/// A model the harness does not list is named in a warning, not silently replaced by the harness's own (#49470).
#[test]
fn a_model_the_harness_does_not_list_is_named_in_a_warning() {
    let options = harness_options::options_of(&json!([{
        "id": "model", "category": "model", "currentValue": "grok-4.7",
        "options": [{"value": "grok-4.7", "name": "Grok 4.7"}, {"value": "grok-4.6", "name": "Grok 4.6"}]
    }]));
    let warning = model_fallback_warning(&json!({ "model": "ollama/llama3" }), &options).expect("a warning");
    assert!(warning.contains("ollama/llama3") && warning.contains("Grok 4.7") && warning.contains("Grok 4.6"), "{warning}");
    assert!(warning.contains("local provider"), "{warning}");
    assert!(model_fallback_warning(&json!({ "model": "grok-4.6" }), &options).is_none(), "a listed model is switched to, not warned about");
    assert!(model_fallback_warning(&json!({}), &options).is_none(), "nothing was asked for");
}

/// A harness that runs the asked model but leaves it out of its own list has replaced nothing: no warning (#49532).
#[test]
fn a_model_the_harness_runs_but_does_not_list_is_not_warned_about() {
    let options = harness_options::options_of(&json!([{
        "id": "model", "category": "model", "currentValue": "grok-4.7-preview",
        "options": [{"value": "grok-4.7", "name": "Grok 4.7"}, {"value": "grok-4.6", "name": "Grok 4.6"}]
    }]));
    assert!(!options.model.as_ref().unwrap().offers("grok-4.7-preview"), "the list leaves the running model out");
    assert!(model_fallback_warning(&json!({ "model": "grok-4.7-preview" }), &options).is_none(), "it is the model already running");
    let other = model_fallback_warning(&json!({ "model": "ollama/llama3" }), &options).expect("a different model still warns");
    assert!(other.contains("ollama/llama3") && other.contains("grok-4.7-preview"), "{other}");
}

/// A session that opens on a model the pane did not ask for (the harness left the asked one out) holds the
/// warning in the pane; a later session that can take the asked model drops it.
#[tokio::test]
async fn a_session_that_cannot_take_the_asked_model_says_so_in_the_pane() {
    let block_id = uuid::Uuid::new_v4().to_string();
    let store = std::sync::Arc::new(crate::backend::storage::store::Store::open_in_memory().unwrap());
    let mut block = crate::backend::obj::Block { oid: block_id.clone(), ..Default::default() };
    block.meta.insert("agentProvider".into(), json!("grok"));
    block.meta.insert(harness_options::CHOICE_META_KEY.into(), json!({ "model": "gpt-5" }));
    store.insert(&mut block).unwrap();
    let c = AcpController::new("tab".into(), block_id.clone(), None, None, None, None);
    let (tx, _rx) = mpsc::channel(32);
    c.set_session_for_test(tx, "sess-1");
    let mut r = reader_of(&c);
    r.block_id_stdout = block_id.clone();
    r.mstore_clone = Some(store.clone());

    r.handle_line(grok_rows()[0].clone());
    assert!(crate::backend::reactive::held_notes::holds(&block_id, MODEL_FALLBACK_NOTE_KEY), "the asked model is not one the harness lists");

    let mut update = crate::backend::obj::MetaMapType::new();
    update.insert(harness_options::CHOICE_META_KEY.into(), json!({ "model": "grok-4.6" }));
    crate::backend::wcore::object_meta::update_object_meta(&store, &format!("block:{block_id}"), &update).unwrap();
    r.handle_line(grok_rows()[0].clone());
    assert!(!crate::backend::reactive::held_notes::holds(&block_id, MODEL_FALLBACK_NOTE_KEY), "the harness lists it now: no warning");
}

/// A local model is told apart from a hosted one by its provider prefix or an endpoint in the value (#49491).
#[test]
fn a_local_model_is_recognized_by_its_provider_or_endpoint() {
    for local in [
        "ollama/llama3",
        "OLLAMA/qwen2.5",
        "lmstudio/qwen",
        "lm-studio/x",
        "llamacpp/mistral",
        "local/phi",
        "http://localhost:11434/v1",
        "http://127.0.0.1:1234",
        "http://[::1]:8080",
    ] {
        assert!(model_is_local(local), "{local}");
    }
    for hosted in ["grok-4.7", "gpt-5", "deepseek-v4-flash", ""] {
        assert!(!model_is_local(hosted), "{hosted}");
    }
}

fn grok_options() -> harness_options::Options {
    harness_options::options_of(&json!([{
        "id": "model", "category": "model", "currentValue": "grok-4.7",
        "options": [{"value": "grok-4.7", "name": "Grok 4.7"}, {"value": "grok-4.6", "name": "Grok 4.6"}]
    }]))
}

/// Only a local model the harness would replace with a hosted one is held for the person: a listed model is switched to,
/// a hosted-to-hosted mismatch keeps the note, and a harness already running a local model is left alone.
#[test]
fn only_a_local_model_the_harness_would_replace_is_held_for_a_choice() {
    let options = grok_options();
    let held = local_to_hosted_fallback(&json!({ "model": "ollama/llama3" }), &options).expect("a choice to make");
    assert_eq!((held.asked.as_str(), held.hosted.as_str()), ("ollama/llama3", "Grok 4.7"));
    assert!(local_to_hosted_fallback(&json!({ "model": "grok-4.6" }), &options).is_none(), "the harness lists it: it is switched to");
    assert!(local_to_hosted_fallback(&json!({ "model": "grok-9" }), &options).is_none(), "a hosted mismatch keeps the note");
    assert!(local_to_hosted_fallback(&json!({}), &options).is_none(), "nothing was asked for");
    let local_running = harness_options::options_of(&json!([{
        "id": "model", "category": "model", "currentValue": "localhost:11434/llama3",
        "options": [{"value": "http://127.0.0.1:11434/v1", "name": "Local Llama"}]
    }]));
    assert!(local_to_hosted_fallback(&json!({ "model": "ollama/llama3" }), &local_running).is_none(), "the harness runs a local model itself");
}

/// A pane with a local model asked for and a hosted one the harness runs; the reader sees the session open for it.
fn local_choice_setup() -> (
    AcpController,
    AcpStdoutReader,
    mpsc::Receiver<String>,
    std::sync::Arc<crate::backend::storage::store::Store>,
    String,
) {
    let block_id = uuid::Uuid::new_v4().to_string();
    let store = std::sync::Arc::new(crate::backend::storage::store::Store::open_in_memory().unwrap());
    let bus = std::sync::Arc::new(crate::backend::eventbus::EventBus::new());
    let mut block = crate::backend::obj::Block { oid: block_id.clone(), ..Default::default() };
    block.meta.insert("agentProvider".into(), json!("grok"));
    block.meta.insert(harness_options::CHOICE_META_KEY.into(), json!({ "model": "ollama/llama3" }));
    store.insert(&mut block).unwrap();
    let c = AcpController::new("tab".into(), block_id.clone(), None, Some(bus.clone()), Some(store.clone()), None);
    let (tx, rx) = mpsc::channel(32);
    c.set_session_for_test(tx, "sess-1");
    c.inner.lock().unwrap().pending_prompt = Some("hello".to_string().into());
    let mut r = reader_of(&c);
    r.block_id_stdout = block_id.clone();
    r.mstore_clone = Some(store.clone());
    r.event_bus_clone = Some(bus);
    (c, r, rx, store, block_id)
}

fn model_choice_meta(store: &crate::backend::storage::store::Store, block_id: &str) -> serde_json::Value {
    store
        .must_get::<crate::backend::obj::Block>(block_id)
        .unwrap()
        .meta
        .get(MODEL_CHOICE_META_KEY)
        .cloned()
        .unwrap_or(serde_json::Value::Null)
}

/// A local model the harness cannot run holds the first prompt: nothing is sent, the pane is told both models, and the
/// person's "Use hosted" sends it on the hosted model (#49491).
#[tokio::test]
async fn a_local_to_hosted_fallback_holds_the_first_prompt_until_the_person_accepts_the_hosted_model() {
    let (c, r, mut rx, store, block_id) = local_choice_setup();
    r.handle_line(grok_rows()[0].clone());
    let held = c.inner.lock().unwrap().pending_model_choice.clone().expect("a held choice");
    assert_eq!((held.asked.as_str(), held.hosted.as_str()), ("ollama/llama3", "Grok 4.7"));
    assert!(rx.try_recv().is_err(), "nothing is sent while the choice is open");
    assert_eq!(model_choice_meta(&store, &block_id), json!({ "asked": "ollama/llama3", "hosted": "Grok 4.7" }));
    assert!(!crate::backend::reactive::held_notes::holds(&block_id, MODEL_FALLBACK_NOTE_KEY), "the panel says it, not a note");
    assert_eq!(c.submit_input(BlockInputUnion::data(b"typed".to_vec())).unwrap(), SendOutcome::Deferred, "a message typed meanwhile waits too");
    assert!(rx.try_recv().is_err());

    assert!(c.resolve_model_choice(true).unwrap(), "the held prompt goes to the hosted model");
    let sent: serde_json::Value = serde_json::from_str(&rx.try_recv().unwrap()).unwrap();
    assert_eq!(sent["method"], "session/prompt");
    let text = sent["params"].to_string();
    assert!(text.contains("hello") && text.contains("typed"), "{text}");
    assert!(c.inner.lock().unwrap().pending_model_choice.is_none());
    assert_eq!(model_choice_meta(&store, &block_id), serde_json::Value::Null, "the panel is cleared");
}

/// "Stop" sends nothing and stops the hosted session, so a later message cannot reach the hosted model either. What
/// was queued stays for the next start, where the hold is armed again if the pane still asks for the local model.
#[tokio::test]
async fn a_local_to_hosted_fallback_stops_the_agent_without_sending_the_prompt() {
    let (c, r, mut rx, store, block_id) = local_choice_setup();
    r.handle_line(grok_rows()[0].clone());
    assert!(!c.resolve_model_choice(false).unwrap());
    let mut sent = Vec::new();
    while let Ok(line) = rx.try_recv() {
        sent.push(line);
    }
    assert!(sent.iter().all(|line| !line.contains("session/prompt")), "stop sends no prompt: {sent:?}");
    assert_eq!(c.inner.lock().unwrap().pending_prompt.as_deref(), Some("hello"), "the queued prompt is kept for the next start");
    assert!(c.inner.lock().unwrap().pending_model_choice.is_none());
    assert!(!c.is_running(), "the hosted session is stopped");
    assert_eq!(model_choice_meta(&store, &block_id), serde_json::Value::Null);
}

#[test]
fn an_answer_with_no_held_choice_is_refused() {
    let c = AcpController::new("tab".into(), "no-choice".into(), None, None, None, None);
    assert!(c.resolve_model_choice(true).unwrap_err().contains("no model choice is waiting"));
}

/// `cancelled` is a mid-turn abort, not a finished turn: the ledger records it as cancelled (the
/// quiet watch says so and srv resumes the agent once), while `end_turn` still records a completed turn.
#[tokio::test]
async fn a_cancelled_stop_reason_records_the_turn_as_cancelled() {
    use crate::backend::blockcontroller::health::TurnEnd;
    let (r, _rx) = reader();
    r.health_clone.set_active_turn(true);
    r.outstanding_prompt_ids_clone.lock().unwrap().insert(3);
    r.handle_line(json!({ "jsonrpc": "2.0", "id": 3, "result": { "stopReason": "cancelled" } }).to_string());
    assert_eq!(r.health_clone.last_end(), Some(TurnEnd::Cancelled));
    r.health_clone.set_active_turn(true);
    r.outstanding_prompt_ids_clone.lock().unwrap().insert(4);
    r.handle_line(json!({ "jsonrpc": "2.0", "id": 4, "result": { "stopReason": "end_turn" } }).to_string());
    assert_eq!(r.health_clone.last_end(), Some(TurnEnd::Completed), "a turn that finished is not cancelled");
    // srv's own cancel (the loop guard, a restart) is not a harness abort: that turn is not cancelled.
    let (srv, _srv_rx) = reader();
    srv.health_clone.set_active_turn(true);
    srv.outstanding_prompt_ids_clone.lock().unwrap().insert(5);
    assert!(srv.cancel_turn(), "session/cancel was sent");
    srv.handle_line(json!({ "jsonrpc": "2.0", "id": 5, "result": { "stopReason": "cancelled" } }).to_string());
    assert_eq!(srv.health_clone.last_end(), Some(TurnEnd::Completed), "srv asked for the cancel, so it is not a cancelled turn");
}

#[tokio::test]
async fn the_fifth_identical_failing_call_cancels_the_turn_once_and_the_next_turn_is_watched_again() {
    let (r, mut rx) = reader();
    for n in 1..=4 {
        failing_round(&r, n);
    }
    assert!(rx.try_recv().is_err(), "four failures are not a loop");
    failing_round(&r, 5);
    let cancel: serde_json::Value = serde_json::from_str(&rx.try_recv().expect("session/cancel")).unwrap();
    assert_eq!((cancel["method"].as_str(), cancel["params"]["sessionId"].as_str(), cancel.get("id")), (Some("session/cancel"), Some("sess-1"), None), "a notification for the open session");
    for n in 6..=9 {
        failing_round(&r, n);
    }
    assert!(rx.try_recv().is_err(), "once per turn, not at every failure after it");
    // The agent answers the prompt with `cancelled`: the turn is over and the guard looks again.
    r.handle_line(json!({ "jsonrpc": "2.0", "id": 3, "result": { "stopReason": "cancelled" } }).to_string());
    for n in 10..=14 {
        failing_round(&r, n);
    }
    assert!(rx.try_recv().is_ok(), "the next turn's loop is cut too");
}

/// A steering prompt the agent rejects while an earlier prompt still runs answers a prompt, but the turn goes on: the
/// guard keeps what it counted, and a turn it already cancelled is not cancelled again (#47457).
#[tokio::test]
async fn a_rejected_steering_prompt_does_not_reset_the_guard_while_the_turn_goes_on() {
    let (r, mut rx) = reader();
    r.outstanding_prompt_ids_clone.lock().unwrap().extend([3, 4]);
    for n in 1..=4 {
        failing_round(&r, n);
    }
    r.handle_line(json!({ "jsonrpc": "2.0", "id": 4, "error": { "code": -32000, "message": "busy" } }).to_string());
    assert!(rx.try_recv().is_err(), "four failures are not a loop");
    failing_round(&r, 5);
    assert!(rx.try_recv().is_ok(), "the four counted before the rejection still count");
    r.outstanding_prompt_ids_clone.lock().unwrap().insert(5);
    r.handle_line(json!({ "jsonrpc": "2.0", "id": 5, "error": { "code": -32000, "message": "busy" } }).to_string());
    for n in 6..=10 {
        failing_round(&r, n);
    }
    assert!(rx.try_recv().is_err(), "the turn was cancelled once and a rejected prompt does not cancel it again");
    // The last prompt running answers: the turn is over and the guard looks again.
    r.handle_line(json!({ "jsonrpc": "2.0", "id": 3, "result": { "stopReason": "cancelled" } }).to_string());
    for n in 11..=15 {
        failing_round(&r, n);
    }
    assert!(rx.try_recv().is_ok(), "the next turn is watched");
}

#[tokio::test]
async fn nothing_is_watched_while_a_loaded_session_replays() {
    let (r, mut rx) = reader();
    r.inner_clone.lock().unwrap().loading_session = Some("old".into());
    for n in 1..=6 {
        failing_round(&r, n);
    }
    assert!(rx.try_recv().is_err(), "an earlier conversation's failures are history, not a loop");
}

fn prompt_sent(rx: &mut mpsc::Receiver<String>) -> (u64, String) {
    let sent: serde_json::Value = serde_json::from_str(&rx.try_recv().expect("a session/prompt")).unwrap();
    assert_eq!(sent["method"], "session/prompt");
    (sent["id"].as_u64().unwrap(), sent["params"]["prompt"][0]["text"].as_str().unwrap().to_string())
}

/// A held message takes its place in the queue like any other, so live messages that keep coming don't keep it out,
/// and it says it is written only when its prompt goes.
#[tokio::test]
async fn a_held_message_among_live_ones_goes_at_the_turns_end_and_only_then_says_written() {
    use crate::backend::message_origin::{MessageOrigin, RecordOrigin};
    use crate::backend::reactive::queued_copy::{QueuedCopy, QueuedEnd};
    let c = AcpController::new("tab".into(), "held-queue-block".into(), None, None, None, None);
    let (tx, mut rx) = mpsc::channel(32);
    {
        let mut inner = c.inner.lock().unwrap();
        inner.stdin_tx = Some(tx);
        inner.session_id = Some("sess-1".into());
    }
    let r = reader_of(&c);
    let live = |text: &str| c.submit_input(BlockInputUnion::data(text.as_bytes().to_vec())).unwrap();
    live("first");
    let (first_id, _) = prompt_sent(&mut rx);
    let (copy, ticket) = QueuedCopy::new();
    let mut origin = MessageOrigin::system();
    origin.copy = copy;
    live("live one");
    let held = c.send_message_from("held".to_string(), None, Some(&RecordOrigin::new(origin))).unwrap();
    live("live two");
    assert_eq!(held, SendOutcome::Deferred);
    assert!(ticket.is_queued());
    assert_eq!(ticket.end(), None, "queued, not written: its copy stays");

    r.handle_line(json!({ "jsonrpc": "2.0", "id": first_id, "result": { "stopReason": "end_turn" } }).to_string());
    let (_, text) = prompt_sent(&mut rx);
    assert_eq!(text, "live one\n\nheld\n\nlive two");
    assert_eq!(ticket.end(), Some(QueuedEnd::Written));
}

/// An agent that takes one prompt at a time (dsh) refuses a second with "a prompt is already in flight", and the
/// message was lost while the sender was told it was delivered: it waits for the turn's end instead (#49083).
#[tokio::test]
async fn a_message_sent_during_a_turn_waits_for_its_end_and_goes_then_as_the_next_prompt() {
    let c = AcpController::new("tab".into(), "brake-block".into(), None, None, None, None);
    let (tx, mut rx) = mpsc::channel(32);
    {
        let mut inner = c.inner.lock().unwrap();
        inner.stdin_tx = Some(tx);
        inner.session_id = Some("sess-1".into());
    }
    let r = reader_of(&c);
    assert_eq!(c.submit_input(BlockInputUnion::data(b"first".to_vec())).unwrap(), SendOutcome::Sent);
    let (first_id, text) = prompt_sent(&mut rx);
    assert_eq!(text, "first");

    assert_eq!(c.submit_input(BlockInputUnion::data(b"second".to_vec())).unwrap(), SendOutcome::Deferred, "the answer says it waits");
    assert_eq!(c.submit_input(BlockInputUnion::data(b"third".to_vec())).unwrap(), SendOutcome::Deferred);
    assert!(rx.try_recv().is_err(), "nothing is sent while the first prompt is in flight");

    r.handle_line(json!({ "jsonrpc": "2.0", "id": first_id, "result": { "stopReason": "end_turn" } }).to_string());
    let (next_id, text) = prompt_sent(&mut rx);
    assert_eq!(text, "second\n\nthird", "what arrived during the turn goes as one prompt");
    assert_ne!(next_id, first_id);
    assert!(c.health_monitor.is_active_turn(), "the queued prompt starts the next turn");
    assert_eq!(*c.outstanding_prompt_ids.lock().unwrap(), HashSet::from([next_id]));
    assert!(c.inner.lock().unwrap().pending_prompt.is_none());

    r.handle_line(json!({ "jsonrpc": "2.0", "id": next_id, "result": { "stopReason": "end_turn" } }).to_string());
    assert!(rx.try_recv().is_err(), "nothing more is waiting");
    assert!(!c.health_monitor.is_active_turn());
    assert_eq!(c.submit_input(BlockInputUnion::data(b"after".to_vec())).unwrap(), SendOutcome::Sent, "an idle agent gets it at once");
}

/// What waits for a note on a queued message runs when the queue is written, not when the message is taken.
#[tokio::test]
async fn a_note_on_a_queued_acp_message_is_delivered_when_the_queue_is_written() {
    use crate::backend::reactive::held_notes;
    use std::sync::atomic::{AtomicBool, Ordering};
    let block = "queued-note-block";
    let c = AcpController::new("tab".into(), block.into(), None, None, None, None);
    let (tx, mut rx) = mpsc::channel(32);
    {
        let mut inner = c.inner.lock().unwrap();
        inner.stdin_tx = Some(tx);
        inner.session_id = Some("sess-1".into());
    }
    // The reader has to be this pane's: it is what says a prompt was written for the notes that wait on it.
    let mut r = reader_of(&c);
    r.block_id_stdout = block.into();
    c.submit_input(BlockInputUnion::data(b"first".to_vec())).unwrap();
    let (first_id, _) = prompt_sent(&mut rx);
    held_notes::hold(block, "queued-note", "[AgentMux] a bulletin");
    let seen = std::sync::Arc::new(AtomicBool::new(false));
    let flag = seen.clone();
    held_notes::when_delivered(block, "queued-note", "[AgentMux] a bulletin", move || flag.store(true, Ordering::SeqCst));
    let (message, attached) = held_notes::attach(block, "second");
    assert_eq!(c.submit_input(BlockInputUnion::data(message.into_bytes())).unwrap(), SendOutcome::Deferred);
    attached.queued();
    assert!(!seen.load(Ordering::SeqCst), "nothing has been written yet");
    r.handle_line(json!({ "jsonrpc": "2.0", "id": first_id, "result": { "stopReason": "end_turn" } }).to_string());
    assert!(prompt_sent(&mut rx).1.contains("a bulletin"));
    assert!(seen.load(Ordering::SeqCst), "written now");
}

/// The turn ends by an error (the agent refused the prompt): a message queued behind it still goes.
#[tokio::test]
async fn a_message_queued_behind_a_turn_that_ends_in_an_error_still_goes() {
    let c = AcpController::new("tab".into(), "brake-block".into(), None, None, None, None);
    let (tx, mut rx) = mpsc::channel(32);
    {
        let mut inner = c.inner.lock().unwrap();
        inner.stdin_tx = Some(tx);
        inner.session_id = Some("sess-1".into());
    }
    let r = reader_of(&c);
    c.submit_input(BlockInputUnion::data(b"first".to_vec())).unwrap();
    let (first_id, _) = prompt_sent(&mut rx);
    c.submit_input(BlockInputUnion::data(b"second".to_vec())).unwrap();
    r.handle_line(json!({ "jsonrpc": "2.0", "id": first_id, "error": { "code": -32000, "message": "model error" } }).to_string());
    assert_eq!(prompt_sent(&mut rx).1, "second");
}

/// A Vertex prompt whose send fails (the stdin writer is gone): the reservation is released, the message
/// waits in the queue for the next flush, and the outcome is `Deferred` — acknowledged and recorded by
/// the caller like any queued message, but never reported `Sent` while nothing is in flight. A retry of
/// the same words then goes as the one queued copy, not two joined together.
#[tokio::test]
async fn a_vertex_prompt_that_cannot_be_written_is_queued_and_reported_deferred_not_sent() {
    let c = AcpController::new("tab".into(), "brake-block".into(), None, None, None, None);
    let (tx, rx) = mpsc::channel(32);
    {
        let mut inner = c.inner.lock().unwrap();
        inner.stdin_tx = Some(tx);
        inner.session_id = Some("sess-1".into());
        // The reservation this prompt's send carries (a fresh controller's first prompt id is 1).
        inner.vertex_reservations.insert(1, 424242);
    }
    drop(rx); // the stdin writer is gone: every write fails
    assert_eq!(c.submit_input(BlockInputUnion::data(b"hello vertex".to_vec())).unwrap(), SendOutcome::Deferred, "queued, not sent");
    {
        let inner = c.inner.lock().unwrap();
        assert_eq!(inner.pending_prompt.as_deref(), Some("hello vertex"), "queued for the next flush, not lost");
        assert!(inner.vertex_reservations.is_empty(), "the unsent prompt's reservation is released, not held");
    }
    assert!(c.outstanding_prompt_ids.lock().unwrap().is_empty(), "nothing is left outstanding");
    assert!(!c.health_monitor.is_active_turn(), "no turn is marked active for a prompt that never went out");
    // The writer is back and the caller retries the same words: one copy goes, not the queued copy joined to it.
    let (tx, mut rx) = mpsc::channel(32);
    c.inner.lock().unwrap().stdin_tx = Some(tx);
    assert_eq!(c.submit_input(BlockInputUnion::data(b"hello vertex".to_vec())).unwrap(), SendOutcome::Sent);
    assert_eq!(prompt_sent(&mut rx).1, "hello vertex");
}

/// A retry of the same words that fails too must leave the queued message's disk copy: it is written only once the
/// words reach the agent.
#[tokio::test]
async fn a_retry_that_cannot_be_written_either_keeps_the_queued_messages_copy() {
    use crate::backend::message_origin::{MessageOrigin, RecordOrigin};
    use crate::backend::reactive::queued_copy::{QueuedCopy, QueuedEnd};
    let c = AcpController::new("tab".into(), "brake-block".into(), None, None, None, None);
    let (tx, rx) = mpsc::channel(32);
    let (copy, ticket) = QueuedCopy::new();
    let mut origin = MessageOrigin::from_sender("some-agent");
    origin.copy = copy;
    {
        let mut inner = c.inner.lock().unwrap();
        inner.stdin_tx = Some(tx);
        inner.session_id = Some("sess-1".into());
        inner.vertex_reservations.insert(1, 424242);
        inner.pending_prompt = Some(crate::backend::blockcontroller::waiting_prompt::WaitingPrompt::new("hello".to_string(), Some(RecordOrigin::new(origin))));
        inner.pending_failed_write = true;
    }
    drop(rx);
    assert_eq!(c.submit_input(BlockInputUnion::data(b"hello".to_vec())).unwrap(), SendOutcome::Deferred);
    assert_eq!(ticket.end(), None, "not written, so its copy stays");
    let (tx, mut rx) = mpsc::channel(32);
    c.inner.lock().unwrap().stdin_tx = Some(tx);
    assert_eq!(c.submit_input(BlockInputUnion::data(b"hello".to_vec())).unwrap(), SendOutcome::Sent);
    assert_eq!(prompt_sent(&mut rx).1, "hello", "one copy");
    assert_eq!(ticket.end(), Some(QueuedEnd::Written));
}

/// The dedup above is only for a failed-send copy: a message queued the ordinary way (behind a turn)
/// and a second, identical message sent after are two messages the person sent, and both go.
#[tokio::test]
async fn an_ordinary_queued_message_and_an_identical_later_one_both_go() {
    let c = AcpController::new("tab".into(), "brake-block".into(), None, None, None, None);
    let (tx, mut rx) = mpsc::channel(32);
    {
        let mut inner = c.inner.lock().unwrap();
        inner.stdin_tx = Some(tx);
        inner.session_id = Some("sess-1".into());
        inner.pending_prompt = Some("hi".to_string().into());
    }
    assert_eq!(c.submit_input(BlockInputUnion::data(b"hi".to_vec())).unwrap(), SendOutcome::Sent);
    assert_eq!(prompt_sent(&mut rx).1, "hi\n\nhi", "neither copy is dropped as a retry");
}

/// The process is gone when the turn ends: the message stays queued for the next start, which sends it.
#[tokio::test]
async fn a_queued_message_stays_queued_when_the_process_is_gone_at_the_turns_end() {
    let c = AcpController::new("tab".into(), "brake-block".into(), None, None, None, None);
    let (tx, mut rx) = mpsc::channel(32);
    {
        let mut inner = c.inner.lock().unwrap();
        inner.stdin_tx = Some(tx);
        inner.session_id = Some("sess-1".into());
    }
    let r = reader_of(&c);
    c.submit_input(BlockInputUnion::data(b"first".to_vec())).unwrap();
    let (first_id, _) = prompt_sent(&mut rx);
    c.submit_input(BlockInputUnion::data(b"second".to_vec())).unwrap();
    c.inner.lock().unwrap().stdin_tx = None;
    r.handle_line(json!({ "jsonrpc": "2.0", "id": first_id, "result": { "stopReason": "end_turn" } }).to_string());
    assert_eq!(c.inner.lock().unwrap().pending_prompt.as_deref(), Some("second"));
    assert!(c.outstanding_prompt_ids.lock().unwrap().is_empty());
    assert!(!c.health_monitor.is_active_turn());
}

/// A message that arrives after the turn ended, before the queue was flushed, goes first with what waited, in one
/// prompt; the flush then finds a turn in flight and sends nothing (a second prompt would be refused).
#[tokio::test]
async fn a_message_between_the_turns_end_and_the_flush_takes_the_queue_with_it() {
    let c = AcpController::new("tab".into(), "brake-block".into(), None, None, None, None);
    let (tx, mut rx) = mpsc::channel(32);
    {
        let mut inner = c.inner.lock().unwrap();
        inner.stdin_tx = Some(tx);
        inner.session_id = Some("sess-1".into());
    }
    let r = reader_of(&c);
    c.submit_input(BlockInputUnion::data(b"first".to_vec())).unwrap();
    let (first_id, _) = prompt_sent(&mut rx);
    c.submit_input(BlockInputUnion::data(b"queued".to_vec())).unwrap();
    // The reader has emptied the outstanding set and not yet flushed.
    c.outstanding_prompt_ids.lock().unwrap().remove(&first_id);
    assert_eq!(c.submit_input(BlockInputUnion::data(b"late".to_vec())).unwrap(), SendOutcome::Sent);
    assert_eq!(prompt_sent(&mut rx).1, "queued\n\nlate");
    r.flush_queued_prompt();
    assert!(rx.try_recv().is_err(), "nothing is sent while that prompt is in flight");
    assert!(c.inner.lock().unwrap().pending_prompt.is_none());
}

/// The flush leaves the queue alone while a prompt is in flight.
#[tokio::test]
async fn the_flush_waits_while_a_prompt_is_in_flight() {
    let c = AcpController::new("tab".into(), "brake-block".into(), None, None, None, None);
    let (tx, mut rx) = mpsc::channel(32);
    {
        let mut inner = c.inner.lock().unwrap();
        inner.stdin_tx = Some(tx);
        inner.session_id = Some("sess-1".into());
        inner.pending_prompt = Some("queued".to_string().into());
    }
    c.outstanding_prompt_ids.lock().unwrap().insert(9);
    reader_of(&c).flush_queued_prompt();
    assert!(rx.try_recv().is_err());
    assert_eq!(c.inner.lock().unwrap().pending_prompt.as_deref(), Some("queued"));
}

fn controller_in_session(block: &str) -> (AcpController, mpsc::Receiver<String>) {
    let c = AcpController::new("tab".into(), block.into(), None, None, None, None);
    let (tx, rx) = mpsc::channel(32);
    c.set_session_for_test(tx, "sess-1");
    (c, rx)
}

fn reader_for(c: &AcpController, block: &str) -> AcpStdoutReader {
    let mut r = reader_of(c);
    r.block_id_stdout = block.into();
    r
}

fn usage(used: u64) -> String {
    json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "update": { "sessionUpdate": "usage_update", "used": used, "size": 256_000 } } }).to_string()
}

fn end_turn(id: u64) -> String {
    json!({ "jsonrpc": "2.0", "id": id, "result": { "stopReason": "end_turn" } }).to_string()
}

fn announce(names: &[&str]) -> String {
    let cmds: Vec<_> = names.iter().map(|n| json!({ "name": n, "description": "x" })).collect();
    json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "update": { "sessionUpdate": "available_commands_update", "availableCommands": cmds } } }).to_string()
}

/// The agent's usage feeds the reading, and the turn's clean end holds the note naming what its harness can do.
#[tokio::test]
async fn a_turn_end_over_the_hint_size_holds_the_note_for_what_the_harness_offers() {
    for (names, expect_compact) in [(vec!["init", "review"], false), (vec!["init", "compact"], true)] {
        let block = format!("acp-hint-{}", uuid::Uuid::new_v4());
        let (c, mut rx) = controller_in_session(&block);
        let r = reader_for(&c, &block);
        r.handle_line(announce(&names));
        c.submit_input(BlockInputUnion::data(b"work".to_vec())).unwrap();
        let (id, _) = prompt_sent(&mut rx);
        r.handle_line(usage(130_000));
        assert_eq!(crate::backend::context_reading::get(&block).and_then(|x| x.tokens), Some(130_000));
        r.handle_line(end_turn(id));
        let (message, _held) = crate::backend::reactive::held_notes::attach(&block, "next");
        assert!(message.contains("Your context is 130K of 256K tokens."), "{message}");
        assert_eq!(message.contains("Agents compact"), expect_compact, "{message}");
        crate::backend::context_reading::forget(&block);
    }
}

/// A turn that ends in an error gives no hint.
#[tokio::test]
async fn a_turn_that_ends_in_an_error_holds_no_note() {
    let block = format!("acp-hint-{}", uuid::Uuid::new_v4());
    let (c, mut rx) = controller_in_session(&block);
    let r = reader_for(&c, &block);
    c.submit_input(BlockInputUnion::data(b"work".to_vec())).unwrap();
    let (id, _) = prompt_sent(&mut rx);
    r.handle_line(usage(130_000));
    r.handle_line(json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32603, "message": "model error" } }).to_string());
    let (message, _held) = crate::backend::reactive::held_notes::attach(&block, "next");
    assert_eq!(message, "next");
    crate::backend::context_reading::forget(&block);
}

/// A new process has announced nothing yet: the commands of the old one don't count for it.
#[tokio::test]
async fn the_announced_commands_are_forgotten_when_the_agent_starts_again() {
    let block = format!("acp-cmds-{}", uuid::Uuid::new_v4());
    let (c, _rx) = controller_in_session(&block);
    let r = reader_for(&c, &block);
    r.handle_line(announce(&["/compact"]));
    assert!(r.offers_compaction(), "a leading slash is not part of the name");
    c.inner.lock().unwrap().announced_commands = None;
    assert!(!r.offers_compaction());
}

/// The flush cannot enqueue (the writer has gone): what was queued stays queued for the next start.
#[tokio::test]
async fn a_queue_the_flush_cannot_enqueue_stays_queued() {
    let block = format!("acp-flush-{}", uuid::Uuid::new_v4());
    let (c, rx) = controller_in_session(&block);
    let r = reader_for(&c, &block);
    c.inner.lock().unwrap().pending_prompt = Some("queued".to_string().into());
    drop(rx);
    r.flush_queued_prompt();
    assert_eq!(c.inner.lock().unwrap().pending_prompt.as_deref(), Some("queued"));
    assert!(c.outstanding_prompt_ids.lock().unwrap().is_empty());
    assert!(!c.health_monitor.is_active_turn());
}

/// What each pinned harness announced in a recorded probe, and so whether AgentMux offers its agents compaction: only
/// OpenCode answers `session/new` signed out, with commands that do not include `compact`; the others announce nothing
/// there (dsh) or need a sign-in first (Pi, Copilot, Grok), so nothing is offered yet. Hermes, started with an endpoint
/// configured, announces `compact`.
#[tokio::test]
async fn the_recorded_harness_answers_say_what_each_announces() {
    let fixtures: [(&str, &str, Option<Vec<&str>>); 6] = [
        ("dsh", include_str!("acp_fixtures/dsh-0.2.2-rc.5-signed-out.jsonl"), None),
        ("pi", include_str!("acp_fixtures/pi-acp-0.0.36-signed-out.jsonl"), None),
        ("grok", include_str!("acp_fixtures/grok-1.0.92-signed-out.jsonl"), None),
        ("copilot", include_str!("acp_fixtures/copilot-1.0.122-signed-out.jsonl"), None),
        ("opencode", include_str!("acp_fixtures/opencode-1.19.6-signed-out.jsonl"), Some(vec!["customize-opencode", "init", "review"])),
        // Hermes answers `session/new` with an endpoint configured and announces `compact`: it is offered compaction.
        ("hermes", include_str!("acp_fixtures/hermes-0.19.0-custom-endpoint.jsonl"), Some(vec!["help", "model", "tools", "context", "reset", "compact", "steer", "queue", "version"])),
    ];
    for (name, lines, announced) in fixtures {
        let c = AcpController::new("tab".into(), format!("acp-fixture-{name}"), None, None, None, None);
        let r = reader_of(&c);
        for line in lines.lines() {
            r.handle_line(line.to_string());
        }
        assert_eq!(c.inner.lock().unwrap().announced_commands.as_ref().map(|v| v.iter().map(|c| c.name.as_str()).collect::<Vec<_>>()), announced, "{name}");
        assert_eq!(r.offers_compaction(), name == "hermes", "{name}: compaction is offered when `compact` is announced");
    }
}

/// A harness announces what it can do before it answers `session/load`: those commands count, because a restored agent
/// would otherwise refuse `Agents compact` until the harness happened to announce them again (#8943).
#[tokio::test]
async fn commands_announced_while_a_session_loads_are_kept() {
    let c = AcpController::new("tab".into(), "acp-load".into(), None, None, None, None);
    let r = reader_of(&c);
    {
        let mut inner = c.inner.lock().unwrap();
        inner.loading_session = Some("old-sid".into());
        inner.session_request_id = Some(5);
    }
    r.handle_line(announce(&["compact"]));
    assert!(r.offers_compaction(), "announced during the replay");
}

/// The compaction is the `/compact` prompt's, and only that prompt's end finishes it: an error answering another prompt
/// while it runs neither drops it nor ends it (#8943).
#[tokio::test]
async fn a_compaction_belongs_to_the_prompt_that_carried_it() {
    let block = format!("acp-compact-{}", uuid::Uuid::new_v4());
    let (c, mut rx) = controller_in_session(&block);
    let r = reader_for(&c, &block);
    r.handle_line(usage(400_000));
    crate::backend::context_reading::begin_acp_compaction(&block);
    c.submit_input(BlockInputUnion::data(b"/compact".to_vec())).unwrap();
    let (id, text) = prompt_sent(&mut rx);
    assert_eq!(text, "/compact");
    r.handle_line(json!({ "jsonrpc": "2.0", "id": id + 100, "error": { "code": -32603, "message": "an earlier prompt" } }).to_string());
    assert!(crate::backend::context_reading::get(&block).is_some_and(|x| x.compacting), "still compacting");
    r.handle_line(usage(390_000));
    r.handle_line(end_turn(id));
    r.handle_line(usage(60_000));
    let (message, _held) = crate::backend::reactive::held_notes::attach(&block, "next");
    assert!(message.contains("Compacted: 400K to 60K tokens."), "{message}");
    crate::backend::context_reading::forget(&block);
}

/// `Agents fresh` forgets the saved session, so the launch that follows asks every harness for `session/new` and not
/// `session/resume` of the old one: checked against each harness's recorded `initialize` answer, where the same answer
/// with a saved session asks to load or resume it.
#[tokio::test]
async fn after_a_fresh_start_every_recorded_harness_is_asked_for_a_new_session() {
    let fixtures = [
        ("dsh", include_str!("acp_fixtures/dsh-0.2.2-rc.5-signed-out.jsonl")),
        ("pi", include_str!("acp_fixtures/pi-acp-0.0.36-signed-out.jsonl")),
        ("grok", include_str!("acp_fixtures/grok-1.0.92-signed-out.jsonl")),
        ("copilot", include_str!("acp_fixtures/copilot-1.0.122-signed-out.jsonl")),
        ("opencode", include_str!("acp_fixtures/opencode-1.19.6-signed-out.jsonl")),
        ("hermes", include_str!("acp_fixtures/hermes-0.19.0-custom-endpoint.jsonl")),
    ];
    for (name, lines) in fixtures {
        let initialized = lines.lines().find(|l| l.contains("\"agentCapabilities\"")).expect("the initialize answer");
        let method_after = |saved: Option<&str>| {
            let c = AcpController::new("tab".into(), format!("acp-fresh-{name}"), None, None, None, None);
            let (tx, mut rx) = mpsc::channel(8);
            {
                let mut inner = c.inner.lock().unwrap();
                inner.stdin_tx = Some(tx);
                inner.init_request_id = Some(1);
                inner.resume_session_id = saved.map(str::to_string);
            }
            reader_of(&c).handle_line(initialized.to_string());
            serde_json::from_str::<serde_json::Value>(&rx.try_recv().expect("a session request")).unwrap()["method"].as_str().unwrap().to_string()
        };
        assert_eq!(method_after(None), "session/new", "{name}: a fresh start opens a new session");
        assert_ne!(method_after(Some("old-sid")), "session/new", "{name}: a saved session would be taken back");
    }
}

/// Asking for a new session clears what the pane's last one held, so its first reading is not taken for a compaction;
/// asking to take the old one back keeps it.
#[tokio::test]
async fn a_new_session_clears_the_context_reading_and_a_saved_one_keeps_it() {
    let lines = include_str!("acp_fixtures/grok-1.0.92-signed-out.jsonl");
    let initialized = lines.lines().find(|l| l.contains("\"agentCapabilities\"")).expect("the initialize answer");
    for (saved, kept) in [(None, None), (Some("old-sid"), Some(200_000))] {
        let block = format!("acp-new-{}", uuid::Uuid::new_v4());
        let c = AcpController::new("tab".into(), block.clone(), None, None, None, None);
        let (tx, mut rx) = mpsc::channel(8);
        {
            let mut inner = c.inner.lock().unwrap();
            inner.stdin_tx = Some(tx);
            inner.init_request_id = Some(1);
            inner.resume_session_id = saved.map(str::to_string);
        }
        let r = reader_for(&c, &block);
        r.handle_line(usage(200_000));
        r.handle_line(initialized.to_string());
        rx.try_recv().expect("a session request");
        assert_eq!(crate::backend::context_reading::get(&block).unwrap().tokens, kept, "saved: {saved:?}");
        crate::backend::context_reading::forget(&block);
    }
}

/// An agent that asks for Application Default Credentials (`AGY_ADC_AUTH`) is asked to `authenticate` once `initialize` is
/// answered, and its session request goes only after that answer; a refusal opens no session. One that asks for nothing
/// goes straight to the session request.
#[tokio::test]
async fn an_agent_on_adc_authenticates_before_its_session_opens() {
    let initialized = r#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1,"agentCapabilities":{"loadSession":true}}}"#;
    let start = |adc: bool| {
        let c = AcpController::new("tab".into(), format!("acp-adc-{adc}"), None, None, None, None);
        let (tx, rx) = mpsc::channel(8);
        {
            let mut inner = c.inner.lock().unwrap();
            inner.stdin_tx = Some(tx);
            inner.init_request_id = Some(1);
            if adc {
                inner.mcp_env.insert("AGY_ADC_AUTH".into(), "true".into());
            }
        }
        reader_of(&c).handle_line(initialized.to_string());
        (c, rx)
    };
    let take = |rx: &mut mpsc::Receiver<String>| serde_json::from_str::<serde_json::Value>(&rx.try_recv().expect("a request")).unwrap();

    let (_c, mut rx) = start(false);
    assert_eq!(take(&mut rx)["method"], "session/new", "no ADC: no extra step");

    let (c2, mut rx2) = start(true);
    let auth = take(&mut rx2);
    assert_eq!((auth["method"].as_str(), auth["params"]["methodId"].as_str()), (Some("authenticate"), Some("agent-platform")));
    assert!(rx2.try_recv().is_err(), "the session request waits for the answer");
    reader_of(&c2).handle_line(json!({ "jsonrpc": "2.0", "id": auth["id"], "result": {} }).to_string());
    assert_eq!(take(&mut rx2)["method"], "session/new", "signed in: the session opens");

    let (c3, mut rx3) = start(true);
    let auth = take(&mut rx3);
    reader_of(&c3).handle_line(json!({ "jsonrpc": "2.0", "id": auth["id"], "error": { "code": -32603, "message": "could not find default credentials" } }).to_string());
    assert!(rx3.try_recv().is_err(), "refused: no session is asked for");
    assert!(c3.inner.lock().unwrap().session_failed);
}

/// `Agents compact` is offered by what the harness announced: a `compact` with an input hint takes a focus, one
/// without takes none, and a harness that announced no `compact` is refused with what to do instead.
#[tokio::test]
async fn the_compaction_request_follows_what_the_harness_announced() {
    let c = AcpController::new("tab".into(), "acp-request".into(), None, None, None, None);
    let r = reader_of(&c);
    assert_eq!(c.compaction_request(), Err(crate::backend::context_reading::ACP_NO_COMPACT));
    r.handle_line(announce(&["init", "review"]));
    assert_eq!(c.compaction_request(), Err(crate::backend::context_reading::ACP_NO_COMPACT));
    r.handle_line(announce(&["compact"]));
    assert_eq!(c.compaction_request(), Ok(false));
    r.handle_line(json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "update": { "sessionUpdate": "available_commands_update", "availableCommands": [{ "name": "compact", "description": "x", "input": { "hint": "instructions" } }] } } }).to_string());
    assert_eq!(c.compaction_request(), Ok(true));
}

fn one_turn(r: &AcpStdoutReader, c: &AcpController, rx: &mut mpsc::Receiver<String>, text: &str, used: u64) {
    c.submit_input(BlockInputUnion::data(text.as_bytes().to_vec())).unwrap();
    let (id, sent) = prompt_sent(rx);
    assert_eq!(sent, text);
    r.handle_line(usage(used));
    r.handle_line(end_turn(id));
}

/// Reaching `agent:compactat` (600K when unset) sends one `/compact` after the turn. A later turn still over the
/// line sends none; dropping under it and crossing again sends one more. The count is the manual compact's.
#[tokio::test]
async fn crossing_the_compact_point_sends_one_compact_after_the_turn() {
    let block = format!("acp-auto-{}", uuid::Uuid::new_v4());
    let (c, mut rx) = controller_in_session(&block);
    let r = reader_for(&c, &block);
    r.handle_line(announce(&["compact"]));
    one_turn(&r, &c, &mut rx, "work", 599_999);
    assert!(rx.try_recv().is_err(), "under the point");
    one_turn(&r, &c, &mut rx, "work", 600_000);
    let (cid, text) = prompt_sent(&mut rx);
    assert_eq!(text, "/compact");
    assert!(crate::backend::context_reading::get(&block).is_some_and(|x| x.compacting));
    r.handle_line(usage(610_000));
    r.handle_line(end_turn(cid));
    r.handle_line(usage(610_000));
    assert_eq!(crate::backend::context_reading::get(&block).unwrap().compactions, 1);
    let (message, _held) = crate::backend::reactive::held_notes::attach(&block, "next");
    assert!(message.contains("still 610K"), "{message}");
    one_turn(&r, &c, &mut rx, "work", 620_000);
    assert!(rx.try_recv().is_err(), "still over the line");
    one_turn(&r, &c, &mut rx, "work", 100_000);
    one_turn(&r, &c, &mut rx, "work", 600_000);
    assert_eq!(prompt_sent(&mut rx).1, "/compact");
    crate::backend::context_reading::forget(&block);
}

/// After the session's first turn, silence means it can't be compacted. A later `compact` clears that;
/// a list without it sets it again. An error turn counts. Nothing is sent, including before the turn.
#[tokio::test]
async fn a_harness_without_the_compact_command_gets_none() {
    let block = format!("acp-auto-{}", uuid::Uuid::new_v4());
    let (c, mut rx) = controller_in_session(&block);
    let r = reader_for(&c, &block);
    let note = || crate::backend::context_reading::get(&block).and_then(|reading| crate::backend::context_reading::acp_compact_note(&reading));
    assert_eq!(note(), None, "before any turn");
    c.submit_input(BlockInputUnion::data(b"work".to_vec())).unwrap();
    let (id, _) = prompt_sent(&mut rx);
    r.handle_line(json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32603, "message": "model error" } }).to_string());
    assert_eq!(note(), Some(crate::backend::context_reading::ACP_NO_COMPACT));
    assert!(rx.try_recv().is_err(), "an error turn sends nothing");
    r.handle_line(announce(&["compact"]));
    assert_eq!(note(), None, "a compact command clears it");
    r.handle_line(announce(&["init", "review"]));
    assert_eq!(note(), Some(crate::backend::context_reading::ACP_NO_COMPACT));
    one_turn(&r, &c, &mut rx, "work", 700_000);
    assert!(rx.try_recv().is_err(), "a list without compact sends nothing");
    crate::backend::context_reading::forget(&block);
}

/// An open session on a Hermes that has said which models it lists, in the older `models` block.
fn hermes_session(models: &[&str], current: &str) -> (AcpController, AcpStdoutReader, mpsc::Receiver<String>) {
    let c = AcpController::new("tab".into(), "brake-hermes-block".into(), None, None, None, None);
    let (tx, rx) = mpsc::channel(32);
    c.set_session_for_test(tx, "sess-h");
    let r = reader_of(&c);
    let listed: Vec<serde_json::Value> = models.iter().map(|m| json!({ "modelId": m, "name": m, "description": "Provider: OpenRouter" })).collect();
    r.handle_line(json!({ "jsonrpc": "2.0", "id": 2, "result": { "sessionId": "sess-h", "models": { "availableModels": listed, "currentModelId": current } } }).to_string());
    (c, r, rx)
}

fn shown_model(c: &AcpController) -> Option<String> {
    c.inner.lock().unwrap().harness.model.as_ref().map(|m| m.current.clone())
}

#[tokio::test]
async fn a_model_listed_in_the_models_block_is_switched_with_set_model_and_shown_once_taken() {
    let (c, r, mut rx) = hermes_session(&["openrouter:a/one", "openrouter:b/two"], "openrouter:a/one");
    assert_eq!(shown_model(&c).as_deref(), Some("openrouter:a/one"));
    let switch = c.switch_harness_option("model", "openrouter:b/two");
    let harness = async {
        let sent: serde_json::Value = serde_json::from_str(&rx.recv().await.unwrap()).unwrap();
        assert_eq!(sent["method"], "session/set_model");
        assert_eq!(sent["params"], json!({ "sessionId": "sess-h", "modelId": "openrouter:b/two" }));
        r.handle_line(json!({ "jsonrpc": "2.0", "id": sent["id"], "result": {} }).to_string());
    };
    let (result, ()) = tokio::join!(switch, harness);
    assert_eq!(result, Ok(()));
    assert_eq!(shown_model(&c).as_deref(), Some("openrouter:b/two"), "the pane shows the model it moved to");
    assert!(c.inner.lock().unwrap().option_switches.is_empty());
}

#[tokio::test]
async fn a_model_the_models_block_does_not_list_is_refused_before_anything_is_sent() {
    let (c, _r, mut rx) = hermes_session(&["openrouter:a/one"], "openrouter:a/one");
    let refused = c.switch_harness_option("model", "openrouter:z/not-listed").await;
    assert_eq!(refused, Err("the harness does not list openrouter:z/not-listed as a model".to_string()));
    assert!(rx.try_recv().is_err(), "nothing reached the harness");
    assert_eq!(shown_model(&c).as_deref(), Some("openrouter:a/one"));
}

#[tokio::test]
async fn a_refused_set_model_leaves_the_shown_model_as_it_was() {
    let (c, r, mut rx) = hermes_session(&["openrouter:a/one", "openrouter:b/two"], "openrouter:a/one");
    let switch = c.switch_harness_option("model", "openrouter:b/two");
    let harness = async {
        let sent: serde_json::Value = serde_json::from_str(&rx.recv().await.unwrap()).unwrap();
        r.handle_line(json!({ "jsonrpc": "2.0", "id": sent["id"], "error": { "code": -32602, "message": "unknown model" } }).to_string());
    };
    let (result, ()) = tokio::join!(switch, harness);
    assert_eq!(result, Err("unknown model".to_string()));
    assert_eq!(shown_model(&c).as_deref(), Some("openrouter:a/one"));
}

/// A pane whose picked model is not the one the session opens on is moved to it with `session/set_model`, and the pane then
/// shows the model it moved to (the answer carries no options), so a later pick of the first one is not skipped as current.
#[tokio::test]
async fn a_picked_model_applied_at_session_open_is_shown_once_the_harness_takes_it() {
    let block_id = uuid::Uuid::new_v4().to_string();
    let store = std::sync::Arc::new(crate::backend::storage::store::Store::open_in_memory().unwrap());
    let mut block = crate::backend::obj::Block { oid: block_id.clone(), ..Default::default() };
    block.meta.insert("agentProvider".into(), json!("hermes"));
    block.meta.insert(harness_options::CHOICE_META_KEY.into(), json!({ "model": "openrouter:b/two" }));
    store.insert(&mut block).unwrap();
    let c = AcpController::new("tab".into(), block_id.clone(), None, None, None, None);
    let (tx, mut rx) = mpsc::channel(32);
    c.set_session_for_test(tx, "sess-h");
    let mut r = reader_of(&c);
    r.block_id_stdout = block_id.clone();
    r.mstore_clone = Some(store.clone());

    let listed = json!([{ "modelId": "openrouter:a/one", "name": "a/one" }, { "modelId": "openrouter:b/two", "name": "b/two" }]);
    r.handle_line(json!({ "jsonrpc": "2.0", "id": 2, "result": { "sessionId": "sess-h", "models": { "availableModels": listed, "currentModelId": "openrouter:a/one" } } }).to_string());
    let sent: serde_json::Value = serde_json::from_str(&rx.try_recv().expect("the picked model was sent")).unwrap();
    assert_eq!((sent["method"].as_str(), sent["params"]["modelId"].as_str()), (Some("session/set_model"), Some("openrouter:b/two")));
    assert_eq!(shown_model(&c).as_deref(), Some("openrouter:a/one"), "not shown as moved before the harness answers");

    r.handle_line(json!({ "jsonrpc": "2.0", "id": sent["id"], "result": {} }).to_string());
    assert_eq!(shown_model(&c).as_deref(), Some("openrouter:b/two"));
    assert!(c.inner.lock().unwrap().option_switches.is_empty(), "nothing is left waiting");
}

/// On a model route the harness runs the route's model: a model picked before it is neither switched to nor reported as
/// missing.
#[tokio::test]
async fn a_picked_model_is_not_applied_to_a_pane_on_a_route() {
    let block_id = uuid::Uuid::new_v4().to_string();
    let store = std::sync::Arc::new(crate::backend::storage::store::Store::open_in_memory().unwrap());
    let mut block = crate::backend::obj::Block { oid: block_id.clone(), ..Default::default() };
    block.meta.insert("agentProvider".into(), json!("grok"));
    block.meta.insert(harness_options::CHOICE_META_KEY.into(), json!({ "model": "grok-4.6" }));
    block.meta.insert(crate::backend::model_gateway::launch::BLOCK_META_KEY.into(), json!({ "route": "openrouter" }));
    store.insert(&mut block).unwrap();
    let c = AcpController::new("tab".into(), block_id.clone(), None, None, None, None);
    let (tx, mut rx) = mpsc::channel(32);
    c.set_session_for_test(tx, "sess-g");
    let mut r = reader_of(&c);
    r.block_id_stdout = block_id.clone();
    r.mstore_clone = Some(store.clone());

    let listed = json!([{ "modelId": "agentmux-route", "name": "A model (OpenRouter)" }]);
    r.handle_line(json!({ "jsonrpc": "2.0", "id": 2, "result": { "sessionId": "sess-g", "models": { "availableModels": listed, "currentModelId": "agentmux-route" } } }).to_string());
    assert!(rx.try_recv().is_err(), "no switch is asked of the harness");
    assert_eq!(shown_model(&c).as_deref(), Some("agentmux-route"));
}

/// The `cancelled` reply to a prompt srv asked to cancel (a replaced one) is not the harness answering: it must not end the
/// silence the "No answer yet" watch times for the prompt that took its place.
#[test]
fn the_cancelled_reply_to_a_prompt_srv_cancelled_is_not_an_answer() {
    let c = AcpController::new("tab".into(), "brake-block".into(), None, None, None, None);
    c.srv_cancelled_prompts.lock().unwrap().insert(7);
    let r = reader_of(&c);
    r.handle_line(json!({ "jsonrpc": "2.0", "id": 7, "result": { "stopReason": "cancelled" } }).to_string());
    assert_eq!(c.health_monitor.last_answer_ms(), None);
    r.handle_line(json!({ "jsonrpc": "2.0", "id": 8, "result": { "stopReason": "end_turn" } }).to_string());
    assert!(c.health_monitor.last_answer_ms().is_some(), "an answer to any other prompt still counts");
}

/// The `cancelled` reply to a prompt a message replaced must not reach the pane (it would end the replacement's turn); the reply
/// to the last prompt running, which the loop guard cancelled, is the turn's end and still does.
#[test]
fn a_replaced_prompts_reply_is_kept_from_the_pane_and_the_last_prompts_is_not() {
    let reply = json!({ "jsonrpc": "2.0", "id": 7, "result": { "stopReason": "cancelled" } });
    let cancelled = HashSet::from([7]);
    assert!(replaced_prompt_reply(&reply, &cancelled, &HashSet::from([9])), "the replacement is still outstanding");
    assert!(!replaced_prompt_reply(&reply, &cancelled, &HashSet::new()), "nothing else runs: the turn is over");
    assert!(!replaced_prompt_reply(&reply, &cancelled, &HashSet::from([7])), "the loop guard's cancel leaves the prompt itself outstanding: its reply is the turn's end");
    assert!(!replaced_prompt_reply(&reply, &HashSet::new(), &HashSet::from([9])), "srv cancelled nothing");
    let update = json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "update": { "sessionUpdate": "plan" } } });
    assert!(!replaced_prompt_reply(&update, &cancelled, &HashSet::from([9])));
}

/// A start over an agent whose process is running starts nothing: the resync after a sign-in and a message that finds the agent
/// not running both start it, and the second used to spawn a second process for the pane.
#[test]
fn a_start_over_a_running_agent_is_not_a_second_process() {
    let c = AcpController::new("tab".into(), "double-start-block".into(), None, None, None, None);
    let (tx, _rx) = mpsc::channel(32);
    c.set_session_for_test(tx, "sess-1");
    assert_eq!(c.ensure_started(Default::default()), Ok(()), "running: nothing is started");
    assert_eq!(Controller::start(&c, Default::default(), None, true), Ok(()), "a resync's start too, even forced");

    let stopped = AcpController::new("tab".into(), "double-start-block-2".into(), None, None, None, None);
    assert!(stopped.ensure_started(Default::default()).is_err(), "not running: it tries to start, and a pane with no command cannot");
}

/// agy's answer to a `session/prompt` that made calls: what the turn used, with its cached reads apart.
fn answer_with_usage() -> serde_json::Value {
    json!({ "jsonrpc": "2.0", "id": 3, "result": { "stopReason": "end_turn",
        "usage": { "inputTokens": 38926, "outputTokens": 603, "cachedReadTokens": 36315, "cachedWriteTokens": 0, "thoughtTokens": 215, "totalTokens": 75844 } } })
}

#[test]
fn a_vertex_turn_that_met_a_busy_answer_after_making_calls_is_settled_not_released() {
    let used = vertex_turn_usage(&answer_with_usage());
    assert!(used.is_some(), "the answer's usage is read");
    assert!(!release_vertex_booking(true, used.as_ref()), "calls were made before the busy answer: they were spent");
    assert!(release_vertex_booking(true, None), "a prompt turned away with nothing used is given back");
    assert!(!release_vertex_booking(false, None), "an answered turn is settled, at its estimate when it reported nothing");
    assert!(vertex_turn_usage(&json!({ "id": 3, "error": { "code": -32000 } })).is_none());
}

#[test]
fn the_prompts_open_when_the_agent_stops_hand_over_the_last_usage_its_turn_reported() {
    let c = AcpController::new("tab".into(), "usage-block".into(), None, None, None, None);
    let last = crate::backend::agy_vertex::usage::TurnUsage { input_tokens: 10, cached_read_tokens: 90, cached_write_tokens: 0, output_tokens: 4 };
    {
        let mut inner = c.inner.lock().unwrap();
        inner.vertex_reservations.insert(7, 101);
        inner.vertex_last_usage = Some(last);
        let (open, usage) = take_open_vertex_prompts(&mut inner);
        assert_eq!((open, usage), (vec![101], Some(last)));
        assert!(inner.vertex_reservations.is_empty() && inner.vertex_last_usage.is_none(), "taken once, not twice");
    }
}

#[test]
fn a_stopped_turn_is_looked_up_in_the_harness_log_only_when_it_is_the_one_open_and_reported_nothing() {
    let c = AcpController::new("tab".into(), "refused-block".into(), None, None, None, None);
    let used = crate::backend::agy_vertex::usage::TurnUsage { input_tokens: 9, cached_read_tokens: 1, cached_write_tokens: 0, output_tokens: 2 };
    let mut inner = c.inner.lock().unwrap();
    inner.current_pid = Some(77);
    assert_eq!(refusal_check(&inner, 1, None), None, "not a Vertex launch: no log to read");
    inner.agy_log_dir = Some(std::path::PathBuf::from("logs"));
    assert_eq!(refusal_check(&inner, 1, None), Some((std::path::PathBuf::from("logs"), 77)));
    assert_eq!(refusal_check(&inner, 1, Some(&used)), None, "a call was answered");
    assert_eq!(refusal_check(&inner, 2, None), None, "the log can't say which of two was refused");
    inner.in_container = true;
    assert_eq!(refusal_check(&inner, 1, None), None, "a container's logs are not on this disk");
}

#[test]
fn a_late_usage_update_after_an_answer_is_not_taken_for_the_next_turn() {
    let c = AcpController::new("tab".into(), "late-usage-block".into(), None, None, None, None);
    let late = crate::backend::agy_vertex::usage::TurnUsage { input_tokens: 500, cached_read_tokens: 0, cached_write_tokens: 0, output_tokens: 50 };
    let mut inner = c.inner.lock().unwrap();
    // The last turn answered and settled; then a usage_update of it arrived late.
    inner.vertex_last_usage = Some(late);
    // A new prompt is booked: it starts a new turn, so the late numbers are gone.
    register_vertex_reservation(&mut inner, 8, 202);
    assert!(inner.vertex_last_usage.is_none());
    // The provider turns it away as busy with nothing used: it is released, not settled on the old turn's numbers.
    let busy = json!({ "jsonrpc": "2.0", "id": 8, "error": { "code": -32000, "data": { "http_status": 429 } } });
    let usage = vertex_turn_usage(&busy).or(inner.vertex_last_usage.take());
    assert!(release_vertex_booking(true, usage.as_ref()));
}

#[test]
fn a_queued_prompt_behind_a_running_turn_leaves_the_running_turns_numbers_alone() {
    let c = AcpController::new("tab".into(), "queued-usage-block".into(), None, None, None, None);
    let running = crate::backend::agy_vertex::usage::TurnUsage { input_tokens: 9, cached_read_tokens: 1, cached_write_tokens: 0, output_tokens: 2 };
    let mut inner = c.inner.lock().unwrap();
    register_vertex_reservation(&mut inner, 1, 101);
    inner.vertex_last_usage = Some(running);
    register_vertex_reservation(&mut inner, 2, 102);
    assert_eq!(inner.vertex_last_usage, Some(running), "another prompt is open: the running turn keeps its numbers");
}

#[test]
fn an_answer_to_something_else_leaves_the_running_turns_numbers_alone() {
    let c = AcpController::new("tab".into(), "other-answer-block".into(), None, None, None, None);
    let running = crate::backend::agy_vertex::usage::TurnUsage { input_tokens: 9, cached_read_tokens: 1, cached_write_tokens: 0, output_tokens: 2 };
    let mut inner = c.inner.lock().unwrap();
    register_vertex_reservation(&mut inner, 3, 303);
    inner.vertex_last_usage = Some(running);
    // A model switch refused while the turn runs: its id has no booking.
    assert_eq!(take_resolved_booking(&mut inner, 4), (None, None));
    assert_eq!(inner.vertex_last_usage, Some(running));
    assert_eq!(take_resolved_booking(&mut inner, 3), (Some(303), Some(running)));
}

/// A controller of an agent billed on Vertex with no service account of its own (this computer's Google Cloud sign-in,
/// or a hand-set project), with its session open.
fn cloud_agent(block_id: &str, project: &str) -> (AcpController, mpsc::Receiver<String>) {
    let c = AcpController::new("tab".into(), block_id.into(), None, None, None, None);
    let (tx, rx) = mpsc::channel(32);
    {
        let mut inner = c.inner.lock().unwrap();
        inner.stdin_tx = Some(tx);
        inner.session_id = Some("sess-1".into());
        inner.vertex_project = Some(project.into());
    }
    (c, rx)
}

/// [`cloud_agent`] on a project its owner has not confirmed.
fn unconfirmed_cloud_agent() -> (AcpController, mpsc::Receiver<String>) {
    cloud_agent("brake-block", "proj-unconfirmed")
}

#[tokio::test]
async fn a_cloud_agent_without_a_service_account_waits_for_the_projects_confirmation() {
    let (c, mut rx) = unconfirmed_cloud_agent();
    let why = c.submit_input(BlockInputUnion::data(b"hello".to_vec())).unwrap_err();
    assert!(why.contains("owner confirmation") && why.contains("proj-unconfirmed"), "{why}");
    assert!(rx.try_recv().is_err(), "nothing billed went out");
    assert!(c.outstanding_prompt_ids.lock().unwrap().is_empty() && !c.health_monitor.is_active_turn());

    // Before the session opens the sender is told now, not after a "delivered".
    c.inner.lock().unwrap().session_id = None;
    let why = c.submit_input(BlockInputUnion::data(b"hello".to_vec())).unwrap_err();
    assert!(why.contains("owner confirmation"), "{why}");
    assert_eq!(crate::backend::agy_vertex::last_published_project().as_deref(), Some("proj-unconfirmed"), "offered in Settings");
    assert!(c.inner.lock().unwrap().pending_prompt.is_none(), "not queued");
}

#[tokio::test]
async fn a_cloud_agents_queued_message_waits_for_the_confirmation_too() {
    let (c, mut rx) = unconfirmed_cloud_agent();
    c.inner.lock().unwrap().pending_prompt = Some("queued".to_string().into());
    c.outstanding_prompt_ids.lock().unwrap().insert(99);
    reader_of(&c).handle_line(json!({ "jsonrpc": "2.0", "id": 99, "result": { "stopReason": "end_turn" } }).to_string());
    assert!(rx.try_recv().is_err(), "nothing billed went out");
    assert_eq!(c.inner.lock().unwrap().pending_prompt.as_deref(), Some("queued"), "kept, not lost");
    assert_eq!(crate::backend::agy_vertex::last_published_project().as_deref(), Some("proj-unconfirmed"), "offered in Settings");
}

#[tokio::test]
async fn a_cloud_agents_own_compact_waits_for_the_confirmation_too() {
    let (c, mut rx) = unconfirmed_cloud_agent();
    assert!(!reader_of(&c).send_auto_compact(), "/compact is a billed turn");
    assert!(rx.try_recv().is_err(), "nothing billed went out");
    assert!(c.outstanding_prompt_ids.lock().unwrap().is_empty());
}

/// What Settings writes when `project`'s owner confirms it. The settings and the spend record's store are the
/// process's, as the app's are: each test confirms projects of its own, and earlier confirmations stay.
fn owner_confirms(project: &str) {
    use crate::backend::agy_vertex::spend;
    use crate::backend::wconfig::{ConfigState, FullConfigType};
    static SETTINGS: std::sync::OnceLock<std::sync::Arc<ConfigState>> = std::sync::OnceLock::new();
    static CONFIRMED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
    let mut confirmed = CONFIRMED.lock().unwrap();
    confirmed.push(project.to_string());
    let mut config = FullConfigType::default();
    config.settings.extra.insert(spend::SETTING_OWNER_CONFIRMED.into(), json!(true));
    config.settings.extra.insert(spend::SETTING_CONFIRMED_PROJECT.into(), json!(*confirmed));
    let settings = SETTINGS.get_or_init(|| {
        let settings = std::sync::Arc::new(ConfigState::new());
        spend::install_config(settings.clone());
        spend::install_store(Some(std::sync::Arc::new(crate::backend::storage::store::Store::open_in_memory().unwrap())));
        settings
    });
    settings.update_settings(config.settings);
}

#[tokio::test]
async fn a_cloud_agent_on_a_confirmed_project_sends_and_the_turn_is_booked() {
    owner_confirms("proj-confirmed");
    let (c, mut rx) = cloud_agent("vertex-confirmed-block", "proj-confirmed");
    assert_eq!(c.submit_input(BlockInputUnion::data(b"hello".to_vec())).unwrap(), SendOutcome::Sent);
    assert_eq!(prompt_sent(&mut rx).1, "hello");
    assert_eq!(c.inner.lock().unwrap().vertex_reservations.len(), 1, "booked under the project");
}

/// Two agents on two projects wait at once. Each refusal puts its own project in Settings, so both can be confirmed
/// there without starting either again.
#[tokio::test]
async fn each_project_that_waits_is_offered_for_confirmation_when_it_is_refused() {
    let offered = crate::backend::agy_vertex::last_published_project;
    let (a, mut a_rx) = cloud_agent("vertex-wait-a", "proj-wait-a");
    let (b, mut b_rx) = cloud_agent("vertex-wait-b", "proj-wait-b");
    let hello = || BlockInputUnion::data(b"hello".to_vec());
    assert!(a.submit_input(hello()).is_err());
    assert!(b.submit_input(hello()).is_err());
    assert_eq!(offered().as_deref(), Some("proj-wait-b"));
    owner_confirms("proj-wait-b");
    assert!(a.submit_input(hello()).is_err(), "b's confirmation is not a's");
    assert_eq!(offered().as_deref(), Some("proj-wait-a"), "a is offered again, with no new launch");
    owner_confirms("proj-wait-a");
    assert_eq!(a.submit_input(hello()).unwrap(), SendOutcome::Sent);
    assert_eq!(b.submit_input(hello()).unwrap(), SendOutcome::Sent);
    assert_eq!((prompt_sent(&mut a_rx).1, prompt_sent(&mut b_rx).1), ("hello".to_string(), "hello".to_string()));
}
