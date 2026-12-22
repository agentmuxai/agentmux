// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The tidy pass of Global Memory: queued by "Dream now", run by the loop's round when no agent's pass ran, held to the same
//! schedule as any pass, and never applied on its own.

use super::*;
use crate::backend::memory::dream_model::DEFAULT_MODEL;
use crate::backend::storage::bundles::Bundle;
use crate::backend::storage::dreams::trigger;
use serde_json::json;

const NOW: i64 = 1_800_000_000_000;

type NoSecond = fn(String, String) -> std::future::Ready<Result<ModelAnswer, CallFailed>>;

fn put(state: &AppState, id: &str, name: &str, instructions: &str, over: serde_json::Value) {
    let mut v = json!({ "id": id, "name": name, "instructions": instructions, "is_global": true });
    v.as_object_mut().unwrap().extend(over.as_object().unwrap().clone());
    let bundle: Bundle = serde_json::from_value(v).unwrap();
    state.id_store.bundle_upsert_with_version(&bundle, "test", "", "test", "").unwrap();
}

fn state_with_entries() -> AppState {
    let state = crate::server::tests::test_state();
    put(&state, "names-1", "Names", "Use a nickname.\nUse a nickname.", json!({}));
    put(&state, "rules-2", "Rules", "Ask first.", json!({}));
    state
}

fn on() -> Settings {
    Settings { enabled: true, ..Settings::default() }
}

fn answer(text: String) -> ModelAnswer {
    ModelAnswer { text, model: DEFAULT_MODEL.into(), account_id: String::new(), input_tokens: 900, output_tokens: 80, cost_usd: None }
}

/// A pass's answer: the duplicated line of the `Names` entry is removed.
fn tidy_names() -> String {
    json!({ "ops": [{ "op": "rewrite", "file": "names-1.md", "new_text": "# Names\n\nUse a nickname.", "reason": "the line is said twice",
        "evidence": [{ "source": "names-1.md", "quote": "Use a nickname." }] }] })
    .to_string()
}

fn global_dreams(state: &AppState) -> Vec<Dream> {
    state.id_store.dream_list(Some(memory_kind::GLOBAL), None, None, 50).unwrap()
}

#[tokio::test]
async fn a_pass_reads_only_the_entries_a_global_pass_may_touch_each_as_a_file_named_after_its_id() {
    let state = state_with_entries();
    put(&state, "sec-3", "Security rules", "Never print a key.", json!({}));
    put(&state, "seed-4", "A seeded default", "Be brief.", json!({}));
    put(&state, "own-5", "Not in Global Memory", "Mine.", json!({ "is_global": false }));
    let files = global_files(&state).unwrap();
    assert_eq!(files.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["names-1.md", "rules-2.md"]);
    assert_eq!(files[0].text, "# Names\n\nUse a nickname.\nUse a nickname.");
    assert_eq!(files[0].hash, content_hash(&files[0].text));
}

#[tokio::test]
async fn a_tidy_pass_is_queued_once_for_global_memory_and_not_without_an_entry_to_tidy() {
    let empty = crate::server::tests::test_state();
    assert!(queue_global(&empty, trigger::PERSON, NOW).unwrap_err().contains("no entry"));
    let state = state_with_entries();
    let id = dream_now_global(&state);
    let d = state.id_store.dream_get(&id).unwrap().unwrap();
    assert_eq!((d.memory_kind.as_str(), d.agent_id.as_str(), d.state.as_str(), d.trigger_kind.as_str()), ("global", "global", "queued", "person"));
    let again = queue_global(&state, trigger::PERSON, NOW).unwrap_err();
    assert!(again.contains("already queued"), "{again}");
}

fn dream_now_global(state: &AppState) -> String {
    super::super::dream_run::dream_now(state, GLOBAL_ID, NOW).unwrap()
}

#[tokio::test]
async fn a_queued_tidy_pass_is_run_and_waits_for_a_person_with_nothing_applied() {
    let state = state_with_entries();
    let id = dream_now_global(&state);
    let seen = std::sync::Mutex::new(String::new());
    let got = run_next_global(&state, &on(), NOW, |_call: Call, prompt: String| {
        *seen.lock().unwrap() = prompt;
        std::future::ready(Ok(answer(tidy_names())))
    }, None::<Second<NoSecond>>)
    .await
    .unwrap();
    assert_eq!(got.map(|(dream, _)| dream), Some(id.clone()));
    let prompt = seen.into_inner().unwrap();
    assert!(prompt.contains("names-1.md") && prompt.contains("rules-2.md"), "{prompt}");
    let d = state.id_store.dream_get(&id).unwrap().unwrap();
    assert_eq!(d.state, dstate::READY, "a Global pass waits for a person");
    let ops = state.id_store.dream_ops(&id).unwrap();
    assert_eq!((ops.len(), ops[0].filename.as_str()), (1, "names-1.md"));
    assert!(ops[0].applied_version_id.is_empty());
    assert_eq!(state.id_store.bundle_get("names-1").unwrap().unwrap().instructions, "Use a nickname.\nUse a nickname.", "nothing is written until a person applies it");
}

#[tokio::test]
async fn a_paused_loop_leaves_the_pass_queued_and_calls_no_model() {
    let state = state_with_entries();
    let id = dream_now_global(&state);
    let off = Settings { enabled: false, ..Settings::default() };
    let got = run_next_global(&state, &off, NOW, |_call: Call, _prompt: String| {
        std::future::ready(Err::<ModelAnswer, CallFailed>(CallFailed::from("must not be called".to_string())))
    }, None::<Second<NoSecond>>)
    .await
    .unwrap();
    assert!(got.is_none());
    assert_eq!(state.id_store.dream_get(&id).unwrap().unwrap().state, dstate::QUEUED);
}

#[tokio::test]
async fn a_pass_of_an_agent_that_still_runs_holds_the_global_pass_back_and_the_reverse() {
    let state = state_with_entries();
    let id = dream_now_global(&state);
    state.id_store.dream_insert(&Dream::queued("p1", memory_kind::PERSONAL, "agent-a", trigger::NIGHTLY, NOW)).unwrap();
    assert!(state.id_store.dream_move("p1", dstate::QUEUED, dstate::RUNNING, "", "", NOW).unwrap());
    let got = run_next_global(&state, &on(), NOW, |_call: Call, _prompt: String| {
        std::future::ready(Err::<ModelAnswer, CallFailed>(CallFailed::from("must not be called".to_string())))
    }, None::<Second<NoSecond>>)
    .await
    .unwrap();
    assert!(got.is_none(), "an agent's pass is running");
    assert_eq!(state.id_store.dream_get(&id).unwrap().unwrap().state, dstate::QUEUED);
    // Once it has ended the Global pass is free to run; while the Global pass runs, an agent's pass is the one held back.
    assert!(state.id_store.dream_move("p1", dstate::RUNNING, dstate::FAILED, "x", "", NOW).unwrap());
    assert!(!super::super::dream_run::any_pass_running(&state));
    assert!(state.id_store.dream_move(&id, dstate::QUEUED, dstate::RUNNING, "", "", NOW).unwrap());
    assert!(super::super::dream_run::any_pass_running(&state), "a running Global pass counts");
}

#[tokio::test]
async fn a_pass_with_no_entry_left_to_read_is_held_with_the_reason() {
    let state = state_with_entries();
    let id = dream_now_global(&state);
    for entry in ["names-1", "rules-2"] {
        let mut b = state.id_store.bundle_get(entry).unwrap().unwrap();
        b.is_global = false;
        state.id_store.bundle_upsert_with_version(&b, "test", "", "test", "").unwrap();
    }
    let got = run_next_global(&state, &on(), NOW, |_call: Call, _prompt: String| {
        std::future::ready(Err::<ModelAnswer, CallFailed>(CallFailed::from("must not be called".to_string())))
    }, None::<Second<NoSecond>>)
    .await
    .unwrap();
    assert!(matches!(got, Some((ref dream, End::Held(_))) if *dream == id), "{got:?}");
    let d = state.id_store.dream_get(&id).unwrap().unwrap();
    assert_eq!(d.state, dstate::HELD);
    assert!(d.hold_reason.contains("no entry"), "{}", d.hold_reason);
}

#[tokio::test]
async fn a_global_pass_left_running_is_ended_like_an_agents() {
    let state = state_with_entries();
    let id = dream_now_global(&state);
    assert!(state.id_store.dream_move(&id, dstate::QUEUED, dstate::RUNNING, "", "", NOW).unwrap());
    assert_eq!(super::super::dream_run::sweep_interrupted(&state, NOW + 3_600_000, 1), 1);
    assert_eq!(state.id_store.dream_get(&id).unwrap().unwrap().state, dstate::FAILED);
    assert_eq!(global_dreams(&state).len(), 1);
}
