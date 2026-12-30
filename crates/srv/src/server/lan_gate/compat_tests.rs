// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A peer on the release before pairing (0.60.63: it announces an install id and signs every request with an envelope, and cannot pair) and one on
//! the release with pairing still talk both ways on every route the gate covers (`SPEC_LAN_PEOPLE_AND_PAIRING_CODE_GATE` sections 5.1 and 10). A release
//! must not cut one side off from the other.

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use tower::ServiceExt;

use super::classify::{classify, forget_directory_for_test, seed_directory_for_test, Dir};
use super::{forward_refusal, may_send};
use crate::backend::lan::envelope;
use crate::backend::lan::gate::{PeerState, Surface};
use crate::backend::reactive::types::InjectionRequest;
use crate::backend::storage::wan_identity::WanIdentityStore;
use crate::server::tests::test_state;
use crate::server::AppState;

fn now() -> i64 {
    agentmux_common::time::now_secs()
}

fn machine() -> (AppState, tempfile::TempDir, Arc<WanIdentityStore>, String) {
    let state = test_state();
    let dir = tempfile::tempdir().unwrap();
    let wan = Arc::new(WanIdentityStore::open(&dir.path().join("wan.db")).unwrap());
    let me = wan.instance_ensure("host-a").unwrap().instance_id;
    state.mstore.set_wan_identity(wan.clone());
    (state, dir, wan, me)
}

fn previous_release(n: u8) -> ([u8; 32], String) {
    // A key of these tests' own: what the directory said of an install is shared by every test, and `tests.rs` uses `[n; 32]`.
    let mut seed = [n; 32];
    seed[0] = 0xC0;
    let public = ed25519_dalek::SigningKey::from_bytes(&seed).verifying_key().to_bytes();
    (seed, agentmux_common::jekt_sign::wan_instance_id(&public))
}

fn announced(address: &str, install_id: &str) -> crate::backend::lan::discovery::LanInstance {
    serde_json::from_value(serde_json::json!({
        "instance_id": "v0", "hostname": "host-a", "version": "0.60.63", "address": address, "port": 29700, "auth_key": "k",
        "agents": [], "first_seen": 0, "last_seen": 0, "other_ttl_secs": 4500, "install_id": install_id
    }))
    .unwrap()
}

/// What the previous release sends: the LAN key and an envelope signed with its install key, for this method, path, body and receiver.
async fn from_previous_release(app: &axum::Router, state: &AppState, seed: &[u8; 32], me: &str, method: &str, path: &str, body: &[u8]) -> (StatusCode, serde_json::Value) {
    let mut b = Request::builder().method(method).uri(path).header("X-AuthKey", state.lan_key.clone()).header("Content-Type", "application/json");
    for (k, v) in envelope::sign(seed, method, path, body, me, now()) {
        b = b.header(k, v);
    }
    let resp = app.clone().oneshot(b.body(Body::from(body.to_vec())).unwrap()).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or_default())
}

/// A refusal of the gate, in each of its shapes: a 403; a 200 that says `not_paired` (a jekt's answer); or (for a remote operation, which a
/// sender from before the gate reads only on a 2xx) a 200 that carries a refused result.
fn refused_by_the_gate(status: StatusCode, answer: &serde_json::Value) -> bool {
    ((status == StatusCode::FORBIDDEN || status == StatusCode::OK) && answer["reason"] == "not_paired")
        || (status == StatusCode::OK && answer["status"] == "refused" && answer["refused_reason"] == "not_paired")
}

/// Every route the gate covers, each with a request the route can read: a jekt that is one, so that it gets as far as the jekt gate.
fn routes() -> [(&'static str, &'static str, Vec<u8>); 6] {
    let jekt = serde_json::json!({ "target_agent": "agent-b", "message": "hi", "delivery_tier": "lan" }).to_string().into_bytes();
    // A message with files starts with its length, then the jekt.
    let with_files = [&(jekt.len() as u32).to_be_bytes()[..], &jekt[..]].concat();
    [
        ("POST", "/agentmux/remote/op", b"{}".to_vec()),
        ("GET", "/agentmux/reactive/agent", Vec::new()),
        ("GET", "/agentmux/reactive/agent-names", Vec::new()),
        ("GET", "/agentmux/agent/holding?agent=x", Vec::new()),
        ("POST", "/agentmux/reactive/inject", jekt),
        ("POST", "/agentmux/reactive/inject-files", with_files),
    ]
}

/// Sends every route as `seed` and checks that the gate let each one through to its handler.
async fn answered_on_every_route(app: &axum::Router, state: &AppState, seed: &[u8; 32], me: &str) {
    for (method, path, body) in routes() {
        let (status, answer) = from_previous_release(app, state, seed, me, method, path, &body).await;
        assert!(!refused_by_the_gate(status, &answer), "{path}: the gate refused it: {status} {answer}");
        if path.starts_with("/agentmux/reactive/inject") {
            assert_eq!(status, StatusCode::OK, "{path}: the jekt was not read: {answer}");
        }
        if path == "/agentmux/reactive/inject-files" {
            // Said after both jekt gates: the request names no files.
            assert!(answer["error"].as_str().unwrap_or_default().contains("names no files"), "{path}: {answer}");
        }
    }
}

#[tokio::test]
async fn a_peer_on_the_previous_release_signed_in_to_my_account_is_answered_on_every_route() {
    let (state, _d, _wan, me) = machine();
    let app = crate::server::build_router(state.clone());
    let (seed, id) = previous_release(90);
    seed_directory_for_test(&id, Dir::Live);
    assert_eq!(classify(&state, &id).await.state, PeerState::Account);
    answered_on_every_route(&app, &state, &seed, &me).await;
    forget_directory_for_test(&id);
}

#[tokio::test]
async fn a_peer_on_the_previous_release_pinned_before_pairing_is_answered_on_every_route_inside_the_grace() {
    let (state, _d, wan, me) = machine();
    let app = crate::server::build_router(state.clone());
    let (seed, id) = previous_release(91);
    wan.agent_instance_pin_get_or_set("agent-a", "stable", &id, "host-b", now()).unwrap();
    assert_eq!(classify(&state, &id).await.state, PeerState::Legacy);
    answered_on_every_route(&app, &state, &seed, &me).await;
}

/// The other side of the two above: the same requests from an install nobody trusts are refused, so an answer there means the gate let it in.
#[tokio::test]
async fn the_same_requests_from_an_install_nobody_trusts_are_refused_on_every_route() {
    let (state, _d, _wan, me) = machine();
    let app = crate::server::build_router(state.clone());
    let (seed, id) = previous_release(94);
    seed_directory_for_test(&id, Dir::NotLive);
    for (method, path, body) in routes() {
        let (status, answer) = from_previous_release(&app, &state, &seed, &me, method, path, &body).await;
        assert!(refused_by_the_gate(status, &answer), "{path}: a stranger got in: {status} {answer}");
    }
    forget_directory_for_test(&id);
}

#[tokio::test]
async fn this_release_sends_to_a_peer_on_the_previous_release_on_every_surface_the_account_and_the_grace_allow() {
    let (state, _d, wan, _me) = machine();
    let (_, account) = previous_release(92);
    let (_, pinned) = previous_release(93);
    seed_directory_for_test(&account, Dir::Live);
    wan.agent_instance_pin_get_or_set("agent-a", "stable", &pinned, "host-b", now()).unwrap();
    state.lan_discovery.seed_peers_for_test(vec![announced("192.0.2.60", &account), announced("192.0.2.61", &pinned)]);
    let req = InjectionRequest { target_agent: "agent-b".into(), message: "hi".into(), request_id: Some("out-1".into()), ..Default::default() };
    for ip in ["192.0.2.60", "192.0.2.61"] {
        let url = format!("http://{ip}:29700");
        for surface in [Surface::RemoteOp, Surface::Lookup, Surface::Files, Surface::Jekt] {
            assert!(may_send(&state, &url, surface).await.is_ok(), "{ip}: {surface:?}");
        }
        for with_files in [false, true] {
            assert!(forward_refusal(&state, &req, "lan-peer", &url, with_files).await.is_none(), "{ip}: a message, files {with_files}");
        }
    }
    forget_directory_for_test(&account);
}
