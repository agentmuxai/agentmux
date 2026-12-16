// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::memory::dream_runner::End;
use crate::backend::memory::lessons_scope::{to_json, Range};
use crate::backend::memory::native_files::agent_dream_account;
use crate::server::app_api::dream_run::{run_next, Call, Settings};
use crate::server::app_api::memory_write_impl;
use serde_json::json;

const AGENT: &str = "agent-lessons";
const NOW: i64 = 1_800_000_000_000;

fn seeded() -> (tempfile::TempDir, AppState) {
    let tmp = tempfile::tempdir().unwrap();
    let state = crate::server::tests::test_state();
    let mut def = crate::backend::storage::AgentDefinition {
        working_directory: tmp.path().to_string_lossy().to_string(),
        ..crate::backend::storage::agents::test_agent_def(AGENT, AGENT, "claude", "host", 0, "")
    };
    state.mstore.agent_def_insert(&mut def).unwrap();
    memory_write_impl(&state, AGENT, "MEMORY.md", "- [Tests](tests.md)", None).unwrap();
    memory_write_impl(&state, AGENT, "tests.md", "Run cargo tests one at a time.", None).unwrap();
    (tmp, state)
}

fn scope() -> String {
    to_json(vec![Range { session_id: "s1".into(), first_pos: 0, last_pos: 1 }])
}

fn must_not_be_called(_: Call, _: String) -> std::future::Ready<Result<crate::backend::memory::dream_runner::ModelAnswer, crate::backend::memory::dream_runner::CallFailed>> {
    std::future::ready(Err(crate::backend::memory::dream_runner::CallFailed::from("must not be called".to_string())))
}

#[test]
fn lessons_are_off_unless_the_person_turned_them_on() {
    let mut extra = HashMap::new();
    assert!(!enabled(&extra));
    extra.insert(SETTING_LESSONS.to_string(), json!(true));
    assert!(enabled(&extra));
    extra.insert(SETTING_LESSONS.to_string(), json!("yes"));
    assert!(!enabled(&extra), "only a boolean true turns it on");
}

#[tokio::test]
async fn nothing_is_queued_while_lessons_are_off() {
    let (_tmp, state) = seeded();
    assert_eq!(queue_after_history(&state, AGENT, NOW).unwrap(), None);
    assert!(state.id_store.dream_list(Some(memory_kind::PERSONAL), Some(AGENT), None, 10).unwrap().is_empty());
}

/// Lessons read conversations: a memory that dreams on the agent's own sign-in does not send them anywhere.
#[tokio::test]
async fn a_lessons_dream_is_held_and_nothing_is_sent_unless_the_dreams_use_the_private_route() {
    let (_tmp, state) = seeded();
    let id = queue_dream_scoped(&state, AGENT, trigger::LESSONS, &scope(), NOW).unwrap();
    let settings = Settings { enabled: true, via: Via::Cli, ..Settings::default() };
    let got = run_next(&state, &settings, NOW, |id| agent_dream_account(&state.mstore, id), must_not_be_called).await.unwrap();
    assert_eq!(got, Some((id.clone(), End::Held(HELD_ROUTE.to_string()))));
    let d = state.id_store.dream_get(&id).unwrap().unwrap();
    assert_eq!((d.state.as_str(), d.hold_reason.as_str()), (dstate::HELD, HELD_ROUTE));
}

#[tokio::test]
async fn a_lessons_dream_whose_messages_cannot_be_read_is_held_with_the_reason_and_nothing_is_sent() {
    let (_tmp, state) = seeded();
    let id = queue_dream_scoped(&state, AGENT, trigger::LESSONS, &scope(), NOW).unwrap();
    let settings = Settings { enabled: true, via: Via::Bedrock, ..Settings::default() };
    let got = run_next(&state, &settings, NOW, |id| agent_dream_account(&state.mstore, id), must_not_be_called).await.unwrap();
    let Some((got_id, End::Held(why))) = got else { panic!("not held: {got:?}") };
    assert_eq!(got_id, id);
    assert!(why.contains("none of the messages"), "{why}");
    assert_eq!(state.id_store.dream_get(&id).unwrap().unwrap().state, dstate::HELD);
}

#[tokio::test]
async fn a_scope_that_is_not_a_lessons_scope_is_refused_with_why() {
    let (_tmp, state) = seeded();
    let mut d = Dream::queued("l1", memory_kind::PERSONAL, AGENT, trigger::LESSONS, NOW);
    d.scope = "{".to_string();
    let e = read_sources(&state, &d).unwrap_err();
    assert!(e.contains("could not be read"), "{e}");
}
