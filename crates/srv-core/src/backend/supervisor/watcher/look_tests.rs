// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The look at a quiet agent: nothing is asked at a turn's end, the look asks unless something has taken the pane over,
//! and what is free to know is asked first. The panes have no CLI to run, so a look that reaches the judge finds none and
//! pauses with that sentence: the sign that a judge would have been asked.

use std::sync::Arc;

use serde_json::json;

use crate::backend::blockcontroller::health::TriggerKind;
use crate::backend::obj::Block;
use crate::backend::storage::filestore::{FileMeta, FileOpts};
use crate::backend::storage::store::Store;
use crate::backend::supervisor::settings::{self, SupervisorSettings};
use crate::backend::supervisor::{runner, SupervisorAction, SupervisorState, SupervisorStatus, META_MODE};

use super::super::{for_test, Supervisor};

/// A Claude pane in Steady that has just answered, with the Supervisor on and ten minutes of quiet before it is judged.
fn answered(agent: &str) -> (Arc<Store>, Arc<Supervisor>, String) {
    settings::set_enabled_for_test(true);
    settings::set_settings_for_test(SupervisorSettings { quiet_minutes: 10, hourly: 0, ..SupervisorSettings::default() });
    let store = Arc::new(Store::open_in_memory().unwrap());
    let sup = for_test(store.clone());
    let mut block = Block { oid: uuid::Uuid::new_v4().to_string(), ..Default::default() };
    for (k, v) in [("agentProvider", "claude"), ("agentOutputFormat", "claude-stream-json"), ("agentId", agent), (META_MODE, "steady")] {
        block.meta.insert(k.into(), json!(v));
    }
    store.insert(&mut block).unwrap();
    let line = json!({ "type": "assistant", "message": { "content": [{ "type": "text", "text": "I fixed the first part." }] } });
    sup.filestore.make_file(&block.oid, "output", FileMeta::new(), FileOpts::default()).unwrap();
    sup.filestore.append_data(&block.oid, "output", format!("{line}\n").as_bytes()).unwrap();
    (store, sup, block.oid)
}

fn state(store: &Store, pane: &str) -> SupervisorState {
    SupervisorState::from_meta(&store.get::<Block>(pane).unwrap().unwrap().meta).expect("a state")
}

async fn turn_ends(sup: &Arc<Supervisor>, pane: &str) {
    sup.evaluate(pane, Some(TriggerKind::Agent), 2, true, false).await;
}

fn set_meta(store: &Store, pane: &str, entries: &[(&str, serde_json::Value)]) {
    let mut block = store.get::<Block>(pane).unwrap().unwrap();
    for (k, v) in entries {
        block.meta.insert((*k).to_string(), v.clone());
    }
    store.update(&mut block).unwrap();
}

/// The person types to `agent` now. A draft is kept only for an agent the store knows.
fn types_to(store: &Store, agent: &str) -> u64 {
    let at = agentmux_common::time::now_ms_u64();
    store.conn().lock().unwrap().execute("INSERT INTO db_agents (id, name, provider) VALUES (?1, 'A', 'claude')", [agent]).unwrap();
    assert!(store.input_draft_set(agent, "wait", at as i64).unwrap(), "the typing is recorded");
    at
}

/// The generation the pane's armed look runs at.
fn generation(sup: &Supervisor, pane: &str) -> u64 {
    *sup.generations.lock().unwrap().get(pane).unwrap()
}

#[tokio::test]
async fn a_turn_end_asks_no_judge_and_keeps_when_it_looks_again() {
    let (store, sup, pane) = answered("agent-look-later");
    let before = agentmux_common::time::now_ms_u64();
    turn_ends(&sup, &pane).await;
    let state = state(&store, &pane);
    assert_eq!(state.status, SupervisorStatus::Watching);
    assert!(state.look_at_ms >= before + 600_000, "{}", state.look_at_ms);
    assert!(state.history.is_empty(), "nothing is decided yet");
}

#[tokio::test]
async fn a_quiet_agent_is_judged_at_the_look_and_a_newer_turn_takes_the_look_over() {
    let (store, sup, pane) = answered("agent-look-now");
    turn_ends(&sup, &pane).await;
    let first = generation(&sup, &pane);
    turn_ends(&sup, &pane).await;
    sup.look_now(&pane, first).await;
    assert!(state(&store, &pane).history.is_empty(), "the earlier turn's look does nothing");
    sup.look_now(&pane, generation(&sup, &pane)).await;
    let state = state(&store, &pane);
    assert_eq!((state.status, state.reason.as_str()), (SupervisorStatus::Paused, runner::NO_JUDGE));
    assert_eq!(state.look_at_ms, 0);
}

#[tokio::test]
async fn a_look_waits_while_the_person_types_to_the_agent() {
    let (store, sup, pane) = answered("agent-look-typed");
    turn_ends(&sup, &pane).await;
    let typed_at = types_to(&store, "agent-look-typed");
    sup.look_now(&pane, generation(&sup, &pane)).await;
    let state = state(&store, &pane);
    assert!(state.history.is_empty(), "no judge was asked");
    assert_eq!(state.look_at_ms, typed_at + crate::backend::supervisor::send_gate::TYPING_QUIET_MS);
}

#[tokio::test]
async fn the_time_a_pane_says_is_one_it_can_keep_after_the_person_wrote() {
    let (store, sup, pane) = answered("agent-look-just-written");
    settings::set_settings_for_test(SupervisorSettings { quiet_minutes: 1, cooldown_secs: 0, hourly: 0, ..SupervisorSettings::default() });
    let wrote_at = types_to(&store, "agent-look-just-written");
    turn_ends(&sup, &pane).await;
    assert_eq!(state(&store, &pane).look_at_ms, wrote_at + crate::backend::supervisor::send_gate::TYPING_QUIET_MS);
}

#[tokio::test]
async fn a_rule_that_keeps_the_judge_away_is_said_and_does_not_ask_for_the_person() {
    let (store, sup, pane) = answered("agent-look-own-server");
    settings::set_settings_for_test(SupervisorSettings { quiet_minutes: 0, cooldown_secs: 0, hourly: 0, ..SupervisorSettings::default() });
    set_meta(&store, &pane, &[("cmd:env", json!({ "ANTHROPIC_BASE_URL": "http://127.0.0.1:9" }))]);
    turn_ends(&sup, &pane).await;
    let state = state(&store, &pane);
    assert_eq!(state.status, SupervisorStatus::Watching);
    assert!(state.reason.starts_with(runner::NOT_JUDGED), "{}", state.reason);
    assert_eq!(state.history.iter().map(|d| d.action).collect::<Vec<_>>(), vec![SupervisorAction::Waited]);
}

#[tokio::test]
async fn a_pane_not_judged_for_want_of_the_switch_says_so_and_whose_account_would_read() {
    let (store, sup, pane) = answered("agent-look-bedrock");
    settings::set_settings_for_test(SupervisorSettings { quiet_minutes: 0, cooldown_secs: 0, hourly: 0, ..SupervisorSettings::default() });
    set_meta(&store, &pane, &[("cmd", json!("claude")), ("cmd:env", json!({ "CLAUDE_CODE_USE_BEDROCK": "1" })), ("agent:run_account", json!("acct-1"))]);
    // Whichever sign-in would be used, the pane's own or this donor's, it is the same account.
    let mut donor = Block { oid: uuid::Uuid::new_v4().to_string(), ..Default::default() };
    for (k, v) in [("agentProvider", "claude"), ("cmd", "claude"), ("agentId", "donor"), ("agent:run_account", "acct-1")] {
        donor.meta.insert(k.into(), json!(v));
    }
    store.insert(&mut donor).unwrap();
    turn_ends(&sup, &pane).await;
    let state = state(&store, &pane);
    assert_eq!(state.status, SupervisorStatus::Watching);
    assert!(state.reason.contains("Let Claude judge agents on other providers"), "{}", state.reason);
    assert_eq!(state.judge_account, "acct-1");
}

#[tokio::test]
async fn a_stop_takes_the_look_away() {
    let (store, sup, pane) = answered("agent-look-stopped");
    turn_ends(&sup, &pane).await;
    crate::backend::user_stop::note_user_stop(&pane);
    sup.look_now(&pane, generation(&sup, &pane)).await;
    let state = state(&store, &pane);
    assert_eq!(state.status, SupervisorStatus::Watching);
    assert!(state.reason.starts_with("You stopped it"), "{}", state.reason);
    assert_eq!(state.look_at_ms, 0, "nothing says it looks again");
}

#[tokio::test]
async fn a_new_turn_takes_the_look_away_also_one_that_is_never_judged() {
    let (store, sup, pane) = answered("agent-look-new-turn");
    turn_ends(&sup, &pane).await;
    sup.turn_started(&pane);
    assert_eq!(state(&store, &pane).look_at_ms, 0);
}

#[tokio::test]
async fn a_hidden_memory_turn_leaves_the_look_waiting_and_it_still_judges() {
    let (store, sup, pane) = answered("agent-look-hidden");
    turn_ends(&sup, &pane).await;
    let armed = generation(&sup, &pane);
    crate::ambient::digest::set_hidden_reinjection_active(&pane, true);
    sup.turn_started(&pane);
    sup.evaluate(&pane, Some(TriggerKind::System), 1, true, false).await;
    assert!(state(&store, &pane).look_at_ms > 0, "still to come");
    assert_eq!(generation(&sup, &pane), armed, "and still the same look");
    sup.look_now(&pane, armed).await;
    crate::ambient::digest::set_hidden_reinjection_active(&pane, false);
    assert_eq!(state(&store, &pane).reason, runner::NO_JUDGE, "a judge was asked for");
}

#[tokio::test]
async fn a_stored_look_of_an_agent_wanted_stopped_is_dropped_at_start() {
    let (store, sup, pane) = answered("agent-look-wanted-stopped");
    turn_ends(&sup, &pane).await;
    set_meta(&store, &pane, &[("agent:desired", json!("stopped"))]);
    for_test(store.clone()).drop_restarted_waits();
    assert_eq!(state(&store, &pane).look_at_ms, 0);
}

#[tokio::test]
async fn the_next_agent_in_a_pane_inherits_nothing_of_the_last_ones_run() {
    let (store, sup, pane) = answered("agent-look-left");
    let run = SupervisorState { continuations: 5, ..SupervisorState::default() };
    sup.runs.lock().unwrap().insert(pane.clone(), run);
    let block = store.get::<Block>(&pane).unwrap().unwrap();
    let mode = crate::backend::supervisor::SupervisorMode::Steady;
    assert_eq!(sup.state_for(&pane, &block, mode, 1).continuations, 0, "its meta holds no state: the run is over");
}

#[tokio::test]
async fn a_daily_cap_is_looked_at_again_when_the_day_turns() {
    let (store, sup, pane) = answered("agent-look-capped");
    settings::set_settings_for_test(SupervisorSettings { quiet_minutes: 0, cooldown_secs: 0, hourly: 0, daily_agent: 1, ..SupervisorSettings::default() });
    set_meta(&store, &pane, &[("cmd", json!("claude")), ("cmd:env", json!({ "CLAUDE_CONFIG_DIR": "a-config-dir-of-this-test" }))]);
    let block = store.get::<Block>(&pane).unwrap().unwrap();
    sup.admit_call_for_test(&block).expect("the day's one call");
    let before = agentmux_common::time::now_ms_u64();
    turn_ends(&sup, &pane).await;
    let state = state(&store, &pane);
    assert_eq!(state.status, SupervisorStatus::Paused, "{}", state.reason);
    assert_eq!(state.look_at_ms, crate::backend::supervisor::caps::next_day_ms(before));
}

#[tokio::test]
async fn with_no_quiet_time_and_no_cooldown_it_is_judged_at_once() {
    let (store, sup, pane) = answered("agent-look-off");
    settings::set_settings_for_test(SupervisorSettings { quiet_minutes: 0, cooldown_secs: 0, hourly: 0, ..SupervisorSettings::default() });
    turn_ends(&sup, &pane).await;
    assert_eq!(state(&store, &pane).reason, runner::NO_JUDGE);
}
