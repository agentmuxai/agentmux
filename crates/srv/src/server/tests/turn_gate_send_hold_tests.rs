// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A marked agent's send through the signed send route (`POST /agentmux/reactive/inject`), end to end: the gate asks where the message is
//! accepted, with the sender the agent's own token names.

use super::*;
use crate::server::tests::test_state;

fn lock() -> std::sync::MutexGuard<'static, ()> {
    crate::test_support::ISOLATED_AUTH_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

fn state_in(mode: &str, uid: &str, block: &str) -> AppState {
    let state = test_state();
    state.reactive_handler.register_agent_full(&format!("Sender {uid}"), block, None, 0, None, Some(uid), "test").unwrap();
    let mut settings = state.config_watcher.get_settings();
    settings.extra.insert(turn_gate::SETTING.to_string(), serde_json::Value::String(mode.to_string()));
    state.config_watcher.update_settings(settings);
    state
}

fn send_to(target: &str, msgid: &str) -> InjectionRequest {
    InjectionRequest {
        source_agent: Some("sender".to_string()),
        target_agent: target.to_string(),
        request_id: Some(msgid.to_string()),
        message: "please do a thing".to_string(),
        ..Default::default()
    }
}

async fn send(state: &AppState, uid: &str, target: &str, msgid: &str) -> serde_json::Value {
    crate::server::reactive::deliver(state, crate::server::ReactiveAuthVia::FullAuthKey, uid, send_to(target, msgid)).await
}

fn held(out: &serde_json::Value) -> bool {
    out["needs_person"] == true && out["success"] == false && out["error"].as_str().unwrap_or("").starts_with("needs_person")
}

#[tokio::test]
async fn in_enforce_a_marked_agents_first_contact_send_is_held_and_waits_for_the_person() {
    let _guard = lock();
    let home = tempfile::TempDir::new().unwrap();
    std::env::set_var("AGENTMUX_HOME_OVERRIDE", home.path());
    let state = state_in("enforce", "send-hold-uid-1", "send-hold-block-1");
    turn_gate::mark("send-hold-block-1", "an-asker", "network-claimed", "m-1", 1);
    let out = send(&state, "send-hold-uid-1", "a-stranger-1", "send-hold-msg-1").await;
    assert!(held(&out), "{out}");
    let view = turn_gate_panel::view("send-hold-block-1");
    assert_eq!(view.calls.len(), 1, "the person is asked");
    assert_eq!(view.calls[0].row, turn_gate_send::ROW_FIRST_CONTACT);
    assert!(view.calls[0].summary.contains("a-stranger-1") && !view.calls[0].summary.contains("please do a thing"), "{:?}", view.calls[0]);
    // The person's Allow lets that very send through once; the gate no longer holds it.
    let id = view.calls[0].id.clone();
    assert_eq!(turn_gate_panel::answer("send-hold-block-1", turn_gate_panel::Answer::Allow, &id, agentmux_common::time::now_ms_u64()), "answered");
    let again = send(&state, "send-hold-uid-1", "a-stranger-1", "send-hold-msg-2").await;
    assert!(!held(&again), "{again}");
    let third = send(&state, "send-hold-uid-1", "a-stranger-1", "send-hold-msg-3").await;
    assert!(held(&third), "once: {third}");
    std::env::remove_var("AGENTMUX_HOME_OVERRIDE");
}

#[tokio::test]
async fn in_shadow_the_same_send_goes_and_is_counted() {
    let _guard = lock();
    let home = tempfile::TempDir::new().unwrap();
    std::env::set_var("AGENTMUX_HOME_OVERRIDE", home.path());
    let state = state_in("shadow", "send-hold-uid-2", "send-hold-block-2");
    turn_gate::mark("send-hold-block-2", "shadow-asker", "network-claimed", "m-2", 1);
    let before = turn_gate::refusals_counted(turn_gate_send::ROW_FIRST_CONTACT, "shadow-asker");
    let out = send(&state, "send-hold-uid-2", "a-stranger-2", "send-hold-msg-4").await;
    assert!(!held(&out), "{out}");
    assert_eq!(turn_gate::refusals_counted(turn_gate_send::ROW_FIRST_CONTACT, "shadow-asker"), before + 1, "it is counted as one that would be held");
    assert!(turn_gate_panel::view("send-hold-block-2").calls.is_empty(), "nothing is put before the person in shadow");
    std::env::remove_var("AGENTMUX_HOME_OVERRIDE");
}

#[tokio::test]
async fn a_marked_agent_may_still_reach_the_front_door_and_answer_whoever_messaged_it() {
    let _guard = lock();
    let home = tempfile::TempDir::new().unwrap();
    std::env::set_var("AGENTMUX_HOME_OVERRIDE", home.path());
    let state = state_in("enforce", "send-hold-uid-3", "send-hold-block-3");
    turn_gate::mark("send-hold-block-3", "the-asker", "network-claimed", "m-3", 1);
    let out = send(&state, "send-hold-uid-3", "agenty", "send-hold-msg-5").await;
    assert!(!held(&out), "{out}");
    assert!(held(&send(&state, "send-hold-uid-3", "the-asker", "send-hold-msg-6").await), "the name an unproven message claimed is not one to answer");
    turn_gate_send::note_heard("send-hold-block-3", "Colleague");
    assert!(!held(&send(&state, "send-hold-uid-3", "colleague", "send-hold-msg-7").await), "an agent that messaged it since");
    assert!(held(&send(&state, "send-hold-uid-3", "someone-it-never-met", "send-hold-msg-8").await));
    std::env::remove_var("AGENTMUX_HOME_OVERRIDE");
}

#[tokio::test]
async fn an_agent_that_is_not_marked_is_never_held() {
    let _guard = lock();
    let home = tempfile::TempDir::new().unwrap();
    std::env::set_var("AGENTMUX_HOME_OVERRIDE", home.path());
    let state = state_in("enforce", "send-hold-uid-4", "send-hold-block-4");
    assert!(!held(&send(&state, "send-hold-uid-4", "a-stranger-4", "send-hold-msg-9").await));
    std::env::remove_var("AGENTMUX_HOME_OVERRIDE");
}

#[tokio::test]
async fn a_send_carrying_files_and_a_run_of_strangers_are_held_in_enforce() {
    let state = state_in("enforce", "send-hold-uid-5", "send-hold-block-5");
    turn_gate::mark("send-hold-block-5", "the-asker", "network-claimed", "m-5", 1);
    let file = agentmux_common::jekt_files::JektFile { sha256: "0".repeat(64), name: "notes.txt".to_string(), size: 3 };
    let with_files = InjectionRequest { files: Some(vec![file]), ..send_to("agenty", "send-hold-msg-10") };
    let out = hold_send_in(GateMode::Enforce, &state, "send-hold-uid-5", &with_files).expect("a send with files is held, even to the front door");
    assert!(held(&out), "{out}");
    assert_eq!(turn_gate_panel::view("send-hold-block-5").calls[0].row, turn_gate_send::ROW_FILES);
    let mut last = String::new();
    for n in 0..5 {
        hold_send_in(GateMode::Enforce, &state, "send-hold-uid-5", &send_to(&format!("stranger-{n}"), &format!("send-hold-msg-1{n}")));
        last = turn_gate_panel::view("send-hold-block-5").calls.last().map(|c| c.row.clone()).unwrap_or_default();
    }
    assert_eq!(last, turn_gate_send::ROW_BROADCAST, "the fifth stranger in a minute reads as a broadcast");
}

#[tokio::test]
async fn a_message_that_does_not_come_from_an_agent_here_is_not_decided() {
    let state = state_in("enforce", "send-hold-uid-6", "send-hold-block-6");
    turn_gate::mark("send-hold-block-6", "the-asker", "network-claimed", "m-6", 1);
    let req = send_to("a-stranger-6", "send-hold-msg-20");
    assert!(hold_send_in(GateMode::Enforce, &state, "", &req).is_none(), "no token, no agent");
    assert!(hold_send_in(GateMode::Enforce, &state, "send-hold-unknown-uid", &req).is_none(), "a token that is no agent here");
    assert!(hold_send_in(GateMode::Off, &state, "send-hold-uid-6", &req).is_none(), "the gate is off");
    let hopped = InjectionRequest { forward_hops: 1, ..req };
    assert!(hold_send_in(GateMode::Enforce, &state, "send-hold-uid-6", &hopped).is_none(), "a copy another instance forwarded");
}

/// The same lookup wherever a pane may answer to the name.
#[tokio::test]
async fn a_name_a_pane_answers_to_is_that_panes_agent() {
    use crate::registry::{AgentSeat, DefinitionStore};
    let state = test_state();
    let defs = tempfile::tempdir().unwrap();
    state.mstore.set_def_registry(std::sync::Arc::new(DefinitionStore::open(defs.path().join("definitions")).unwrap()));
    for (id, name) in [("seat-sender", "Seat Sender"), ("seat-noa-2", "Old Seat"), ("seat-noa-2-2", "Seat Noa 2")] {
        let mut def = crate::backend::storage::agents::test_agent_def(id, name, "claude", "host", 1, "");
        state.mstore.agent_def_insert(&mut def).unwrap();
    }
    let seat = |lead: &str| AgentSeat { role: "worker".to_string(), lead: Some(lead.to_string()), ..Default::default() };
    state.mstore.agent_seat_set("seat-sender", Some(&seat("seat-noa-2"))).unwrap();
    assert!(is_lead_of(&state, "seat-sender", "Seat-Noa-2"), "no pane answers: the agent the name means");

    state.reactive_handler.register_agent_full("Seat Noa 2", "seat-noa-block", None, 0, Some("seat-noa-2-2"), Some("seat-noa-2-2"), "test").unwrap();
    assert!(!is_lead_of(&state, "seat-sender", "Seat-Noa-2"));
    assert!(!is_lead_of(&state, "seat-sender", "seat-noa-2"));
    state.mstore.agent_seat_set("seat-sender", Some(&seat("seat-noa-2-2"))).unwrap();
    assert!(is_lead_of(&state, "seat-sender", "Seat-Noa-2"));
}
