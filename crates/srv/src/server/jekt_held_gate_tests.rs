// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The quiet recheck of a held message's spawn gate makes the same decision as the spawn: an unlinked Claude
//! agent that was refused (no account) and then got a model endpoint of its own launches, so what was held
//! for it is released; without the endpoint it stays held.

use super::*;
use crate::backend::storage::agents::test_agent_def;
use crate::server::tests::test_state;

/// A state with an unlinked Claude agent on a pane whose `cmd:env` is `env`, refused by the gate some time ago.
fn refused_agent(env: serde_json::Value) -> (AppState, String) {
    let mut state = test_state();
    state.reactive_handler = Box::leak(Box::new(crate::backend::reactive::handler::ReactiveHandler::new()));
    let slug = format!("gate-{}", &uuid::Uuid::new_v4().to_string()[..8]);
    let uid = format!("uid-{slug}");
    let mut def = test_agent_def(&uid, "Gate Y", "claude", "agent", 1, "");
    def.slug = slug.clone();
    state.mstore.agent_def_insert(&mut def).unwrap();
    let mut block = Block { oid: uuid::Uuid::new_v4().to_string(), ..Default::default() };
    block.meta.insert("view".to_string(), serde_json::json!("agent"));
    block.meta.insert("agentId".to_string(), serde_json::json!(uid));
    block.meta.insert("cmd:env".to_string(), env);
    state.mstore.insert(&mut block).unwrap();
    state
        .mstore
        .instance_create(&crate::backend::storage::agents::test_agent_instance(&format!("inst-{slug}"), &uid, &block.oid, 1000))
        .unwrap();
    state.reactive_handler.register_agent_full(&slug, &block.oid, None, 0, None, Some(&uid), "test").unwrap();
    // Refused, and the last check is older than the recheck interval, so the next replay runs the gate.
    let long_ago = std::time::Instant::now() - GATE_RECHECK_EVERY - Duration::from_secs(1);
    needs_login().lock().unwrap().insert(uid.clone(), long_ago);
    (state, uid)
}

#[tokio::test]
async fn an_unlinked_claude_agent_with_its_own_endpoint_is_released() {
    let (state, uid) = refused_agent(serde_json::json!({ "ANTHROPIC_BASE_URL": "http://127.0.0.1:9/v1", "ANTHROPIC_AUTH_TOKEN": "none" }));
    assert!(!still_needs_login(&state, &uid).await, "the spawn would pass, so the held message goes");
    assert!(!needs_login().lock().unwrap().contains_key(&uid), "and the target is no longer marked");
}

#[tokio::test]
async fn an_unlinked_claude_agent_without_an_endpoint_stays_held() {
    let (state, uid) = refused_agent(serde_json::json!({}));
    assert!(still_needs_login(&state, &uid).await, "no account and no endpoint: still refused");
    assert!(needs_login().lock().unwrap().contains_key(&uid), "and marked again for the next minute");
}

#[tokio::test]
async fn anthropics_own_address_is_not_an_endpoint_of_its_own() {
    let (state, uid) = refused_agent(serde_json::json!({ "ANTHROPIC_BASE_URL": "https://api.anthropic.com" }));
    assert!(still_needs_login(&state, &uid).await, "the person's account is still needed on Anthropic's address");
}

/// A message refused for the agent's model route waits: the person can pick another model, and a saved route that could
/// not be read may read the next time. The sender was told it is held, so it is not dropped.
#[tokio::test]
async fn a_message_refused_for_the_model_route_stays_held() {
    use crate::identity::resolver::SpawnGateError;
    let refusals = [SpawnGateError::ModelRouteUnreadable, SpawnGateError::ModelRouteUnusable { route: "openrouter".into(), model: "gone/model".into() }];
    for refusal in refusals {
        let (state, uid) = refused_agent(serde_json::json!({}));
        needs_login().lock().unwrap().remove(&uid);
        let told = refusal.turn_error();
        state.reactive_handler.set_message_sender(std::sync::Arc::new(move |_, _, _, _origin, _expires_at_ms| Err(told.clone())));
        let id = format!("req-route-{uid}");
        let req = crate::backend::reactive::types::InjectionRequest {
            target_agent: uid.clone(),
            message: "hi".to_string(),
            source_agent: Some("sender".to_string()),
            request_id: Some(id.clone()),
            ..Default::default()
        };
        let mut row = crate::server::jekt_hold::held_row(&req, id.clone(), agentmux_common::time::now_ms());
        row.target_uid = uid.clone();
        state.mstore.jekt_held_insert(&row).unwrap();

        assert_eq!(replay_one(&state, row).await, ReplayOutcome::Deferred, "{refusal:?}");
        let rows = state.mstore.jekt_held_for_target(&uid, 10).unwrap();
        assert_eq!((rows.len(), rows.first().map(|r| r.attempts)), (1, Some(0)), "kept, with no attempt counted: {refusal:?}");
        assert!(needs_login().lock().unwrap().contains_key(&uid), "and not tried again until the gate passes: {refusal:?}");
    }
}

/// A new message the model route refuses is held like one already held, so picking a usable model releases it. The sender is
/// told that, not that the agent is signed out.
#[tokio::test]
async fn a_new_message_refused_for_the_model_route_is_held() {
    use crate::identity::resolver::SpawnGateError;
    let (state, uid) = refused_agent(serde_json::json!({}));
    needs_login().lock().unwrap().remove(&uid);
    let told = SpawnGateError::ModelRouteUnreadable.turn_error();
    let id = format!("req-first-{uid}");
    let mut req = crate::backend::reactive::types::InjectionRequest {
        target_agent: uid.trim_start_matches("uid-").to_string(),
        message: "hi".to_string(),
        source_agent: Some("sender".to_string()),
        delivery_tier: Some("host".to_string()),
        request_id: Some(id.clone()),
        ..Default::default()
    };
    let resp: crate::backend::reactive::types::InjectionResponse = serde_json::from_value(serde_json::json!({ "success": false, "request_id": id, "error": told, "timestamp": 0 })).unwrap();
    let mut replay = crate::server::reactive::replay::reserve(&mut req, 0);

    let answer = crate::server::jekt_hold::hold_for_refusal_here(&state, crate::server::ReactiveAuthVia::FullAuthKey, &req, &resp, &mut replay).await.expect("held, not failed");

    assert_eq!(state.mstore.jekt_held_for_target(&uid, 10).unwrap().len(), 1, "{answer}");
    let said = answer["error"].as_str().unwrap_or_default();
    assert!(said.contains("model route") && !said.contains("signed in"), "{said}");
    assert!(needs_login().lock().unwrap().contains_key(&uid), "and not tried again until the gate passes");
}
