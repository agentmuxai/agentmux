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

/// A sweep queued over a memory nothing has changed since a pass read it would stay queued for good and stand in the way of
/// the agent's next dream: it is held with its reason, and nothing is sent.
#[tokio::test]
async fn a_queued_sweep_over_an_unchanged_memory_is_held_and_nothing_is_sent() {
    let (_tmp, state) = seeded();
    let id = queue_dream(&state, AGENT, trigger::NIGHTLY, NOW).unwrap();
    state.id_store.dream_insert(&Dream::queued("past", memory_kind::PERSONAL, AGENT, trigger::PERSON, 1)).unwrap();
    // The pass read the memory when it started, so it started after the note was written.
    assert!(state.id_store.dream_move("past", dstate::QUEUED, dstate::RUNNING, "", "", i64::MAX / 2).unwrap());
    assert!(state.id_store.dream_move("past", dstate::RUNNING, dstate::READY, "", "", i64::MAX / 2).unwrap());
    let got = run_next(&state, &on(), NOW, own(&state), must_not_be_called).await.unwrap();
    assert!(got.is_none(), "no pass ran");
    let held = state.id_store.dream_get(&id).unwrap().unwrap();
    assert_eq!((held.state.as_str(), held.hold_reason.as_str()), (dstate::HELD, crate::backend::memory::dream_schedule::hold::UNCHANGED));
    assert!(queue_dream(&state, AGENT, trigger::NIGHTLY, NOW).is_ok(), "a held dream does not stand in the way of the next");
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
    // The proposer's attempt is on record: whose login ran it, what it used and how it ended.
    let runs = state.id_store.dream_runs_of(&id).unwrap();
    assert_eq!(runs.len(), 1, "{runs:?}");
    let r = &runs[0];
    assert_eq!((r.role.as_str(), r.kind.as_str(), r.harness.as_str(), r.credential_kind.as_str()), ("proposer", "harness", "claude", "own"));
    assert_eq!((r.outcome.as_str(), r.model.as_str(), r.input_tokens, r.output_tokens, r.cost_known), ("ok", DEFAULT_MODEL, 900, 80, false));
    assert_eq!((r.privacy_level.as_str(), r.maker.as_str(), r.attempt), ("trusted", "anthropic", 1));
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

#[tokio::test]
async fn a_pass_in_an_assistants_hands_is_not_swept_for_its_age_but_is_at_startup() {
    use crate::server::assistant::dream_inflight::{end_pass, note_pass};
    let (_tmp, state) = seeded();
    let id = queue_dream(&state, AGENT, trigger::PERSON, NOW).unwrap();
    assert!(state.id_store.dream_move(&id, dstate::QUEUED, dstate::RUNNING, "", "", NOW).unwrap());
    note_pass(&id);
    // Hours old, waiting for an assistant that has not claimed its task: left alone by the round's sweep.
    assert_eq!(sweep_interrupted(&state, NOW + 6 * 60 * 60 * 1000, STALE_AFTER_MS), 0);
    assert_eq!(state.id_store.dream_get(&id).unwrap().unwrap().state, "running");
    // At startup the last srv's pass is over whatever it waited for.
    assert_eq!(sweep_interrupted(&state, NOW, 0), 1);
    end_pass(&id);
}

#[tokio::test]
async fn a_pass_that_only_waits_for_its_assistant_does_not_hold_back_the_other_agents_dreams() {
    use crate::server::assistant::dream_inflight::{end_pass, note_pass, wait_for_claim};
    let (_tmp, state) = seeded();
    let id = queue_dream(&state, AGENT, trigger::PERSON, NOW).unwrap();
    assert!(state.id_store.dream_move(&id, dstate::QUEUED, dstate::RUNNING, "", "", NOW).unwrap());
    let all = || state.id_store.dream_list(None, None, None, 10).unwrap();
    assert!(pass_running(&all()), "a running pass holds the next one back");
    note_pass(&id);
    let waiting = wait_for_claim(&id);
    assert!(!pass_running(&all()), "while it waits for a claim it is not busy");
    drop(waiting);
    assert!(pass_running(&all()), "once the assistant has claimed the task it is");
    end_pass(&id);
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

// ---- the second check and the autonomous apply (SPEC_DREAMS_V2 §2, §3.2) ----

fn check_says(word: &str) -> String {
    let problems = if word == "reject" { json!([{ "kind": "other", "quote": "x", "note": "loses a fact" }]) } else { json!([]) };
    json!({ "verdicts": [{ "op": "1", "file": "tests__conflict_ab12.md", "verdict": word, "problems": problems }] }).to_string()
}

fn checker_answer(text: String) -> ModelAnswer {
    ModelAnswer { text, model: BEDROCK_CHECKER.into(), account_id: "bedrock".into(), input_tokens: 400, output_tokens: 30, cost_usd: Some(0.0001) }
}

fn second_model<K>(autonomous: bool, call: K) -> Second<K> {
    Second { proposer_family: "anthropic".into(), checker_family: "openai".into(), model: BEDROCK_CHECKER.into(), autonomous, call }
}

fn conflict_copy_exists(state: &AppState) -> bool {
    crate::server::app_api::memory_read_impl(state, AGENT, "tests__conflict_ab12.md").is_ok()
}

#[test]
fn the_checking_settings_are_off_until_set_and_the_private_route_has_its_own_models() {
    let d = settings_from_extra(&Default::default());
    assert_eq!((d.mode, d.via, d.check_model.as_str()), (None, Via::Cli, BEDROCK_CHECKER));
    let extra = |pairs: &[(&str, serde_json::Value)]| pairs.iter().map(|(k, v)| (k.to_string(), v.clone())).collect::<std::collections::HashMap<_, _>>();
    let s = settings_from_extra(&extra(&[(SETTING_MODE, json!("autonomous")), (SETTING_ROUTE, json!("bedrock"))]));
    assert_eq!((s.mode, s.via, s.model.as_str()), (Some(Mode::Autonomous), Via::Bedrock, BEDROCK_PROPOSER), "the private route has its own default proposer");
    let s = settings_from_extra(&extra(&[(SETTING_MODE, json!(" review ")), (SETTING_MODEL, json!("anthropic.claude-haiku-4-5")), (SETTING_CHECK_MODEL, json!("other-model"))]));
    assert_eq!((s.mode, s.via, s.model.as_str(), s.check_model.as_str()), (Some(Mode::Review), Via::Cli, "anthropic.claude-haiku-4-5", "other-model"));
    let s = settings_from_extra(&extra(&[(SETTING_MODE, json!("whenever")), (SETTING_ROUTE, json!("somewhere"))]));
    assert_eq!((s.mode, s.via), (None, Via::Cli), "a word that is not a mode is no mode");
}

#[tokio::test]
async fn an_autonomous_pass_that_both_models_pass_is_applied_without_a_person() {
    let (_tmp, state) = seeded();
    let id = queue_dream(&state, AGENT, trigger::PERSON, NOW).unwrap();
    let seen = std::sync::Mutex::new(None);
    let second = second_model(true, |agent: String, prompt: String| {
        *seen.lock().unwrap() = Some((agent, prompt.contains("OPERATION id=1")));
        async { Ok(checker_answer(check_says("approve"))) }
    });
    let got = run_next_with(&state, &on(), NOW, own(&state), |_, _| async { Ok(answer(remove_conflict_copy())) }, Some(second)).await.unwrap();
    assert_eq!(got, Some((id.clone(), End::Checked { approved: 1, refused: 0, dropped: 0 })));
    assert_eq!(seen.lock().unwrap().clone(), Some((AGENT.to_string(), true)), "the checker is asked about the dreamed agent");
    let d = state.id_store.dream_get(&id).unwrap().unwrap();
    assert_eq!((d.state.as_str(), d.decided_by.as_str()), ("applied", "auto"));
    assert!(!conflict_copy_exists(&state), "the approved removal was applied");
    assert_eq!(state.id_store.dream_checks(&id).unwrap()[0].outcome, "approved");
}

#[tokio::test]
async fn an_autonomous_pass_the_checker_rejects_changes_nothing() {
    let (_tmp, state) = seeded();
    let id = queue_dream(&state, AGENT, trigger::PERSON, NOW).unwrap();
    let second = second_model(true, |_: String, _: String| async { Ok(checker_answer(check_says("reject"))) });
    let got = run_next_with(&state, &on(), NOW, own(&state), |_, _| async { Ok(answer(remove_conflict_copy())) }, Some(second)).await.unwrap();
    assert!(matches!(got, Some((_, End::Refused(_)))), "{got:?}");
    assert_eq!(state.id_store.dream_get(&id).unwrap().unwrap().state, "refused");
    assert!(conflict_copy_exists(&state));
}

#[tokio::test]
async fn a_pass_for_review_waits_for_a_person_with_the_verdicts_shown() {
    let (_tmp, state) = seeded();
    let id = queue_dream(&state, AGENT, trigger::PERSON, NOW).unwrap();
    let second = second_model(false, |_: String, _: String| async { Ok(checker_answer(check_says("approve"))) });
    let got = run_next_with(&state, &on(), NOW, own(&state), |_, _| async { Ok(answer(remove_conflict_copy())) }, Some(second)).await.unwrap();
    assert_eq!(got, Some((id.clone(), End::Ready { ops: 1, dropped: 0 })));
    assert_eq!(state.id_store.dream_get(&id).unwrap().unwrap().state, "ready");
    assert!(conflict_copy_exists(&state), "nothing is applied before a person decides");
    assert_eq!(state.id_store.dream_checks(&id).unwrap()[0].outcome, "approved");
}

#[tokio::test]
async fn a_memory_put_back_on_review_first_is_checked_and_then_waits_though_the_mode_is_autonomous() {
    let (_tmp, state) = seeded();
    let id = queue_dream(&state, AGENT, trigger::PERSON, NOW).unwrap();
    let second = second_model(true, |_: String, _: String| async { Ok(checker_answer(check_says("approve"))) });
    let review_first = Settings { review_first: vec![AGENT.to_string()], ..on() };
    let got = run_next_with(&state, &review_first, NOW, own(&state), |_, _| async { Ok(answer(remove_conflict_copy())) }, Some(second)).await.unwrap();
    assert_eq!(got, Some((id.clone(), End::Ready { ops: 1, dropped: 0 })), "both checks ran, and the pass waits");
    assert_eq!(state.id_store.dream_get(&id).unwrap().unwrap().state, "ready");
    assert!(conflict_copy_exists(&state), "nothing is applied before a person decides");
    assert_eq!(state.id_store.dream_checks(&id).unwrap()[0].outcome, "approved", "the checker's verdict is shown");
}

#[tokio::test]
async fn another_memory_on_review_first_does_not_hold_this_ones_autonomous_pass() {
    let (_tmp, state) = seeded();
    let id = queue_dream(&state, AGENT, trigger::PERSON, NOW).unwrap();
    let second = second_model(true, |_: String, _: String| async { Ok(checker_answer(check_says("approve"))) });
    let other = Settings { review_first: vec!["someone-else".to_string()], ..on() };
    let got = run_next_with(&state, &other, NOW, own(&state), |_, _| async { Ok(answer(remove_conflict_copy())) }, Some(second)).await.unwrap();
    assert_eq!(got, Some((id.clone(), End::Checked { approved: 1, refused: 0, dropped: 0 })));
    assert_eq!(state.id_store.dream_get(&id).unwrap().unwrap().state, "applied");
}

#[test]
fn the_memories_on_review_first_are_the_ids_in_the_list_and_nothing_else() {
    let extra = |v: serde_json::Value| std::collections::HashMap::from([(SETTING_REVIEW_FIRST.to_string(), v)]);
    assert!(settings_from_extra(&Default::default()).review_first.is_empty(), "unset: none");
    assert_eq!(settings_from_extra(&extra(json!([" a1 ", "", "global", 7, null]))).review_first, vec!["a1", "global"], "ids only, trimmed");
    assert!(settings_from_extra(&extra(json!("a1"))).review_first.is_empty(), "not a list is no list");
}

#[tokio::test]
async fn a_file_edited_between_the_read_and_the_apply_refuses_an_autonomous_pass() {
    let (_tmp, state) = seeded();
    let id = queue_dream(&state, AGENT, trigger::PERSON, NOW).unwrap();
    let second = second_model(true, |_: String, _: String| async { Ok(checker_answer(check_says("approve"))) });
    let edit = &state;
    let got = run_next_with(
        &state,
        &on(),
        NOW,
        own(&state),
        move |_, _| async move {
            // The agent writes the file while the model is thinking.
            memory_write_impl(edit, AGENT, "tests__conflict_ab12.md", "Run cargo tests one at a time. Edited.", None).unwrap();
            Ok(answer(remove_conflict_copy()))
        },
        Some(second),
    )
    .await
    .unwrap();
    assert!(matches!(got, Some((_, End::Checked { .. }))), "{got:?}");
    let d = state.id_store.dream_get(&id).unwrap().unwrap();
    assert_eq!(d.state, "refused");
    assert!(d.error.contains("tests__conflict_ab12.md"), "{}", d.error);
    assert!(conflict_copy_exists(&state), "the edited file is kept");
}

#[tokio::test]
async fn two_models_of_one_maker_hold_the_pass_and_nothing_is_sent() {
    let (_tmp, state) = seeded();
    let id = queue_dream(&state, AGENT, trigger::PERSON, NOW).unwrap();
    let mut second = second_model(true, |_: String, _: String| async { Ok(checker_answer(String::new())) });
    second.checker_family = "anthropic".into();
    let calls = AtomicUsize::new(0);
    let got = run_next_with(
        &state,
        &on(),
        NOW,
        own(&state),
        |c, p| {
            calls.fetch_add(1, Ordering::SeqCst);
            must_not_be_called(c, p)
        },
        Some(second),
    )
    .await
    .unwrap();
    assert!(matches!(got, Some((_, End::Held(ref why))) if why.contains("no second provider")), "{got:?}");
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert_eq!(state.id_store.dream_get(&id).unwrap().unwrap().state, "held");
}

#[tokio::test]
async fn a_checking_dream_left_by_a_srv_that_quit_is_ended_or_handed_to_a_person() {
    let (_tmp, state) = seeded();
    let stuck = |id: &str| {
        state.id_store.dream_insert(&Dream::queued(id, memory_kind::PERSONAL, AGENT, trigger::NIGHTLY, NOW)).unwrap();
        state.id_store.dream_move(id, "queued", "running", "", "", NOW).unwrap();
        state.id_store.dream_move(id, "running", "checking", "", "", NOW).unwrap();
    };
    stuck("c-none");
    stuck("c-begun");
    // An apply that quit after its first write but before any operation was noted as applied: only its marker says so.
    stuck("c-marked");
    assert!(state.id_store.dream_mark_applying("c-marked").unwrap());
    assert!(!state.id_store.dream_mark_applying("c-none-such").unwrap(), "a dream that is not there takes no marker");
    let op = crate::backend::storage::dreams::DreamOp {
        id: "o1".into(),
        dream_id: "c-begun".into(),
        seq: 0,
        op: "add".into(),
        filename: "x.md".into(),
        merged_from: "[]".into(),
        base_hash: String::new(),
        base_text: String::new(),
        new_text: "X".into(),
        reason: String::new(),
        evidence: "[]".into(),
        flags: "[]".into(),
        applied_version_id: String::new(),
        merged_bases: "[]".into(),
    };
    state.id_store.dream_ops_insert("c-begun", std::slice::from_ref(&op)).unwrap();
    assert!(state.id_store.dream_op_set_applied("o1", "v1").unwrap());
    assert_eq!(sweep_interrupted(&state, NOW + 10_000_000, 0), 3);
    assert_eq!(state.id_store.dream_get("c-none").unwrap().unwrap().state, "failed");
    let marked = state.id_store.dream_get("c-marked").unwrap().unwrap();
    assert_eq!((marked.state.as_str(), marked.hold_reason.as_str()), ("ready", "applying"), "handed to a person, still marked");
    let begun = state.id_store.dream_get("c-begun").unwrap().unwrap();
    assert_eq!(begun.state, "ready", "files were written: a person finishes or reverts it");
    assert!(begun.caps_hit.contains("interrupted"), "{}", begun.caps_hit);
}

#[tokio::test]
async fn a_pass_on_the_private_route_does_not_need_the_agents_own_account() {
    let (_tmp, state) = seeded();
    let id = queue_dream(&state, AGENT, trigger::PERSON, NOW).unwrap();
    let lost = |_: &str| DreamAccount::Unresolved("the agent's account could not be resolved".into());
    let private = Settings { via: Via::Bedrock, ..on() };
    let got = run_next(&state, &private, NOW, lost, |c, _| {
        assert_eq!(c.via, Via::Bedrock);
        async { Ok(answer(remove_conflict_copy())) }
    })
    .await
    .unwrap();
    assert_eq!(got, Some((id, End::Ready { ops: 1, dropped: 0 })));
}

/// A mode the person has not chosen follows the second model: applied on its own where one can check a pass, waiting for the
/// person where none can; `off` is a choice, and so is any mode set; and never autonomous without a second check.
#[test]
fn an_unchosen_mode_is_autonomous_only_where_a_second_model_can_check() {
    let extra = |pairs: &[(&str, serde_json::Value)]| pairs.iter().map(|(k, v)| (k.to_string(), v.clone())).collect::<std::collections::HashMap<_, _>>();
    let mode = |pairs: &[(&str, serde_json::Value)], ready: bool| settings_from_extra_with(&extra(pairs), ready).mode;
    assert_eq!(mode(&[], true), Some(Mode::Autonomous), "unset, with a second model");
    assert_eq!(mode(&[(SETTING_MODE, json!(""))], true), Some(Mode::Autonomous), "empty is unset");
    assert_eq!(mode(&[], false), None, "unset, with none: the pass waits for the person");
    assert_eq!(mode(&[(SETTING_MODE, json!(""))], false), None);
    assert_eq!(mode(&[(SETTING_MODE, json!("off"))], true), None, "off is the person's choice");
    assert_eq!(mode(&[(SETTING_MODE, json!("review"))], true), Some(Mode::Review));
    assert_eq!(mode(&[(SETTING_MODE, json!("review"))], false), Some(Mode::Review));
    assert_eq!(mode(&[(SETTING_MODE, json!("autonomous"))], false), Some(Mode::Autonomous), "chosen: its check fails and holds the pass if no model answers");
}

/// The switch's own text says so, as it is the one a person reads before turning Dreams on.
#[test]
fn the_text_of_the_switch_says_when_a_dream_is_applied_on_its_own() {
    let schema: serde_json::Value = serde_json::from_str(include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schema/settings.json"))).unwrap();
    let found = schema.pointer("/$defs/SettingsType/properties/dreams:enabled/description").and_then(|d| d.as_str()).unwrap_or_default();
    assert!(found.contains("applied on its own") && found.contains(SETTING_MODE), "{found}");
}

#[tokio::test]
async fn a_second_model_is_ready_only_when_the_private_routes_key_is_in_the_vault() {
    let state = crate::server::tests::test_state();
    assert!(!second_model_ready(&state), "no key, no second model");
    crate::backend::vault::seal::use_test_key();
    let key: crate::backend::vault::NewEntry = serde_json::from_value(
        json!({ "kind": "api-key", "label": "Bedrock API key", "parts": { "value": "test-key" } }),
    )
    .unwrap();
    crate::backend::vault::create(&state.identity_store, key).unwrap();
    assert!(second_model_ready(&state));
}

// ---- Move in scoped passes (SPEC_MOVE_IN §10) ----

fn scoped_scope(private: bool) -> crate::backend::move_in::dream::Scope {
    crate::backend::move_in::dream::Scope {
        plan_id: "1-2".into(),
        proposed_id: "a-1".into(),
        domain_id: "d-1".into(),
        agent_id: AGENT.into(),
        private,
        sessions: vec![crate::backend::move_in::dream::StoredSession {
            tool: "claude_code".into(),
            session_id: "s1".into(),
            zone: "move-in:claude_code".into(),
            name: "import/s1/abcd1234/transcript.jsonl".into(),
            bytes: 0,
        }],
        before_source: None,
    }
}

const MOVE_IN_SESSION: &str = concat!(
    r#"{"type":"user","session_id":"s1","message":{"role":"user","content":"Always use pnpm for installs."},"timestamp":"2026-12-01T10:00:00.000Z"}"#,
    "\n",
    r#"{"type":"assistant","session_id":"s1","message":{"role":"assistant","content":[{"type":"text","text":"Noted."},{"type":"tool_use","id":"t1","name":"Bash"}]},"timestamp":"2026-12-01T10:00:01.000Z"}"#,
    "\n",
    r#"{"type":"user","session_id":"s1","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"TOOL-OUTPUT-NEVER-SENT"}]},"timestamp":"2026-12-01T10:00:02.000Z"}"#,
    "\n"
);

#[tokio::test]
async fn a_move_in_pass_reads_only_trusted_session_text_and_cites_session_and_line() {
    use crate::backend::transcript::provider_end::{FsZone, Zone};
    let _records = open_records();
    let tmp = tempfile::tempdir().unwrap();
    let state = crate::server::tests::test_state();
    add_agent(&state, AGENT, tmp.path());
    let zone = "move-in:claude_code";
    FsZone { fs: &state.filestore, zone }
        .append("import/s1/abcd1234/transcript.jsonl", MOVE_IN_SESSION.as_bytes())
        .unwrap();
    let scope = scoped_scope(false);
    let id = queue_dream_scoped(&state, AGENT, trigger::PERSON, &serde_json::to_string(&scope).unwrap(), NOW).unwrap();
    let seen = std::sync::Mutex::new(String::new());
    let expected = json!({ "ops": [{ "op": "add", "file": "working-style.md",
        "new_text": "Always use pnpm for installs.", "reason": "the person's standing preference",
        "evidence": [{ "source": "s1:1", "quote": "Always use pnpm for installs." }] }] })
    .to_string();
    let got = run_next(&state, &on(), NOW, own(&state), |_c, prompt| {
        *seen.lock().unwrap() = prompt.clone();
        let expected = expected.clone();
        async move { Ok(answer(expected)) }
    })
    .await
    .unwrap();
    assert_eq!(got, Some((id.clone(), End::Ready { ops: 1, dropped: 0 })));
    let prompt = seen.lock().unwrap().clone();
    assert!(prompt.contains("SESSION id=s1:1 by=person"), "{prompt}");
    assert!(prompt.contains("Always use pnpm for installs."));
    assert!(prompt.contains("SESSION id=s1:2 by=agent"), "{prompt}");
    assert!(!prompt.contains("TOOL-OUTPUT-NEVER-SENT"), "tool output never reaches the prompt");
    let dream = state.id_store.dream_get(&id).unwrap().unwrap();
    assert!(dream.read_set.contains("s1:1"), "{}", dream.read_set);
    let ops = state.id_store.dream_ops(&id).unwrap();
    let evidence: serde_json::Value = serde_json::from_str(&ops[0].evidence).unwrap();
    assert_eq!(evidence[0]["source"], "s1:1", "the citation names the session and line");
    assert_eq!(evidence[0]["checked"], true, "the quote resolved in the trusted source");
}

#[tokio::test]
async fn a_private_domains_move_in_pass_is_held_and_nothing_is_sent() {
    let tmp = tempfile::tempdir().unwrap();
    let state = crate::server::tests::test_state();
    add_agent(&state, AGENT, tmp.path());
    let scope = scoped_scope(true);
    let id = queue_dream_scoped(&state, AGENT, trigger::PERSON, &serde_json::to_string(&scope).unwrap(), NOW).unwrap();
    let calls = AtomicUsize::new(0);
    let got = run_next(&state, &on(), NOW, own(&state), |c, p| {
        calls.fetch_add(1, Ordering::SeqCst);
        must_not_be_called(c, p)
    })
    .await
    .unwrap();
    assert!(matches!(got, Some((_, End::Held(ref why))) if why.contains("private")), "{got:?}");
    assert_eq!(calls.load(Ordering::SeqCst), 0, "nothing is sent for a private domain");
    let dream = state.id_store.dream_get(&id).unwrap().unwrap();
    assert_eq!(dream.state, "held");
    assert!(dream.hold_reason.contains("private"), "{}", dream.hold_reason);
}

/// A domain of the plan `scoped_scope` names, holding the session it reads or not.
fn marked_domain(id: &str, holds_it: bool, private: bool, skipped: bool) -> crate::backend::move_in::domains::Domain {
    use crate::backend::move_in::domains::{Confidence, Domain, SessionRef};
    let session = SessionRef {
        tool: "claude_code".into(),
        session_id: "s1".into(),
        path: "/h/s1.jsonl".into(),
        cwd: Some("/w/site".into()),
        started_ms: Some(1),
        ended_ms: Some(2),
        messages: 2,
    };
    Domain {
        id: id.into(),
        name: "Site".into(),
        key: "/w/site".into(),
        folders: vec!["/w/site".into()],
        sessions: if holds_it { vec![session] } else { Vec::new() },
        first_ms: Some(1),
        last_ms: Some(2),
        confidence: Confidence::Clear,
        private,
        skipped,
    }
}

/// A data folder of the test's own, held for as long as the test runs.
fn own_data() -> (crate::data_env_tests::DataEnv, std::sync::MutexGuard<'static, ()>) {
    let lock = crate::test_support::ISOLATED_AUTH_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    (crate::data_env_tests::DataEnv::new(), lock)
}

fn write_map(domains: Vec<crate::backend::move_in::domains::Domain>) {
    let map = crate::backend::move_in::domains::DomainState { version: 1, plan_id: "1-2".into(), updated_ms: 2, domains, privacy: Default::default() };
    crate::backend::move_in::plan::write_domains(&crate::backend::base::get_mux_data_dir(), &map).unwrap();
}

/// The records of the plan `scoped_scope` names, with its work still open: a pass is sent only when the map says so.
fn open_records() -> (crate::data_env_tests::DataEnv, std::sync::MutexGuard<'static, ()>) {
    let data = own_data();
    write_map(vec![marked_domain("d-1", true, false, false)]);
    data
}

/// Queue a Move in pass for an open domain, then leave the map as `domains` (or none) and run it: how it ended, and
/// how many times a model was called.
async fn run_after_marking(domains: Option<Vec<crate::backend::move_in::domains::Domain>>) -> (End, usize) {
    use crate::backend::transcript::provider_end::{FsZone, Zone};
    let _data = own_data();
    let tmp = tempfile::tempdir().unwrap();
    let state = crate::server::tests::test_state();
    add_agent(&state, AGENT, tmp.path());
    FsZone { fs: &state.filestore, zone: "move-in:claude_code" }
        .append("import/s1/abcd1234/transcript.jsonl", MOVE_IN_SESSION.as_bytes())
        .unwrap();
    let scope = serde_json::to_string(&scoped_scope(false)).unwrap();
    queue_dream_scoped(&state, AGENT, trigger::PERSON, &scope, NOW).unwrap();
    if let Some(domains) = domains {
        write_map(domains);
    }
    let calls = AtomicUsize::new(0);
    let got = run_next(&state, &on(), NOW, own(&state), |_c, _p| {
        calls.fetch_add(1, Ordering::SeqCst);
        async { Ok(answer(json!({ "ops": [] }).to_string())) }
    })
    .await
    .unwrap();
    (got.expect("the queued pass was taken").1, calls.load(Ordering::SeqCst))
}

fn assert_not_sent((end, calls): (End, usize)) {
    assert!(matches!(&end, End::Held(why) if why.contains("private or skipped")), "{end:?}");
    assert_eq!(calls, 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_queued_pass_is_not_sent_once_its_work_is_marked_private() {
    assert_not_sent(run_after_marking(Some(vec![marked_domain("d-1", true, true, false)])).await);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_queued_pass_is_not_sent_once_its_work_is_marked_skipped() {
    assert_not_sent(run_after_marking(Some(vec![marked_domain("d-1", true, false, true)])).await);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_queued_pass_is_not_sent_once_its_domain_is_merged_into_a_private_one() {
    assert_not_sent(run_after_marking(Some(vec![marked_domain("d-2", true, true, false)])).await);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_queued_pass_is_not_sent_when_the_plans_map_is_missing() {
    let (end, calls) = run_after_marking(None).await;
    assert!(matches!(&end, End::Held(why) if why.contains("domain map is missing")), "{end:?}");
    assert_eq!(calls, 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_queued_pass_for_work_still_open_is_sent() {
    let (end, calls) = run_after_marking(Some(vec![marked_domain("d-1", true, false, false)])).await;
    assert!(!matches!(end, End::Held(_)), "{end:?}");
    assert_eq!(calls, 1);
}

#[tokio::test]
async fn every_waiting_pass_for_marked_work_is_held_in_one_go_not_each_at_its_turn() {
    let _records = open_records();
    let tmp = tempfile::tempdir().unwrap();
    let state = crate::server::tests::test_state();
    let scope = serde_json::to_string(&scoped_scope(false)).unwrap();
    let ids = [AGENT, "agent-dream-next"].map(|agent| {
        add_agent(&state, agent, &tmp.path().join(agent));
        queue_dream_scoped(&state, agent, trigger::PERSON, &scope, NOW).unwrap()
    });
    let states = || ids.each_ref().map(|id| state.id_store.dream_get(id).unwrap().unwrap().state);

    hold_marked_move_in(&state, NOW);
    assert_eq!(states(), ["queued", "queued"], "open work waits its turn");

    write_map(vec![marked_domain("d-1", true, false, true)]);
    hold_marked_move_in(&state, NOW);
    assert_eq!(states(), ["held", "held"], "the second one does not wait for the first one's turn");
}

#[tokio::test]
async fn a_move_in_pass_whose_agent_is_gone_is_held_and_the_drain_moves_on() {
    let state = crate::server::tests::test_state();
    let scope = scoped_scope(false);
    let mut dream = Dream::queued("mi-gone", memory_kind::PERSONAL, "no-such-agent", trigger::PERSON, NOW);
    dream.scope = serde_json::to_string(&scope).unwrap();
    state.id_store.dream_insert(&dream).unwrap();
    assert!(run_move_in_one(&state, &on(), NOW, &dream).await.unwrap());
    let dream = state.id_store.dream_get("mi-gone").unwrap().unwrap();
    assert_eq!(dream.state, "held");
    assert!(dream.hold_reason.contains("memory folder could not be resolved"), "{}", dream.hold_reason);
}

#[tokio::test]
async fn a_move_in_pass_held_by_the_daily_cap_is_marked_held_so_the_person_can_retry() {
    let _records = open_records();
    let tmp = tempfile::tempdir().unwrap();
    let state = crate::server::tests::test_state();
    add_agent(&state, AGENT, tmp.path());
    spent(&state, "s-cap", AGENT, 0.50);
    let scope = scoped_scope(false);
    let id = queue_dream_scoped(&state, AGENT, trigger::PERSON, &serde_json::to_string(&scope).unwrap(), NOW).unwrap();
    let dream = state.id_store.dream_get(&id).unwrap().unwrap();
    assert!(run_move_in_one(&state, &on(), NOW, &dream).await.unwrap());
    let dream = state.id_store.dream_get(&id).unwrap().unwrap();
    assert_eq!(dream.state, "held");
    assert_eq!(dream.hold_reason, "this agent's daily spend cap is reached");
}

/// A past pass of `agent` that cost `usd` on a priced route, an hour ago.
fn spent(state: &AppState, id: &str, agent: &str, usd: f64) {
    let past = Dream::queued(id, memory_kind::PERSONAL, agent, trigger::NIGHTLY, NOW - 3_600_000);
    state.id_store.dream_insert(&past).unwrap();
    let result = crate::backend::storage::dreams::DreamResult {
        model: "m".into(),
        account_id: "a".into(),
        read_set: "[]".into(),
        caps_hit: "[]".into(),
        input_tokens: 1,
        output_tokens: 1,
        cost: Some(usd),
    };
    assert!(state.id_store.dream_set_result(id, &result).unwrap());
    assert!(state.id_store.dream_move(id, dstate::QUEUED, dstate::RUNNING, "", "", NOW).unwrap());
    assert!(state.id_store.dream_move(id, dstate::RUNNING, dstate::FAILED, "x", "", NOW).unwrap());
}

/// An agent that spent its day's budget, or a fleet that spent its own, leaves the queued dream waiting: nothing is sent
/// and the queue is kept. A dream a person asked for waits too.
#[tokio::test]
async fn an_agents_daily_budget_and_the_fleets_hold_a_queued_dream_and_send_nothing() {
    let (_tmp, state) = seeded();
    spent(&state, "s1", AGENT, 0.50);
    let id = queue_dream(&state, AGENT, trigger::PERSON, NOW).unwrap();
    let got = run_next(&state, &on(), NOW, own(&state), |c, p| must_not_be_called(c, p)).await.unwrap();
    assert!(got.is_none(), "this agent's day is spent");
    assert_eq!(state.id_store.dream_get(&id).unwrap().unwrap().state, "queued", "the queue is kept");

    let (_tmp, state) = seeded();
    spent(&state, "s2", "agent-elsewhere", 5.00);
    let id = queue_dream(&state, AGENT, trigger::PERSON, NOW).unwrap();
    let got = run_next(&state, &on(), NOW, own(&state), |c, p| must_not_be_called(c, p)).await.unwrap();
    assert!(got.is_none(), "the fleet's day is spent");
    assert_eq!(state.id_store.dream_get(&id).unwrap().unwrap().state, "queued");

    let (_tmp, state) = seeded();
    spent(&state, "s3", AGENT, 0.49);
    spent(&state, "s4", "agent-elsewhere", 4.00);
    let id = queue_dream(&state, AGENT, trigger::PERSON, NOW).unwrap();
    let got = run_next(&state, &on(), NOW, own(&state), |_, _| async { Ok(answer(remove_conflict_copy())) }).await.unwrap();
    assert_eq!(got, Some((id, End::Ready { ops: 1, dropped: 0 })), "under both budgets it runs");
}

/// A background pass waits while the person is at the machine or the machine is busy, and stays queued for a later round;
/// one the person asked for does not.
#[tokio::test]
async fn a_background_pass_waits_for_a_quiet_machine_and_a_requested_one_does_not() {
    let (_tmp, state) = seeded();
    let nightly = queue_dream(&state, AGENT, trigger::NIGHTLY, NOW).unwrap();
    for live in [Live { person_active: true, ..Live::default() }, Live { host_under_load: true, ..Live::default() }] {
        let busy = Settings { live, ..on() };
        let got = run_next(&state, &busy, NOW, own(&state), must_not_be_called).await.unwrap();
        assert!(got.is_none(), "nothing ran for {live:?}");
        assert_eq!(state.id_store.dream_get(&nightly).unwrap().unwrap().state, dstate::QUEUED, "{live:?}");
    }

    let (_tmp, state) = seeded();
    let asked = queue_dream(&state, AGENT, trigger::PERSON, NOW).unwrap();
    let busy = Settings { live: Live { person_active: true, host_under_load: true }, ..on() };
    let got = run_next(&state, &busy, NOW, own(&state), |_, _| async { Ok(answer(remove_conflict_copy())) }).await.unwrap();
    assert_eq!(got.map(|(id, _)| id), Some(asked), "a person's own request runs whatever the machine is doing");
}

mod offers {
    use super::*;
    use crate::backend::storage::pollination_offers::{intent, kind, state as ostate, NewOffer, Placed};

    /// An open offer to `AGENT` from another agent, and the dream that will read it.
    fn offered_to_agent(state: &AppState) -> String {
        let n = NewOffer {
            source_agent: "src",
            receiver_agent: AGENT,
            source_note: "cache.md",
            source_version: "v1",
            text: "---\nname: cache\ndescription: the cache\nmetadata:\n  type: project\n---\nClean the cache weekly.\n",
            kind: kind::FACT,
            intent: intent::SHARE,
            reason: "fits",
            source_dream_id: "sp1",
            source_op_id: "",
            now_ms: NOW,
        };
        match state.id_store.offer_place(&n).unwrap() {
            Placed::Placed(o) => o.id,
            Placed::Refused(why) => panic!("refused: {why}"),
        }
    }

    async fn pass_prompt(state: &AppState, settings: &Settings, reply: String) -> String {
        queue_dream(state, AGENT, trigger::PERSON, NOW).unwrap();
        let seen = std::sync::Mutex::new(String::new());
        run_next(state, settings, NOW, own(state), |_call, prompt| {
            *seen.lock().unwrap() = prompt;
            std::future::ready(Ok(answer(reply)))
        })
        .await
        .unwrap();
        seen.into_inner().unwrap()
    }

    #[tokio::test]
    async fn a_pass_is_given_its_agents_open_offers_only_while_pollination_is_on() {
        let (_tmp, state) = seeded();
        let id = offered_to_agent(&state);
        let no = json!({ "ops": [], "offers": [{ "offer": id, "decision": "decline", "reason": "not mine" }] }).to_string();
        let off = pass_prompt(&state, &on(), no.clone()).await;
        assert!(!off.contains("from=src") && !off.contains("Clean the cache weekly."), "pollination is off by default");
        assert_eq!(state.id_store.offer_get(&id).unwrap().unwrap().state, ostate::OFFERED, "a decision about an offer it was not given does nothing");
        // Switched on, the next pass reads it, names who sent it, and its decline ends the offer.
        state.id_store.dream_move(&state.id_store.dream_list(None, Some(AGENT), None, 10).unwrap()[0].id, dstate::READY, dstate::REJECTED, "", "person", NOW).unwrap();
        let prompt = pass_prompt(&state, &Settings { pollination: true, ..on() }, no).await;
        assert!(prompt.contains(&format!("OFFER id={id} from=src kind=fact note=cache.md why=fits")), "{prompt}");
        assert!(prompt.contains("Clean the cache weekly."));
        let got = state.id_store.offer_get(&id).unwrap().unwrap();
        assert_eq!((got.state.as_str(), got.outcome_reason.as_str()), (ostate::DECLINED, "not mine"));
    }

    #[tokio::test]
    async fn a_note_offered_for_hand_over_is_not_dropped_by_its_own_pass_until_a_receiver_holds_it() {
        let (_tmp, state) = seeded();
        let n = NewOffer {
            source_agent: AGENT,
            receiver_agent: "rcv",
            source_note: "tests__conflict_ab12.md",
            source_version: "v1",
            text: "---\nname: tests\ndescription: the tests\nmetadata:\n  type: project\n---\nRun cargo tests one at a time.\n",
            kind: kind::FACT,
            intent: intent::HAND_OVER,
            reason: "fits",
            source_dream_id: "sp1",
            source_op_id: "",
            now_ms: NOW,
        };
        let Placed::Placed(offer) = state.id_store.offer_place(&n).unwrap() else { panic!("not placed") };
        let ops_of_all = |state: &AppState| -> usize {
            let dreams = state.id_store.dream_list(None, Some(AGENT), None, 10).unwrap();
            dreams.iter().map(|d| state.id_store.dream_ops(&d.id).unwrap().len()).sum()
        };
        let settings = Settings { pollination: true, ..on() };
        pass_prompt(&state, &settings, remove_conflict_copy()).await;
        let dreams = state.id_store.dream_list(None, Some(AGENT), None, 10).unwrap();
        assert_eq!(ops_of_all(&state), 0, "the removal of a note nobody holds yet is dropped");
        assert!(dreams[0].caps_hit.contains("tests__conflict_ab12.md: this note was offered to be handed over"), "{}", dreams[0].caps_hit);
        // Once the receiver has refused it the fact is the source's again, and the same removal stands.
        state.id_store.dream_move(&dreams[0].id, dstate::READY, dstate::REJECTED, "", "person", NOW).unwrap();
        assert!(state.id_store.offer_move(&offer.id, ostate::DECLINED, &Default::default(), NOW).unwrap());
        pass_prompt(&state, &settings, remove_conflict_copy()).await;
        assert_eq!(ops_of_all(&state), 1);
        // Switched off, nothing is held.
        let (_tmp2, state2) = seeded();
        state2.id_store.offer_place(&n).unwrap();
        pass_prompt(&state2, &on(), remove_conflict_copy()).await;
        assert_eq!(ops_of_all(&state2), 1);
    }

    #[tokio::test]
    async fn a_note_a_receiver_holds_is_replaced_by_a_pointer_once_and_not_again() {
        use crate::backend::storage::agent_native_memory_versions::content_hash;
        let (_tmp, state) = seeded();
        let tmp_receiver = tempfile::tempdir().unwrap();
        add_agent(&state, "rcv", tmp_receiver.path());
        let note = "---\nname: tests\ndescription: how the tests run\nmetadata:\n  type: project\n---\nRun cargo tests one at a time.\n";
        memory_write_impl(&state, AGENT, "tests.md", note, None).unwrap();
        // The receiver kept the note (its text sits under an origin line in its own note).
        let held = "---\nname: tests\n---\nReported by Source.\n\nRun cargo tests one at a time.\n".to_string();
        memory_write_impl(&state, "rcv", "tests-kept.md", &held, None).unwrap();
        let n = NewOffer {
            source_agent: AGENT,
            receiver_agent: "rcv",
            source_note: "tests.md",
            source_version: &content_hash(note),
            text: note,
            kind: kind::FACT,
            intent: intent::HAND_OVER,
            reason: "their area",
            source_dream_id: "sp1",
            source_op_id: "",
            now_ms: NOW,
        };
        let Placed::Placed(offer) = state.id_store.offer_place(&n).unwrap() else { panic!("not placed") };
        let receipt = format!("tests-kept.md:{}", content_hash(&held));
        let outcome = crate::backend::storage::pollination_offers::Outcome { receipt: &receipt, ..Default::default() };
        assert!(state.id_store.offer_move(&offer.id, ostate::ACCEPTED, &outcome, NOW).unwrap());
        // A tie to a pass that never recorded its operations (it was held first) is no pointer: this pass writes it.
        assert!(state.id_store.offer_set_pointer(&offer.id, "ghost", "ghost-op0").unwrap());
        let settings = Settings { pollination: true, ..on() };
        pass_prompt(&state, &settings, json!({ "ops": [] }).to_string()).await;
        let dreams = state.id_store.dream_list(None, Some(AGENT), None, 10).unwrap();
        let first = dreams[0].id.clone();
        let ops = state.id_store.dream_ops(&first).unwrap();
        assert_eq!(ops.len(), 1, "{}", dreams[0].caps_hit);
        assert_eq!((ops[0].op.as_str(), ops[0].filename.as_str()), ("rewrite", "tests.md"));
        assert!(ops[0].new_text.contains("how the tests run: now held by rcv, note tests-kept.md."), "{}", ops[0].new_text);
        let got = state.id_store.offer_get(&offer.id).unwrap().unwrap();
        assert_eq!((got.pointer_dream_id.as_str(), got.pointer_op_id.as_str()), (dreams[0].id.as_str(), ops[0].id.as_str()));
        // While that pass waits for a person, the next one writes none.
        let ops_of_all = |state: &AppState| -> usize {
            let all = state.id_store.dream_list(None, Some(AGENT), None, 10).unwrap();
            all.iter().map(|d| state.id_store.dream_ops(&d.id).unwrap().len()).sum()
        };
        pass_prompt(&state, &settings, json!({ "ops": [] }).to_string()).await;
        assert_eq!(ops_of_all(&state), 1);
        // A pointer nobody applied is written again once its pass was rejected.
        state.id_store.dream_move(&first, dstate::READY, dstate::REJECTED, "", "person", NOW).unwrap();
        pass_prompt(&state, &settings, json!({ "ops": [] }).to_string()).await;
        assert_eq!(ops_of_all(&state), 2);
    }

    #[test]
    fn the_setting_reads_as_a_switch_that_is_off_unless_set() {
        assert!(!settings_from_extra(&Default::default()).pollination);
        let on = [(SETTING_POLLINATION.to_string(), json!(true))].into_iter().collect();
        assert!(settings_from_extra(&on).pollination);
        let odd = [(SETTING_POLLINATION.to_string(), json!("yes"))].into_iter().collect();
        assert!(!settings_from_extra(&odd).pollination);
    }
}

#[test]
fn the_second_check_is_priced_and_bounded_as_its_call_is_made() {
    use crate::backend::model_gateway::bedrock::Profile;
    // Chat Completions models answer no more than their own limit, and take no profile price.
    let deepseek = checker_price("deepseek.v3.2", Profile::Us).unwrap();
    assert_eq!(deepseek.max_output_tokens, 8_192);
    let listed = bedrock_price("deepseek.v3.2").unwrap();
    assert_eq!((deepseek.input_per_million, deepseek.output_per_million), (listed.input_per_million, listed.output_per_million));
    // A model asked for under the person's profile costs what that profile charges.
    let (global, us) = (checker_price(BEDROCK_PROPOSER, Profile::Global).unwrap(), checker_price(BEDROCK_PROPOSER, Profile::Us).unwrap());
    assert_eq!(global.max_output_tokens, u64::from(MAX_OUTPUT_TOKENS));
    assert!((us.output_per_million - global.output_per_million * 1.1).abs() < 1e-9);
    assert!((us.input_per_million - global.input_per_million * 1.1).abs() < 1e-9);
}

#[tokio::test]
async fn a_queued_automatic_dream_is_held_when_its_agent_has_left_the_scope_since() {
    let (_tmp, state) = seeded();
    let id = queue_dream(&state, AGENT, trigger::NIGHTLY, NOW).unwrap();
    state.config_watcher.update_settings(serde_json::from_value(serde_json::json!({ "dreams:never": [AGENT] })).unwrap());
    let got = run_next(&state, &on(), NOW, own(&state), must_not_be_called).await.unwrap();
    assert!(got.is_none(), "no pass ran");
    let held = state.id_store.dream_get(&id).unwrap().unwrap();
    assert_eq!(held.state, dstate::HELD);
    assert!(held.hold_reason.contains("never to dream"), "{}", held.hold_reason);
    // One the person asked for is theirs.
    let asked = queue_dream(&state, AGENT, trigger::PERSON, NOW).unwrap();
    let got = run_next(&state, &on(), NOW, own(&state), |_, _| async { Ok(answer(remove_conflict_copy())) }).await.unwrap();
    assert_eq!(got.map(|(id, _)| id), Some(asked));
}
