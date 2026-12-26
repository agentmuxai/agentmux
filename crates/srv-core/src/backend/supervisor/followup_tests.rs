// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The Supervisor's evaluation and delivery edges: a mute that cancels an evaluation, a continuation dropped after Off,
//! and a judge retry that counts against the caps.

use std::sync::Arc;

use super::control::{Rank, SetBy};
use super::policy::TurnFacts;
use super::runner::{Ask, JudgeTarget};
use super::*;
use crate::ambient::digest::TurnEnding;
use crate::backend::blockcontroller::health::TriggerKind;
use crate::backend::notify::policy::NotifyKind;
use crate::backend::obj::Block;
use crate::backend::storage::store::Store;
use crate::backend::supervisor::settings::SupervisorSettings;

/// The person, who may mute any pane: these panes have a mode with no record of who set it, which counts as theirs.
fn person() -> SetBy {
    SetBy { rank: Rank::Person, by: String::new(), at_ms: 1 }
}

/// A supervised Codex pane in Steady whose stored run state says `status`.
fn pane_in(store: &Store, agent_id: &str, status: SupervisorStatus) -> String {
    let mut block = Block { oid: uuid::Uuid::new_v4().to_string(), ..Default::default() };
    for (k, v) in [("agentProvider", "codex"), ("agentOutputFormat", "codex-json"), ("agentId", agent_id)] {
        block.meta.insert(k.into(), serde_json::json!(v));
    }
    block.meta.insert(META_MODE.into(), serde_json::json!("steady"));
    let mut state = SupervisorState::new(SupervisorMode::Steady, 0);
    state.status = status;
    block.meta.insert(META_STATE.into(), serde_json::to_value(&state).unwrap());
    store.insert(&mut block).unwrap();
    block.oid
}

fn facts() -> TurnFacts {
    TurnFacts {
        trigger: Some(TriggerKind::User),
        steps: 5,
        ending: TurnEnding::Statement,
        supervisor_cancelled: false,
        background_running: false,
        reply: "r1".to_string(),
        now_ms: 1_000_000,
        unavailable: None,
        limits: None,
    }
}

/// A mute that cancels the evaluation of a finished turn (while it is judged, or waits out its cooldown) must not lose the
/// "finished" notice the router left to the Supervisor: it goes out once, when the mute cancels the evaluation.
#[test]
fn muting_a_pane_mid_evaluation_still_sends_the_finished_notice_once() {
    for status in [SupervisorStatus::Judging, SupervisorStatus::Waiting] {
        settings::set_enabled_for_test(true);
        let store = Arc::new(Store::open_in_memory().unwrap());
        let sup = watcher::for_test(store.clone());
        let pane = pane_in(&store, "agent-mid-evaluation", status);
        sup.hold_notice_for_test(&pane, Some(TriggerKind::User));

        sup.mute(&pane, 30, &person(), "building").unwrap();
        assert_eq!(sup.notices_for_test(), vec![(pane.clone(), NotifyKind::TurnCompleted)], "{status:?}");

        sup.mute(&pane, 10, &person(), "building").unwrap();
        assert_eq!(sup.notices_for_test().len(), 1, "{status:?}: the second mute has no evaluation left to cancel");
    }
}

/// A pane with no evaluation in flight has nothing to cancel, so a mute sends no notice for a turn that was already settled.
#[test]
fn muting_a_pane_with_no_evaluation_in_flight_sends_no_notice() {
    settings::set_enabled_for_test(true);
    let store = Arc::new(Store::open_in_memory().unwrap());
    let sup = watcher::for_test(store.clone());
    let pane = pane_in(&store, "agent-settled", SupervisorStatus::Watching);
    sup.hold_notice_for_test(&pane, Some(TriggerKind::User));
    sup.mute(&pane, 30, &person(), "building").unwrap();
    assert!(sup.notices_for_test().is_empty());
}

/// The server layer asks just before it dispatches a continuation: turning the pane Off while the turn was being prepared
/// (the spawn environment, a container runtime) drops it. A message the Supervisor is not delivering is not its to refuse.
#[tokio::test]
async fn a_continuation_is_dropped_when_the_pane_is_turned_off_while_its_turn_is_prepared() {
    settings::set_enabled_for_test(true);
    let store = Arc::new(Store::open_in_memory().unwrap());
    let sup = watcher::for_test(store.clone());
    let pane = pane_in(&store, "agent-turned-off", SupervisorStatus::Watching);
    assert!(sup.delivery_wanted(&pane), "nothing is being delivered");

    sup.start_delivery_for_test(&pane);
    assert!(sup.delivery_wanted(&pane), "still on, nothing newer");

    sup.set_mode(&pane, SupervisorMode::Off).await.unwrap();
    assert!(!sup.delivery_wanted(&pane), "Off landed between the route answer and the dispatch");
}

/// A lead that stops the agent while its turn is being prepared is not overruled by it (#51418).
#[test]
fn a_continuation_is_dropped_when_the_agent_is_stopped_while_its_turn_is_prepared() {
    use crate::backend::agent_state::{DESIRED_STOPPED, META_DESIRED};
    settings::set_enabled_for_test(true);
    let store = Arc::new(Store::open_in_memory().unwrap());
    let sup = watcher::for_test(store.clone());
    let pane = pane_in(&store, "agent-stopped-by-lead", SupervisorStatus::Watching);
    sup.start_delivery_for_test(&pane);
    assert!(sup.delivery_wanted(&pane));
    let mut block = store.get::<Block>(&pane).unwrap().unwrap();
    block.meta.insert(META_DESIRED.into(), serde_json::json!(DESIRED_STOPPED));
    store.update(&mut block).unwrap();
    assert!(!sup.delivery_wanted(&pane));
}

/// A newer request for the pane (a mute, a newer turn) takes the pane over too, and so does switching the Supervisor off.
#[test]
fn a_continuation_is_dropped_when_a_newer_request_takes_the_pane_over() {
    settings::set_enabled_for_test(true);
    let store = Arc::new(Store::open_in_memory().unwrap());
    let sup = watcher::for_test(store.clone());
    let pane = pane_in(&store, "agent-taken-over", SupervisorStatus::Watching);
    sup.start_delivery_for_test(&pane);
    sup.new_generation_for_test(&pane);
    assert!(!sup.delivery_wanted(&pane));

    let other = pane_in(&store, "agent-switched-off", SupervisorStatus::Watching);
    sup.start_delivery_for_test(&other);
    assert!(sup.delivery_wanted(&other));
    settings::set_enabled_for_test(false);
    assert!(!sup.delivery_wanted(&other));
    settings::set_enabled_for_test(true);
}

/// A judge target whose server refuses the connection: every call fails, as a timed-out CLI does.
fn failing_target() -> JudgeTarget {
    JudgeTarget {
        ask: Ask::Local { base: "http://127.0.0.1:9".to_string(), model: "m".to_string() },
        runner: runner::LOCAL_MODEL,
        sign_in: String::new(),
        account_id: String::new(),
        model: "m".to_string(),
        account: String::new(),
    }
}

/// The retry of a failed judge call is a call too: with the agent's daily cap at 1 the first failed call used it up, so the
/// retry is refused with the cap's sentence and no second call is made or counted.
#[tokio::test]
async fn a_judge_retry_is_refused_by_the_daily_cap_the_first_call_used_up() {
    settings::set_enabled_for_test(true);
    settings::set_settings_for_test(SupervisorSettings { daily_agent: 1, hourly: 0, daily: 0, ..SupervisorSettings::default() });
    let store = Arc::new(Store::open_in_memory().unwrap());
    let sup = watcher::for_test(store.clone());
    let pane = pane_in(&store, "agent-retry-capped", SupervisorStatus::Watching);
    let block = store.get::<Block>(&pane).unwrap().unwrap();
    let ticket = sup.admit_call_for_test(&block).expect("its first call of the day");
    let state = SupervisorState::new(SupervisorMode::Steady, 0);
    let f = facts();
    let turn = judge::Turn::new(SupervisorMode::Steady, "", &state, &f, "");
    let generation = sup.new_generation_for_test(&pane);

    let (verdict, why, _) = sup.run_judge(&pane, generation, &turn, &failing_target(), ticket).await.expect("a failed judgement is reported");
    assert!(verdict.is_none());
    assert!(why.starts_with("Daily limit reached: this agent has used 1 judge calls today"), "{why}");
    assert!(caps::is_refusal(&why));
    let today = caps::day_of(agentmux_common::time::now_ms_u64());
    assert_eq!(store.supervisor_judge_day(today, "agent-retry-capped").unwrap().agent, 1, "only the first call was counted");
}

/// With room in the cap the retry goes ahead, and is counted: two calls for the one turn.
#[tokio::test]
async fn a_judge_retry_inside_the_cap_is_counted_as_a_second_call() {
    settings::set_enabled_for_test(true);
    settings::set_settings_for_test(SupervisorSettings { daily_agent: 5, hourly: 0, daily: 0, ..SupervisorSettings::default() });
    let store = Arc::new(Store::open_in_memory().unwrap());
    let sup = watcher::for_test(store.clone());
    let pane = pane_in(&store, "agent-retry-counted", SupervisorStatus::Watching);
    let block = store.get::<Block>(&pane).unwrap().unwrap();
    let ticket = sup.admit_call_for_test(&block).expect("its first call of the day");
    let state = SupervisorState::new(SupervisorMode::Steady, 0);
    let f = facts();
    let turn = judge::Turn::new(SupervisorMode::Steady, "", &state, &f, "");
    let generation = sup.new_generation_for_test(&pane);

    let (verdict, why, _) = sup.run_judge(&pane, generation, &turn, &failing_target(), ticket).await.expect("a failed judgement is reported");
    assert!(verdict.is_none());
    assert!(!caps::is_refusal(&why), "{why}");
    let today = caps::day_of(agentmux_common::time::now_ms_u64());
    assert_eq!(store.supervisor_judge_day(today, "agent-retry-counted").unwrap().agent, 2, "the retry is a call too");
}
