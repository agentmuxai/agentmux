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
    let me = wan.instance_ensure("narko").unwrap().instance_id;
    state.mstore.set_wan_identity(wan.clone());
    (state, dir, wan, me)
}

fn previous_release(n: u8) -> ([u8; 32], String) {
    let seed = [n; 32];
    let public = ed25519_dalek::SigningKey::from_bytes(&seed).verifying_key().to_bytes();
    (seed, agentmux_common::jekt_sign::wan_instance_id(&public))
}

fn announced(address: &str, install_id: &str) -> crate::backend::lan::discovery::LanInstance {
    serde_json::from_value(serde_json::json!({
        "instance_id": "v0", "hostname": "narko", "version": "0.60.63", "address": address, "port": 29700, "auth_key": "k",
        "agents": [], "first_seen": 0, "last_seen": 0, "other_ttl_secs": 4500, "install_id": install_id
    }))
    .unwrap()
}

/// What the previous release sends: the LAN key and an envelope signed with its install key, for this method, path, body and receiver.
async fn from_previous_release(app: &axum::Router, state: &AppState, seed: &[u8; 32], me: &str, method: &str, path: &str, body: &str) -> (StatusCode, serde_json::Value) {
    let mut b = Request::builder().method(method).uri(path).header("X-AuthKey", state.lan_key.clone()).header("Content-Type", "application/json");
    for (k, v) in envelope::sign(seed, method, path, body.as_bytes(), me, now()) {
        b = b.header(k, v);
    }
    let resp = app.clone().oneshot(b.body(Body::from(body.to_string())).unwrap()).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or_default())
}

/// A refusal of the gate, in either of its shapes: a 403, or (for a remote operation, which a sender from before the gate reads only on a 2xx) a 200 that
/// carries a refused result.
fn refused_by_the_gate(status: StatusCode, answer: &serde_json::Value) -> bool {
    (status == StatusCode::FORBIDDEN && answer["reason"] == "not_paired") || (status == StatusCode::OK && answer["status"] == "refused" && answer["refused_reason"] == "not_paired")
}

const ROUTES: [(&str, &str, &str); 6] = [
    ("POST", "/agentmux/remote/op", "{}"),
    ("GET", "/agentmux/reactive/agent", ""),
    ("GET", "/agentmux/reactive/agent-names", ""),
    ("GET", "/agentmux/agent/holding?agent=x", ""),
    ("POST", "/agentmux/reactive/inject", "{}"),
    ("POST", "/agentmux/reactive/inject-files", "{}"),
];

#[tokio::test]
async fn a_peer_on_the_previous_release_signed_in_to_my_account_is_answered_on_every_route() {
    let (state, _d, _wan, me) = machine();
    let app = crate::server::build_router(state.clone());
    let (seed, id) = previous_release(90);
    seed_directory_for_test(&id, Dir::Live);
    assert_eq!(classify(&state, &id).await.state, PeerState::Account);
    for (method, path, body) in ROUTES {
        let (status, answer) = from_previous_release(&app, &state, &seed, &me, method, path, body).await;
        assert!(!refused_by_the_gate(status, &answer), "{path}: the gate refused it: {status} {answer}");
    }
    forget_directory_for_test(&id);
}

#[tokio::test]
async fn a_peer_on_the_previous_release_pinned_before_pairing_is_answered_on_every_route_inside_the_grace() {
    let (state, _d, wan, me) = machine();
    let app = crate::server::build_router(state.clone());
    let (seed, id) = previous_release(91);
    wan.agent_instance_pin_get_or_set("clare", "stable", &id, "starpower", now()).unwrap();
    assert_eq!(classify(&state, &id).await.state, PeerState::Legacy);
    for (method, path, body) in ROUTES {
        let (status, answer) = from_previous_release(&app, &state, &seed, &me, method, path, body).await;
        assert!(!refused_by_the_gate(status, &answer), "{path}: the gate refused it: {status} {answer}");
    }
}

#[tokio::test]
async fn this_release_sends_to_a_peer_on_the_previous_release_on_every_surface_the_account_and_the_grace_allow() {
    let (state, _d, wan, _me) = machine();
    let (_, account) = previous_release(92);
    let (_, pinned) = previous_release(93);
    seed_directory_for_test(&account, Dir::Live);
    wan.agent_instance_pin_get_or_set("clare", "stable", &pinned, "starpower", now()).unwrap();
    state.lan_discovery.seed_peers_for_test(vec![announced("192.0.2.60", &account), announced("192.0.2.61", &pinned)]);
    let req = InjectionRequest { target_agent: "korp".into(), message: "hi".into(), request_id: Some("out-1".into()), ..Default::default() };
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
