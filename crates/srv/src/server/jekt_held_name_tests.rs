// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A message addressed to an agent by the route form of its name ("Noa-2" for "Noa #2") is delivered to it, so it
//! waits for it too: signed out, its sign-in being renewed, out of quota or stopped, as a message by its id does.

use std::sync::Arc;

use serde_json::{json, Value};

use super::*;
use crate::backend::agent_state::test_support::register_stub;
use crate::backend::blockcontroller::{delete_controller, BLOCK_CONTROLLER_PERSISTENT, STATUS_RUNNING};
use crate::backend::reactive::types::InjectionRequest;
use crate::backend::storage::agents::test_agent_def;
use crate::identity::resolver::SpawnGateError;
use crate::server::reactive::defined_here;
use crate::server::tests::test_state;

fn fresh_state() -> AppState {
    let mut state = test_state();
    state.reactive_handler = Box::leak(Box::new(crate::backend::reactive::handler::ReactiveHandler::new()));
    // As the app sets it up: a delivery reaches an agent's pane by the route form of its current display name.
    let store = state.mstore.clone();
    state.reactive_handler.set_display_route_resolver(Arc::new(move |name: &str| store.display_route_owner(name).ok().flatten().map(|owner| owner.uid)));
    state
}

/// Defines the agent `name` with the id `slug`. Its UID is `uid-<slug>`.
fn define(state: &AppState, slug: &str, name: &str) -> String {
    let uid = format!("uid-{slug}");
    let mut def = test_agent_def(&uid, name, "claude", "agent", 1, "");
    def.slug = slug.to_string();
    state.mstore.agent_def_insert(&mut def).unwrap();
    uid
}

/// Opens a pane for the agent, registered under its id as a launch does.
fn open_pane(state: &AppState, slug: &str, meta: &[(&str, Value)]) -> String {
    let mut block = crate::backend::obj::Block { oid: uuid::Uuid::new_v4().to_string(), ..Default::default() };
    for (key, value) in meta {
        block.meta.insert((*key).to_string(), value.clone());
    }
    state.mstore.insert(&mut block).unwrap();
    state.reactive_handler.register_agent_full(slug, &block.oid, None, 0, None, Some(&format!("uid-{slug}")), "test").unwrap();
    block.oid
}

async fn send(state: &AppState, to: &str, id: &str) -> Value {
    let req = InjectionRequest {
        target_agent: to.to_string(),
        message: "hi".to_string(),
        source_agent: Some("sender".to_string()),
        request_id: Some(id.to_string()),
        priority: Some("urgent".to_string()),
        delivery_tier: Some("host".to_string()),
        ..Default::default()
    };
    crate::server::reactive::deliver(state, crate::server::ReactiveAuthVia::FullAuthKey, "", req).await
}

fn assert_held(state: &AppState, uid: &str, answer: &Value, reason: &str) {
    assert_eq!(answer["held"], true, "{answer}");
    assert_eq!(answer["held_reason"], reason, "{answer}");
    assert_eq!(state.mstore.jekt_held_for_target(uid, 10).unwrap().len(), 1, "{answer}");
}

/// The names a message may use: a route form that is the agent's id in another case, and one that is only the route
/// form of its name.
const NAMES: [(&str, &str, &str); 2] = [("noa-2", "Noa #2", "Noa-2"), ("tavi-tavi-2", "Tavi #2", "Tavi-2")];

#[tokio::test]
async fn a_message_by_name_to_a_signed_out_agent_or_one_renewing_its_sign_in_is_held() {
    let refusals = [
        (SpawnGateError::MissingCredentials { provider: "claude".into(), linked: false }.turn_error(), "needs_login"),
        (SpawnGateError::SignInRenewing.to_string(), "starting"),
    ];
    for (slug, name, typed) in NAMES {
        for (told, reason) in &refusals {
            let state = fresh_state();
            let uid = define(&state, slug, name);
            let block = open_pane(&state, slug, &[]);
            let refused = told.clone();
            state.reactive_handler.set_message_sender(Arc::new(move |_, _, _, _, _| Err(refused.clone())));
            register_stub(&block, BLOCK_CONTROLLER_PERSISTENT, STATUS_RUNNING, false);

            let answer = send(&state, typed, "req-name").await;
            assert_held(&state, &uid, &answer, reason);
            delete_controller(&block);
        }
    }
}

#[tokio::test]
async fn a_message_by_name_to_an_agent_out_of_quota_is_held() {
    for (slug, name, typed) in NAMES {
        let state = fresh_state();
        let uid = define(&state, slug, name);
        let resets = agentmux_common::time::now_ms_u64() + 3_600_000;
        let failure = json!({ "code": "usage_limit", "title": "Usage limit reached", "detail": "", "retryable": false, "resetsAtMs": resets });
        let block = open_pane(&state, slug, &[(crate::backend::blockcontroller::core::META_LAST_FAILURE, failure)]);
        register_stub(&block, BLOCK_CONTROLLER_PERSISTENT, STATUS_RUNNING, false);

        let answer = send(&state, typed, "req-quota").await;
        assert_held(&state, &uid, &answer, "usage_limit");
        delete_controller(&block);
    }
}

#[tokio::test]
async fn a_message_by_name_to_a_stopped_agent_is_held() {
    for (slug, name, typed) in NAMES {
        let state = fresh_state();
        let uid = define(&state, slug, name);

        let answer = send(&state, typed, "req-stopped").await;
        assert_held(&state, &uid, &answer, "not_running");
    }
}

/// A delivery reaches the pane that answers to a name, so a hold is for that pane's agent, not for one renamed away from
/// the name that still has it as its id.
#[tokio::test]
async fn a_message_is_held_for_the_agent_whose_pane_answers_to_the_name() {
    // Two agents, one for each way of writing the name: a probe is rationed by agent.
    for (typed, id, name) in [("Noa-2", "noa-2", "Noa 2"), ("pia-2", "pia-2", "Pia 2")] {
        let state = fresh_state();
        let renamed = define(&state, id, "Old Name");
        let pane_slug = format!("{id}-2");
        let named = define(&state, &pane_slug, name);
        let resets = agentmux_common::time::now_ms_u64() + 3_600_000;
        let failure = json!({ "code": "usage_limit", "title": "Usage limit reached", "detail": "", "retryable": false, "resetsAtMs": resets });
        let mut block = crate::backend::obj::Block { oid: uuid::Uuid::new_v4().to_string(), ..Default::default() };
        block.meta.insert(crate::backend::blockcontroller::core::META_LAST_FAILURE.to_string(), failure);
        state.mstore.insert(&mut block).unwrap();
        state.reactive_handler.register_agent_full(name, &block.oid, None, 0, Some(&pane_slug), Some(&named), "test").unwrap();
        register_stub(&block.oid, BLOCK_CONTROLLER_PERSISTENT, STATUS_RUNNING, false);

        let answer = send(&state, typed, "req-renamed").await;
        assert_held(&state, &named, &answer, "usage_limit");
        assert!(state.mstore.jekt_held_for_target(&renamed, 10).unwrap().is_empty(), "{answer}");
        let now = agentmux_common::time::now_ms_u64();
        assert!(crate::server::limit_probe::unavailable_while_probing(&state.mstore, &block.oid, now).is_some(), "the agent it is held for is probed");
        delete_controller(&block.oid);
    }
}

/// A name two agents answer to is nobody's: nothing is guessed. An id wins over another agent's name.
#[tokio::test]
async fn a_name_is_never_guessed_between_two_agents() {
    let state = fresh_state();
    define(&state, "twin-a", "Twin #2");
    define(&state, "twin-b", "Twin 2");
    assert_eq!(defined_here(&state.mstore, "Twin-2"), None);
    assert_eq!(defined_here(&state.mstore, "nobody-2"), None);

    let owner = define(&state, "noa-2", "Noa #2");
    define(&state, "other", "Noa 2");
    assert_eq!(defined_here(&state.mstore, "Noa-2").map(|(uid, _)| uid), Some(owner));
}
