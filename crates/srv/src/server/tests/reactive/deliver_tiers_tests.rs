// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// `deliver`'s forwarding tiers, end to end: the target is not on this instance, so the
// answer comes from the same-host registry, the shared registry, or nowhere.

use super::forward_inject_tests::stub_peer;
use super::*;
use crate::server::tests::test_state;

const TAKEN: &str = r#"{"success":true,"request_id":"from-the-peer"}"#;
const REFUSED: &str = r#"{"success":false,"error":"agent not found"}"#;

fn lock() -> std::sync::MutexGuard<'static, ()> {
    crate::test_support::ISOLATED_AUTH_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

fn request(target: &str) -> InjectionRequest {
    InjectionRequest {
        target_agent: target.to_string(),
        message: "hello".to_string(),
        source_agent: None,
        request_id: Some("deliver-tiers".to_string()),
        ..Default::default()
    }
}

fn unknown_agent() -> String {
    format!("nobody-{}", &uuid::Uuid::new_v4().to_string()[..8])
}

async fn deliver_to(target: &str, hops: u8) -> serde_json::Value {
    let mut req = request(target);
    req.forward_hops = hops;
    deliver(&test_state(), crate::server::ReactiveAuthVia::FullAuthKey, "", req).await
}

#[tokio::test]
async fn an_agent_nobody_knows_gets_the_local_error() {
    let _guard = lock();
    let home = tempfile::TempDir::new().unwrap();
    std::env::set_var("AGENTMUX_HOME_OVERRIDE", home.path());
    let out = deliver_to(&unknown_agent(), 0).await;
    std::env::remove_var("AGENTMUX_HOME_OVERRIDE");
    assert_eq!(out["success"], false, "{out}");
    assert!(out["error"].as_str().unwrap().starts_with("agent not found"), "{out}");
}

#[tokio::test]
async fn a_same_host_sidecar_that_runs_the_agent_takes_it() {
    let _guard = lock();
    let home = tempfile::TempDir::new().unwrap();
    std::env::set_var("AGENTMUX_HOME_OVERRIDE", home.path());
    let (url, _peer) = stub_peer(StatusCode::OK, TAKEN).await;
    let target = unknown_agent();
    agent_registry::write(home.path(), &target, &url, "block-sidecar");
    let out = deliver_to(&target, 0).await;
    std::env::remove_var("AGENTMUX_HOME_OVERRIDE");
    assert_eq!(out["success"], true, "{out}");
    assert_eq!(out["request_id"], "from-the-peer", "{out}");
}

#[tokio::test]
async fn another_channels_shared_entry_takes_it_when_there_is_no_sidecar_entry() {
    let _guard = lock();
    let home = tempfile::TempDir::new().unwrap();
    std::env::set_var("AGENTMUX_HOME_OVERRIDE", home.path());
    let (url, _peer) = stub_peer(StatusCode::OK, TAKEN).await;
    let target = unknown_agent();
    let shared = home.path().join("shared").join("agents").join("reactive");
    agent_registry::write_shared(&shared, &target, &url, "block-shared", "dev-a");
    let out = deliver_to(&target, 0).await;
    std::env::remove_var("AGENTMUX_HOME_OVERRIDE");
    assert_eq!(out["success"], true, "{out}");
    assert_eq!(out["request_id"], "from-the-peer", "{out}");
}

#[tokio::test]
async fn a_peer_that_refuses_a_live_entry_leaves_it_and_the_local_error_stands() {
    let _guard = lock();
    let home = tempfile::TempDir::new().unwrap();
    std::env::set_var("AGENTMUX_HOME_OVERRIDE", home.path());
    let (url, _peer) = stub_peer(StatusCode::OK, REFUSED).await;
    let target = unknown_agent();
    // Written by this process, so the entry is fresh and its process alive: not evicted.
    agent_registry::write(home.path(), &target, &url, "block-refusing");
    let out = deliver_to(&target, 0).await;
    let kept = agent_registry::lookup(home.path(), &target).is_some();
    std::env::remove_var("AGENTMUX_HOME_OVERRIDE");
    assert_eq!(out["success"], false, "{out}");
    assert!(out["error"].as_str().unwrap().starts_with("agent not found"), "{out}");
    assert!(kept, "a fresh entry whose process is alive is not evicted");
}

#[tokio::test]
async fn a_request_at_the_hop_limit_is_not_forwarded() {
    let _guard = lock();
    let home = tempfile::TempDir::new().unwrap();
    std::env::set_var("AGENTMUX_HOME_OVERRIDE", home.path());
    let (url, _peer) = stub_peer(StatusCode::OK, TAKEN).await;
    let target = unknown_agent();
    agent_registry::write(home.path(), &target, &url, "block-far");
    let out = deliver_to(&target, MAX_FORWARD_HOPS).await;
    std::env::remove_var("AGENTMUX_HOME_OVERRIDE");
    assert_eq!(out["success"], false, "a peer that would have taken it was not asked: {out}");
    assert!(out["error"].as_str().unwrap().starts_with("agent not found"), "{out}");
}

fn person(relation: crate::backend::message_origin::OriginRelation) -> crate::backend::reactive::types::LanPerson {
    crate::backend::reactive::types::LanPerson { id: "acct:0123456789abcdef".into(), name: "Someone".into(), handle: "someone".into(), relation, paired: true }
}

/// What the gate finds before it marks a message as that person's: their pairing, with `target` shared over it. The returned
/// folder holds the store and must outlive the test.
fn pair_and_share(state: &crate::server::AppState, target: &str) -> tempfile::TempDir {
    use crate::backend::storage::wan_identity::pairings::{Made, Pairing, Relation};
    let (dir, wan) = crate::backend::storage::wan_identity::attach_temp_wan_identity(&state.mstore);
    let theirs = person(crate::backend::message_origin::OriginRelation::Other);
    wan.lan_pairing_put(&Pairing {
        install_id: "their-install".into(),
        public_key: String::new(),
        host_hint: String::new(),
        person_id: theirs.id.clone(),
        person_name: theirs.name,
        nickname: String::new(),
        relation: Relation::Other,
        made: Made::Code,
        paired_at: 0,
        last_seen_at: 0,
        seal: String::new(),
    })
    .unwrap();
    wan.lan_shares_set(&theirs.id, "agent", &[target.to_string()], 0).unwrap();
    dir
}

/// A forwarded copy would arrive without the fact of whose message it is (`PERSON`, the cap on its tier), so a message from another
/// person's computer is answered here and never passed on to another channel or machine.
#[tokio::test]
async fn another_persons_message_is_not_passed_on_and_is_told_the_agent_is_not_running_here() {
    use crate::backend::message_origin::OriginRelation::{Other, Own};
    let _guard = lock();
    let home = tempfile::TempDir::new().unwrap();
    std::env::set_var("AGENTMUX_HOME_OVERRIDE", home.path());
    let (url, _peer) = stub_peer(StatusCode::OK, TAKEN).await;
    let target = unknown_agent();
    agent_registry::write(home.path(), &target, &url, "block-person");
    let mut theirs = request(&target);
    theirs.lan_person = Some(person(Other));
    let state = test_state();
    let _wan = pair_and_share(&state, &target);
    let out = deliver(&state, crate::server::ReactiveAuthVia::FullAuthKey, "", theirs).await;
    assert_eq!(out["success"], false, "a peer that would have taken it was not asked: {out}");
    assert!(out["error"].as_str().unwrap().contains("not running here"), "{out}");
    assert_eq!(out["refused_reason"], "not_running_here", "{out}");
    // The person's own other machine is still passed on, as before.
    let mut own = request(&target);
    own.lan_person = Some(person(Own));
    let out = deliver(&test_state(), crate::server::ReactiveAuthVia::FullAuthKey, "", own).await;
    std::env::remove_var("AGENTMUX_HOME_OVERRIDE");
    assert_eq!(out["success"], true, "{out}");
}

/// The forwarding tiers alone, for a message with `terms`: `deliver` attests a sensitive action first, which needs a real sender.
async fn forwarded(target: &str, terms: agentmux_common::message_terms::MessageTerms) -> serde_json::Value {
    let state = test_state();
    let mut req = request(target);
    req.terms = Some(Box::new(terms));
    let none_here = crate::backend::reactive::types::InjectionResponse { success: false, request_id: "deliver-tiers".into(), block_id: None, error: Some(format!("agent not found: {target}")), timestamp: 0, effective_tier: None, requires_stop: None, channel_verified: None, deferred: None };
    let mut replay = replay::reserve(&mut req, 0);
    let answer = forward_tiers::Tiers::new(&state, crate::server::ReactiveAuthVia::FullAuthKey, "", &req, &none_here).run(&mut replay).await;
    answer.unwrap_or_default()
}

#[tokio::test]
async fn a_sensitive_action_is_never_sent_on_as_words_to_another_agentmux_here() {
    let _guard = lock();
    let home = tempfile::TempDir::new().unwrap();
    std::env::set_var("AGENTMUX_HOME_OVERRIDE", home.path());
    // Both stubs would take it, so a refusal means nothing was posted.
    let (url, _peer) = stub_peer(StatusCode::OK, TAKEN).await;
    let (sidecar, channel) = (unknown_agent(), unknown_agent());
    agent_registry::write(home.path(), &sidecar, &url, "block-sidecar");
    agent_registry::write_shared(&home.path().join("shared").join("agents").join("reactive"), &channel, &url, "block-shared", "dev-a");
    let asks = || agentmux_common::message_terms::MessageTerms { action: Some("deploy".into()), ..Default::default() };
    let answers = [forwarded(&sidecar, asks()).await, forwarded(&channel, asks()).await];
    std::env::remove_var("AGENTMUX_HOME_OVERRIDE");
    for out in answers {
        assert_eq!((out["success"].as_bool(), out["refused"].as_bool()), (Some(false), Some(true)), "{out}");
        assert!(out["error"].as_str().unwrap().contains("another AgentMux on this computer"), "{out}");
    }
}

#[tokio::test]
async fn a_quote_that_cannot_go_on_to_another_agentmux_here_is_said_to_the_sender() {
    let _guard = lock();
    let home = tempfile::TempDir::new().unwrap();
    std::env::set_var("AGENTMUX_HOME_OVERRIDE", home.path());
    let (url, _peer) = stub_peer(StatusCode::OK, TAKEN).await;
    let (sidecar, channel) = (unknown_agent(), unknown_agent());
    agent_registry::write(home.path(), &sidecar, &url, "block-sidecar");
    agent_registry::write_shared(&home.path().join("shared").join("agents").join("reactive"), &channel, &url, "block-shared", "dev-a");
    let quoting = || agentmux_common::message_terms::MessageTerms { quote_of: Some("1800000000".into()), ..Default::default() };
    let answers = [forwarded(&sidecar, quoting()).await, forwarded(&channel, quoting()).await];
    std::env::remove_var("AGENTMUX_HOME_OVERRIDE");
    for out in answers {
        assert_eq!((out["success"].as_bool(), out["quote_left_off"].as_bool()), (Some(true), Some(true)), "{out}");
    }
}

#[tokio::test]
async fn a_machine_that_was_sent_it_and_said_nothing_is_not_answered_with_nothing_was_sent() {
    let _guard = lock();
    let home = tempfile::TempDir::new().unwrap();
    std::env::set_var("AGENTMUX_HOME_OVERRIDE", home.path());
    let (url, _peer) = stub_peer(StatusCode::OK, TAKEN).await;
    let sidecar = unknown_agent();
    agent_registry::write(home.path(), &sidecar, &url, "block-sidecar");
    let state = test_state();
    let mut req = request(&sidecar);
    req.terms = Some(Box::new(agentmux_common::message_terms::MessageTerms { action: Some("deploy".into()), ..Default::default() }));
    let none_here = crate::backend::reactive::types::InjectionResponse { success: false, request_id: "deliver-tiers".into(), block_id: None, error: Some(format!("agent not found: {sidecar}")), timestamp: 0, effective_tier: None, requires_stop: None, channel_verified: None, deferred: None };
    let mut replay = replay::reserve(&mut req, 0);
    let tiers = forward_tiers::Tiers::new(&state, crate::server::ReactiveAuthVia::FullAuthKey, "", &req, &none_here).after_a_silent_peer();
    let answer = tiers.run(&mut replay).await.unwrap_or_default();
    std::env::remove_var("AGENTMUX_HOME_OVERRIDE");
    assert!(!answer["error"].as_str().unwrap_or("").contains("nothing was sent"), "{answer}");
}

#[tokio::test]
async fn a_machine_whose_answer_does_not_say_if_it_took_it_is_not_answered_with_nothing_was_sent() {
    let _guard = lock();
    let home = tempfile::TempDir::new().unwrap();
    std::env::set_var("AGENTMUX_HOME_OVERRIDE", home.path());
    let (url, _peer) = stub_peer(StatusCode::OK, TAKEN).await;
    let sidecar = unknown_agent();
    agent_registry::write(home.path(), &sidecar, &url, "block-sidecar");
    let state = test_state();
    let mut req = request(&sidecar);
    req.terms = Some(Box::new(agentmux_common::message_terms::MessageTerms { action: Some("deploy".into()), ..Default::default() }));
    let none_here = crate::backend::reactive::types::InjectionResponse { success: false, request_id: "deliver-tiers".into(), block_id: None, error: Some(format!("agent not found: {sidecar}")), timestamp: 0, effective_tier: None, requires_stop: None, channel_verified: None, deferred: None };
    let mut replay = replay::reserve(&mut req, 0);
    let mut tiers = forward_tiers::Tiers::new(&state, crate::server::ReactiveAuthVia::FullAuthKey, "", &req, &none_here);
    // A machine on the network was sent it and answered with an error status, or a body that could not be read.
    tiers.lan_answered(&req, &ForwardOutcome::Inconclusive);
    let answer = tiers.run(&mut replay).await.unwrap_or_default();
    std::env::remove_var("AGENTMUX_HOME_OVERRIDE");
    assert!(!answer["error"].as_str().unwrap_or("").contains("nothing was sent"), "{answer}");
}
