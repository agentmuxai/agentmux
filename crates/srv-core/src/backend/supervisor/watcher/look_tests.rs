// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The look at a quiet agent: nothing is asked at a turn's end, the look asks unless something has taken the pane over,
//! and what is free to know is asked first. The panes have no CLI to run, so a look that reaches the judge finds none and
//! pauses with that sentence: the sign that a judge would have been asked.

use std::sync::Arc;

use serde_json::json;

use crate::ambient::digest::TurnEnding;
use crate::backend::agent_state::test_support;
use crate::backend::blockcontroller::health::TriggerKind;
use crate::backend::blockcontroller::{BLOCK_CONTROLLER_PERSISTENT, STATUS_RUNNING};
use crate::backend::obj::Block;
use crate::backend::storage::filestore::{FileMeta, FileOpts};
use crate::backend::storage::store::Store;
use crate::backend::supervisor::control::{self, Mute, Rank, SetBy};
use crate::backend::supervisor::settings::{self, SupervisorSettings};
use crate::backend::supervisor::policy::{self, Action, TurnFacts};
use crate::backend::supervisor::send_gate;
use crate::backend::supervisor::{runner, SupervisorAction, SupervisorMode, SupervisorState, SupervisorStatus, Verdict, META_MODE, META_STATE};

use super::super::{for_test, Delivery, Supervisor};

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
async fn a_stop_by_another_agent_is_not_said_to_be_yours() {
    let (store, sup, pane) = answered("agent-look-stopped-by-lead");
    turn_ends(&sup, &pane).await;
    crate::backend::user_stop::note_agent_stop(&pane, "builder");
    // The stop is reported again as it takes effect, with no name.
    crate::backend::user_stop::note_user_stop(&pane);
    sup.look_now(&pane, generation(&sup, &pane)).await;
    assert_eq!(state(&store, &pane).reason, "builder stopped it; it waits for its next message.");
}

#[tokio::test]
async fn a_look_that_falls_inside_a_mute_is_taken_when_the_mute_ends() {
    let (store, sup, pane) = answered("agent-look-muted");
    turn_ends(&sup, &pane).await;
    let until_ms = agentmux_common::time::now_ms_u64() + 3_600_000;
    set_meta(&store, &pane, &[(control::META_MUTE, Mute { until_ms, rank: Rank::Person, by: String::new(), reason: String::new() }.to_value())]);
    let armed = generation(&sup, &pane);
    sup.look_now(&pane, armed).await;
    assert_eq!(state(&store, &pane).look_at_ms, until_ms);
    assert!(state(&store, &pane).history.is_empty(), "no judge was asked");

    // Lifted early, it is taken then and not at the old end.
    let person = SetBy { rank: Rank::Person, by: String::new(), at_ms: 1 };
    sup.mute(&pane, 0, &person, "").unwrap();
    assert!(state(&store, &pane).look_at_ms < until_ms);
}

#[tokio::test]
async fn a_look_of_an_agent_wanted_stopped_is_not_taken() {
    let (store, sup, pane) = answered("agent-look-now-wanted-stopped");
    turn_ends(&sup, &pane).await;
    set_meta(&store, &pane, &[("agent:desired", json!("stopped"))]);
    sup.look_now(&pane, generation(&sup, &pane)).await;
    let state = state(&store, &pane);
    assert!(state.history.is_empty(), "no judge was asked");
    assert_eq!((state.status, state.look_at_ms), (SupervisorStatus::Watching, 0));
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
    let mode = SupervisorMode::Steady;
    assert_eq!(sup.state_for(&pane, &block, mode, 1).continuations, 0, "its meta holds no state: the run is over");
}

/// What the window writes when the agent leaves the pane or starts a new session, and then `next` launched into it.
fn hand_over(store: &Store, pane: &str, next: &str) {
    let mut block = store.get::<Block>(pane).unwrap().unwrap();
    block.meta.remove(META_STATE);
    block.meta.insert("agentId".into(), json!(next));
    store.update(&mut block).unwrap();
}

fn has_state(store: &Store, pane: &str) -> bool {
    store.get::<Block>(pane).unwrap().unwrap().meta.contains_key(META_STATE)
}

#[tokio::test]
async fn the_next_agents_first_turn_does_not_save_the_last_ones_run_as_its_own() {
    let (store, sup, pane) = answered("agent-look-next-turn");
    turn_ends(&sup, &pane).await;
    let armed = generation(&sup, &pane);
    hand_over(&store, &pane, "another-agent");
    sup.turn_started(&pane);
    assert!(!has_state(&store, &pane));
    assert!(sup.runs.lock().unwrap().get(&pane).is_none());
    assert!(!sup.is_current(&pane, armed), "the look armed for the one that left is off");
}

#[tokio::test]
async fn a_look_armed_for_one_agent_does_not_run_on_the_next() {
    for next in ["another-agent", "agent-look-handed-over"] {
        let (store, sup, pane) = answered("agent-look-handed-over");
        turn_ends(&sup, &pane).await;
        hand_over(&store, &pane, next);
        sup.look_now(&pane, generation(&sup, &pane)).await;
        assert!(!has_state(&store, &pane), "nothing is judged or written for {next}");
    }
}

#[tokio::test]
async fn a_continuation_being_prepared_is_dropped_when_the_agent_leaves() {
    let (store, sup, pane) = answered("agent-look-left-mid-send");
    for outcome in [send_gate::NO_LONGER_WANTED, "the agent isn't running"] {
        turn_ends(&sup, &pane).await;
        sup.start_delivery_for_test(&pane);
        assert!(sup.delivery_wanted(&pane));
        let read = store.get::<Block>(&pane).unwrap().unwrap();
        let mut run = state(&store, &pane);
        let at = generation(&sup, &pane);
        hand_over(&store, &pane, "agent-look-left-mid-send");
        assert!(!sup.delivery_wanted(&pane), "a new session is not the run it was decided in");
        // And what comes back from the delivery writes nothing of that run.
        let came_to = sup.after_delivery(&pane, at, &mut run, Some(&read), 0, Err(outcome.to_string()));
        assert!(matches!(came_to, Delivery::Dropped), "{outcome}");
        assert!(!has_state(&store, &pane), "{outcome}");
    }
}

/// Conclude a "continue" verdict on the pane, as a judge's answer would.
async fn continue_it(sup: &Arc<Supervisor>, pane: &str) {
    let now_ms = agentmux_common::time::now_ms_u64();
    let facts = TurnFacts {
        trigger: Some(TriggerKind::Agent),
        steps: 2,
        ending: TurnEnding::Statement,
        supervisor_cancelled: false,
        background_running: false,
        reply: "r".to_string(),
        now_ms,
        unavailable: None,
        limits: None,
    };
    let generation = sup.new_generation_for_test(pane);
    let mut state = SupervisorState::new(SupervisorMode::Steady, now_ms);
    let action = Action::Continue { n: 1, reason: "work is left".to_string() };
    sup.conclude(pane, generation, &mut state, action, Some(Verdict::Continue), "", &facts, SupervisorMode::Steady, false, None).await;
}

/// The pane on a Claude sign-in of its own, which a judge call has just found unusable, saying `said`.
async fn judged_on_a_sign_in_that_says(agent: &str, said: &str) -> (Arc<Store>, Arc<Supervisor>, String) {
    let (store, sup, pane) = answered(agent);
    let env = json!({ "CLAUDE_CONFIG_DIR": format!("look-tests-{pane}") });
    set_meta(&store, &pane, &[("cmd", json!("claude")), ("cmd:env", env), ("agent:run_account", json!(format!("acct-{pane}")))]);
    let block = store.get::<Block>(&pane).unwrap().unwrap();
    let target = runner::target_for(&store, &block).await.ok().expect("its own sign-in");
    runner::note_failure(&target, said);
    (store, sup, pane)
}

const DEAD: &str = "Failed to authenticate: OAuth session expired";

#[tokio::test]
async fn nothing_is_sent_to_an_agent_whose_own_sign_in_just_failed() {
    let (store, sup, pane) = judged_on_a_sign_in_that_says("agent-look-dead-sign-in", DEAD).await;
    continue_it(&sup, &pane).await;
    let state = state(&store, &pane);
    assert_eq!(state.status, SupervisorStatus::Paused);
    assert!(state.reason.contains("sign-in did not work"), "{}", state.reason);
}

#[tokio::test]
async fn nothing_is_sent_to_an_agent_whose_account_the_judge_found_at_its_limit() {
    let (store, sup, pane) = judged_on_a_sign_in_that_says("agent-look-shared-limit", "You've hit your limit").await;
    continue_it(&sup, &pane).await;
    let state = state(&store, &pane);
    assert_eq!(state.status, SupervisorStatus::Paused);
    assert!(state.reason.contains("usage limit"), "{}", state.reason);
}

#[tokio::test]
async fn a_refusal_by_the_supervisors_own_caps_says_nothing_about_a_sign_in() {
    let said = "Daily limit reached: this agent has used 1 judge calls today (the cap is 1).";
    let (store, sup, pane) = judged_on_a_sign_in_that_says("agent-look-own-cap", said).await;
    continue_it(&sup, &pane).await;
    let reason = state(&store, &pane).reason;
    assert!(!reason.contains("when the judge used it") && !reason.contains("Sign it in again"), "{reason}");
}

/// A sign-in that is confirmed, or a turn on it that ends without a sign-in error, is tried again at once.
#[tokio::test]
async fn a_failed_sign_in_is_forgotten_when_it_is_shown_to_work() {
    for proof in ["a confirmed sign-in", "a turn that worked"] {
        let (store, sup, pane) = judged_on_a_sign_in_that_says("agent-look-signed-in-again", DEAD).await;
        match proof {
            "a confirmed sign-in" => runner::sign_in_confirmed(&format!("acct-{pane}")),
            _ => sup.turn_finished(&pane),
        }
        continue_it(&sup, &pane).await;
        let reason = state(&store, &pane).reason;
        assert!(!reason.contains("sign-in did not work"), "{proof}: {reason}");
    }
    // A turn that ended refused shows nothing of the kind.
    let (store, sup, pane) = judged_on_a_sign_in_that_says("agent-look-still-out", DEAD).await;
    set_meta(&store, &pane, &[(crate::backend::blockcontroller::core::META_LAST_FAILURE, json!({"code": "auth", "title": "t", "detail": "", "retryable": false}))]);
    sup.turn_finished(&pane);
    set_meta(&store, &pane, &[(crate::backend::blockcontroller::core::META_LAST_FAILURE, serde_json::Value::Null)]);
    continue_it(&sup, &pane).await;
    let reason = state(&store, &pane).reason;
    assert!(reason.contains("sign-in did not work"), "{reason}");
}

#[tokio::test]
async fn nothing_is_sent_to_an_agent_that_is_out_of_quota_by_then() {
    let (store, sup, pane) = answered("agent-look-out-of-quota");
    let resets = agentmux_common::time::now_ms_u64() + 600_000;
    set_meta(
        &store,
        &pane,
        &[(crate::backend::blockcontroller::core::META_LAST_FAILURE, json!({"code": "usage_limit", "title": "Usage limit reached", "detail": "", "retryable": false, "resetsAtMs": resets}))],
    );
    test_support::register_stub(&pane, BLOCK_CONTROLLER_PERSISTENT, STATUS_RUNNING, false);
    continue_it(&sup, &pane).await;
    crate::backend::blockcontroller::delete_controller(&pane);
    let state = state(&store, &pane);
    assert!(state.reason.contains("Out of quota"), "{}", state.reason);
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

/// Conclude `verdict` on the pane with `reason`, as a judge's answer would, with notices on.
async fn judge_says(sup: &Arc<Supervisor>, pane: &str, state: &mut SupervisorState, verdict: Verdict, reason: &str) {
    let facts = TurnFacts {
        trigger: Some(TriggerKind::Agent),
        steps: 2,
        ending: TurnEnding::Statement,
        supervisor_cancelled: false,
        background_running: false,
        reply: "r".to_string(),
        now_ms: agentmux_common::time::now_ms_u64(),
        unavailable: None,
        limits: None,
    };
    let action = policy::decide(state, SupervisorMode::Steady, Some((verdict, reason)), &facts);
    let generation = sup.new_generation_for_test(pane);
    sup.conclude(pane, generation, state, action, Some(verdict), "", &facts, SupervisorMode::Steady, true, None).await;
}

#[tokio::test]
async fn a_question_for_the_person_reaches_the_lead_once_and_stays_through_a_wait() {
    let (_store, sup, pane) = answered("agent-asks");
    let told = || sup.told_leads.lock().unwrap().clone();
    let mut state = SupervisorState::new(SupervisorMode::Steady, agentmux_common::time::now_ms_u64());
    let first = "Waiting for the person to pick which costs to cut";
    let again = "It waits for the person to pick the costs to cut";

    judge_says(&sup, &pane, &mut state, Verdict::NeedsUser, first).await;
    judge_says(&sup, &pane, &mut state, Verdict::NeedsUser, again).await;
    assert_eq!(told(), [(pane.clone(), first.to_string())], "once for one question, however it is worded");

    // A later turn that only waits does not take the question off the pane.
    judge_says(&sup, &pane, &mut state, Verdict::Waiting, "a compile elsewhere").await;
    assert_eq!((state.status, state.reason.as_str()), (SupervisorStatus::Paused, again));

    // Another question is told as its own.
    judge_says(&sup, &pane, &mut state, Verdict::NeedsUser, "A two-factor code is needed to sign in").await;
    assert_eq!(told().len(), 2);

    // Once the person has written, nothing is open.
    state.reset_run();
    judge_says(&sup, &pane, &mut state, Verdict::Waiting, "a compile elsewhere").await;
    assert_eq!(state.status, SupervisorStatus::Waiting);
}
