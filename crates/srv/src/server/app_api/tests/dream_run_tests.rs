// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;
use crate::backend::memory::native_files::dream_account_from;
use crate::server::app_api::memory_write_impl;
use serde_json::json;

const AGENT: &str = "agent-dream-run";
const NOW: i64 = 1_800_000_000_000;

fn add_agent(state: &AppState, id: &str, dir: &std::path::Path) {
    let mut def = crate::backend::storage::AgentDefinition {
        working_directory: dir.to_string_lossy().to_string(),
        ..crate::backend::storage::agents::test_agent_def(id, id, "claude", "host", 0, "")
    };
    state.mstore.agent_def_insert(&mut def).unwrap();
    state
        .mstore
        .agent_content_set(&crate::backend::storage::AgentContent {
            agent_id: id.to_string(),
            content_type: "env".to_string(),
            content: format!("CLAUDE_CONFIG_DIR={}\n", dir.display()),
            updated_at: 0,
        })
        .unwrap();
}

fn on() -> Settings {
    Settings { enabled: true, ..Settings::default() }
}

fn seeded() -> (tempfile::TempDir, AppState) {
    let tmp = tempfile::tempdir().unwrap();
    let state = crate::server::tests::test_state();
    add_agent(&state, AGENT, tmp.path());
    memory_write_impl(&state, AGENT, "MEMORY.md", "- [Tests](tests.md)", None).unwrap();
    memory_write_impl(&state, AGENT, "tests.md", "Run cargo tests one at a time.", None).unwrap();
    memory_write_impl(&state, AGENT, "tests__conflict_ab12.md", "Run cargo tests one at a time.", None).unwrap();
    (tmp, state)
}

/// The account of an agent as the service finds it: its own config override (no account is recorded in a test).
fn own(state: &AppState) -> impl FnOnce(&str) -> DreamAccount + '_ {
    move |id| agent_dream_account(&state.mstore, id)
}

fn answer(text: String) -> ModelAnswer {
    ModelAnswer { text, model: DEFAULT_MODEL.into(), account_id: String::new(), input_tokens: 900, output_tokens: 80, cost_usd: None }
}

fn remove_conflict_copy() -> String {
    json!({ "ops": [{ "op": "remove", "file": "tests__conflict_ab12.md", "reason": "covered by tests.md",
        "evidence": [{ "source": "tests.md", "quote": "Run cargo tests one at a time." }] }] })
    .to_string()
}

fn must_not_be_called(_: Call, _: String) -> std::future::Ready<Result<ModelAnswer, CallFailed>> {
    std::future::ready(Err(CallFailed::from("must not be called".to_string())))
}

#[test]
fn dreams_are_off_with_the_default_model_until_the_person_sets_them() {
    let d = settings_from_extra(&Default::default());
    assert_eq!((d.enabled, d.model.as_str(), d.max_tokens), (false, DEFAULT_MODEL, 120_000));
    let extra = [(SETTING_ENABLED, json!(true)), (SETTING_MODEL, json!("claude-haiku-5-5")), (SETTING_MAX_TOKENS, json!(40_000))]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .collect();
    let s = settings_from_extra(&extra);
    assert_eq!((s.enabled, s.model.as_str(), s.max_tokens), (true, "claude-haiku-5-5", 40_000));
    let blank = [(SETTING_MODEL.to_string(), json!(" ")), (SETTING_MAX_TOKENS.to_string(), json!(0))].into_iter().collect();
    assert_eq!(settings_from_extra(&blank), Settings::default(), "a blank model or a cap of no tokens is not a setting");
}

#[tokio::test]
async fn a_dream_is_queued_for_an_agent_one_at_a_time() {
    let (_tmp, state) = seeded();
    let id = queue_dream(&state, AGENT, trigger::PERSON, NOW).unwrap();
    let d = state.id_store.dream_get(&id).unwrap().unwrap();
    assert_eq!((d.state.as_str(), d.memory_kind.as_str(), d.agent_id.as_str(), d.trigger_kind.as_str()), ("queued", "personal", AGENT, "person"));
    let e = dream_now(&state, AGENT, NOW).unwrap_err();
    assert!(e.contains("already queued"), "{e}");
    let e = queue_dream(&state, "nobody", trigger::PERSON, NOW).unwrap_err();
    assert!(e.contains("no agent"), "{e}");
}

#[tokio::test]
async fn nothing_is_sent_while_dreams_are_off() {
    let (_tmp, state) = seeded();
    let id = queue_dream(&state, AGENT, trigger::PERSON, NOW).unwrap();
    let calls = AtomicUsize::new(0);
    let got = run_next(&state, &Settings::default(), NOW, own(&state), |c, p| {
        calls.fetch_add(1, Ordering::SeqCst);
        must_not_be_called(c, p)
    })
    .await
    .unwrap();
    assert!(got.is_none());
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert_eq!(state.id_store.dream_get(&id).unwrap().unwrap().state, "queued", "the queue is kept");
}

#[tokio::test]
async fn a_queued_dream_reads_the_memory_and_ends_ready_for_review() {
    let (_tmp, state) = seeded();
    let id = queue_dream(&state, AGENT, trigger::PERSON, NOW).unwrap();
    let seen = std::sync::Mutex::new(None);
    let got = run_next(&state, &on(), NOW, own(&state), |c, prompt| {
        *seen.lock().unwrap() = Some((c.model, c.config_dir, prompt.contains("tests__conflict_ab12.md")));
        async { Ok(answer(remove_conflict_copy())) }
    })
    .await
    .unwrap();
    assert_eq!(got, Some((id.clone(), End::Ready { ops: 1, dropped: 0 })));
    let (model, config_dir, carried_the_notes) = seen.lock().unwrap().clone().unwrap();
    assert_eq!(model, DEFAULT_MODEL);
    assert!(config_dir.is_some(), "the agent's own account");
    assert!(carried_the_notes, "the prompt carries the memory's notes");
    let d = state.id_store.dream_get(&id).unwrap().unwrap();
    assert_eq!((d.state.as_str(), d.input_tokens, d.output_tokens), ("ready", 900, 80));
    assert_eq!(state.id_store.dream_ops(&id).unwrap().len(), 1);
    // The memory itself is untouched until the person applies it.
    assert!(crate::server::app_api::memory_read_impl(&state, AGENT, "tests__conflict_ab12.md").is_ok());
}

#[tokio::test]
async fn one_pass_runs_at_a_time() {
    let (tmp, state) = seeded();
    let id = queue_dream(&state, AGENT, trigger::PERSON, NOW).unwrap();
    assert!(state.id_store.dream_move(&id, dstate::QUEUED, dstate::RUNNING, "", "", NOW).unwrap());
    // Another agent's queued dream waits for the running one.
    add_agent(&state, "agent-other", &tmp.path().join("other"));
    queue_dream(&state, "agent-other", trigger::PERSON, NOW).unwrap();
    let got = run_next(&state, &on(), NOW, own(&state), must_not_be_called).await.unwrap();
    assert!(got.is_none());
}

#[tokio::test]
async fn a_pass_left_running_by_a_srv_that_quit_does_not_block_later_dreams() {
    let (_tmp, state) = seeded();
    let id = queue_dream(&state, AGENT, trigger::PERSON, NOW).unwrap();
    assert!(state.id_store.dream_move(&id, dstate::QUEUED, dstate::RUNNING, "", "", NOW).unwrap());
    assert!(queue_dream(&state, AGENT, trigger::PERSON, NOW).is_err(), "a running dream holds the agent's next one back");
    // A pass that has run for less than the limit is left alone.
    assert_eq!(sweep_interrupted(&state, NOW + 1_000, STALE_AFTER_MS), 0);
    assert_eq!(state.id_store.dream_get(&id).unwrap().unwrap().state, "running");
    // Past the limit, or at startup (every running dream is the last srv's), it ends as failed with its reason.
    assert_eq!(sweep_interrupted(&state, NOW + STALE_AFTER_MS, STALE_AFTER_MS), 1);
    let d = state.id_store.dream_get(&id).unwrap().unwrap();
    assert_eq!(d.state, "failed");
    assert!(d.error.contains("interrupted"), "{}", d.error);
    assert!(queue_dream(&state, AGENT, trigger::PERSON, NOW + STALE_AFTER_MS).is_ok());
    let next = state.id_store.dream_list(None, Some(AGENT), None, 10).unwrap().into_iter().find(|d| d.state == "queued").unwrap();
    assert!(state.id_store.dream_move(&next.id, dstate::QUEUED, dstate::RUNNING, "", "", NOW).unwrap());
    assert_eq!(sweep_interrupted(&state, NOW, 0), 1, "at startup every running dream is ended");
}

#[test]
fn an_agent_whose_recorded_account_does_not_resolve_is_never_given_the_default_sign_in() {
    let dir = Some(Some("/accounts/work".to_string()));
    assert_eq!(dream_account_from(dir, String::new()), DreamAccount::Dir("/accounts/work".into()), "the recorded account wins over an override");
    assert!(matches!(dream_account_from(Some(None), String::new()), DreamAccount::Unresolved(_)), "recorded but gone: held");
    assert!(matches!(dream_account_from(Some(None), "/own".into()), DreamAccount::Unresolved(_)), "an override does not stand in for a lost account");
    assert_eq!(dream_account_from(None, "  ".into()), DreamAccount::Default, "nothing recorded: the machine's sign-in");
    assert_eq!(dream_account_from(None, "/own".into()), DreamAccount::Dir("/own".into()));
}

#[tokio::test]
async fn a_pass_whose_account_cannot_be_resolved_is_held_and_nothing_is_sent() {
    let (_tmp, state) = seeded();
    let id = queue_dream(&state, AGENT, trigger::PERSON, NOW).unwrap();
    let lost = |_: &str| DreamAccount::Unresolved("the agent's account could not be resolved".into());
    let got = run_next(&state, &on(), NOW, lost, must_not_be_called).await.unwrap();
    assert!(matches!(got, Some((_, End::Held(ref w))) if w == "skipped: the agent's account could not be resolved"), "{got:?}");
    let d = state.id_store.dream_get(&id).unwrap().unwrap();
    assert_eq!((d.state.as_str(), d.input_tokens), ("held", 0), "held with its reason, nothing sent");
}

#[tokio::test]
async fn a_signed_out_account_holds_the_dream_for_a_later_trigger() {
    let (_tmp, state) = seeded();
    let id = queue_dream(&state, AGENT, trigger::PERSON, NOW).unwrap();
    let got = run_next(&state, &on(), NOW, own(&state), |_, _| async {
        Err(CallFailed { reason: "the account is signed out".into(), spent: None, skip: true })
    })
    .await
    .unwrap();
    assert!(matches!(got, Some((_, End::Held(ref w))) if w == "skipped: the account is signed out"), "{got:?}");
    let d = state.id_store.dream_get(&id).unwrap().unwrap();
    assert_eq!((d.state.as_str(), d.hold_reason.as_str()), ("held", "skipped: the account is signed out"));
}

#[test]
fn the_notes_are_read_newest_first_and_only_notes() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("old.md"), "old").unwrap();
    std::fs::write(tmp.path().join("skip.txt"), "no").unwrap();
    std::fs::create_dir(tmp.path().join("dir.md")).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(30));
    std::fs::write(tmp.path().join("new.md"), "new").unwrap();
    let files = memory_files(tmp.path()).unwrap();
    assert_eq!(files.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["new.md", "old.md"]);
    assert_eq!(files[0].hash, content_hash("new"));
    assert!(memory_files(&tmp.path().join("missing")).unwrap().is_empty());
}
