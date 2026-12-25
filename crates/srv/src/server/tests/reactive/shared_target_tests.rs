// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A message to an agent another person shares with this computer, by `name@handle`, end to end against a stub peer.

use std::sync::{Arc, Mutex};

use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use serde_json::{json, Value};

use super::*;
use crate::backend::storage::wan_identity::pairings::{Made, Pairing, Relation};
use crate::backend::storage::wan_identity::WanIdentityStore;
use crate::server::tests::test_state;

/// The other person's computer: it keeps what was sent to it and says it took it.
struct Peer {
    port: u16,
    got: Arc<Mutex<Vec<Value>>>,
    _stop: tokio_util::sync::DropGuard,
}

async fn peer() -> Peer {
    let got = Arc::new(Mutex::new(Vec::new()));
    let noted = got.clone();
    let app = axum::Router::new().route(
        "/agentmux/reactive/inject",
        axum::routing::post(move |body: axum::body::Bytes| {
            noted.lock().unwrap().push(serde_json::from_slice::<Value>(&body).unwrap_or_default());
            async { axum::Json(json!({ "success": true, "request_id": "taken-there" })) }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let token = tokio_util::sync::CancellationToken::new();
    let child = token.clone();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).with_graceful_shutdown(async move { child.cancelled().await }).await;
    });
    Peer { port, got, _stop: token.drop_guard() }
}

/// This computer: an agent `sender`, paired with Kit's computer, which shares `gem`; `sender` is shared back.
struct World {
    state: AppState,
    wan: Arc<WanIdentityStore>,
    peer: Peer,
    _dirs: (tempfile::TempDir, tempfile::TempDir),
    _env: std::sync::MutexGuard<'static, ()>,
}

impl Drop for World {
    fn drop(&mut self) {
        std::env::remove_var("AGENTMUX_HOME_OVERRIDE");
    }
}

fn define(state: &AppState, name: &str) {
    let mut def = crate::backend::storage::agents::test_agent_def(&format!("uid-{name}"), name, "claude", "agent", 1, "");
    def.slug = name.to_string();
    state.mstore.agent_def_insert(&mut def).unwrap();
}

/// Pairs `install` as another person's computer called Kit, sharing `gem`, and announces it at `port`.
fn pair(state: &AppState, wan: &WanIdentityStore, install: &str, person: &str, port: u16) {
    wan.lan_pairing_put(&Pairing {
        install_id: install.into(),
        public_key: BASE64.encode([7u8; 32]),
        host_hint: "kits-laptop".into(),
        person_id: person.into(),
        person_name: "Kit".into(),
        nickname: String::new(),
        relation: Relation::Other,
        made: Made::Code,
        paired_at: 1,
        last_seen_at: 1,
        seal: String::new(),
    })
    .unwrap();
    wan.lan_person_agents_set(install, &[("gem".to_string(), BASE64.encode([4u8; 32]))], 1).unwrap();
    wan.lan_shares_set(person, "agent", &["sender".to_string()], 1).unwrap();
    announce(state, &[(install, port)]);
}

/// These computers, and no others, are on the network.
fn announce(state: &AppState, computers: &[(&str, u16)]) {
    let seen = computers.iter().map(|(install, port)| {
        serde_json::from_value(json!({
            "instance_id": install, "hostname": "kits-laptop", "version": "0.60.95", "address": "127.0.0.1", "port": port, "auth_key": "k",
            "agents": [], "first_seen": 0, "last_seen": 0, "other_ttl_secs": 4500, "install_id": install
        }))
        .unwrap()
    });
    state.lan_discovery.seed_peers_for_test(seen.collect());
}

async fn world() -> World {
    let env = crate::test_support::ISOLATED_AUTH_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let home = tempfile::TempDir::new().unwrap();
    std::env::set_var("AGENTMUX_HOME_OVERRIDE", home.path());
    let state = test_state();
    let (wan_dir, wan) = crate::backend::storage::wan_identity::attach_temp_wan_identity(&state.mstore);
    define(&state, "sender");
    let peer = peer().await;
    pair(&state, &wan, "their-install", "loc:kit", peer.port);
    World { state, wan, peer, _dirs: (home, wan_dir), _env: env }
}

impl World {
    /// `sender` sends to `to` with its own token.
    async fn send(&self, to: &str) -> Value {
        let req = InjectionRequest { target_agent: to.into(), message: "hello".into(), source_agent: Some("sender".into()), ..Default::default() };
        deliver(&self.state, crate::server::ReactiveAuthVia::FullAuthKey, "uid-sender", req).await
    }

    fn sent(&self) -> Vec<Value> {
        self.peer.got.lock().unwrap().clone()
    }

    fn not_sent(&self) {
        assert_eq!(self.sent(), Vec::<Value>::new(), "nothing leaves for the other person's computer");
    }
}

#[tokio::test]
async fn a_shared_agent_is_reached_at_its_persons_handle_and_at_the_computers_name() {
    let w = world().await;
    let out = w.send("gem@kit").await;
    assert_eq!(out["success"], true, "{out}");
    let got = w.sent();
    assert_eq!(got.len(), 1);
    assert_eq!((got[0]["target_agent"].as_str(), got[0]["source_agent"].as_str()), (Some("gem"), Some("sender")), "{got:?}");
    assert!(got[0]["lan_sig"].as_str().is_some_and(|s| !s.is_empty()), "signed for the name that computer knows: {got:?}");

    let out = w.send("Gem@Kits-Laptop").await;
    assert_eq!(out["success"], true, "{out}");
    assert_eq!(w.sent().len(), 2);
}

#[tokio::test]
async fn an_agent_not_shared_and_one_that_does_not_exist_are_answered_alike() {
    let w = world().await;
    for to in ["korp@kit", "nothing@kit", "gem@nobody"] {
        let out = w.send(to).await;
        assert_eq!((out["success"].as_bool(), out["error"].as_str()), (Some(false), Some(format!("agent not found: {to}").as_str())), "{out}");
    }
    w.not_sent();
}

#[tokio::test]
async fn after_the_pairing_ends_the_address_is_not_found() {
    let w = world().await;
    w.wan.lan_pairing_end("their-install", 2, "me").unwrap();
    for to in ["gem@kit", "gem@kits-laptop"] {
        let out = w.send(to).await;
        assert_eq!(out["error"].as_str(), Some(format!("agent not found: {to}").as_str()), "{out}");
    }
    w.not_sent();
}

#[tokio::test]
async fn an_agent_that_is_not_shared_back_is_told_before_anything_is_sent() {
    let w = world().await;
    w.wan.lan_shares_set("loc:kit", "agent", &[], 2).unwrap();
    let out = w.send("gem@kit").await;
    assert_eq!(out["success"], false, "{out}");
    assert!(out["error"].as_str().unwrap().contains("sender is not shared with kit"), "{out}");
    w.not_sent();
}

#[tokio::test]
async fn a_bare_name_of_my_own_agent_is_mine_and_never_goes_out() {
    let w = world().await;
    define(&w.state, "gem");
    let out = w.send("gem").await;
    assert!(!out.to_string().contains("gem@kit"), "{out}");
    w.not_sent();
}

#[tokio::test]
async fn a_bare_name_only_a_shared_agent_has_is_answered_with_its_address() {
    let w = world().await;
    let out = w.send("gem").await;
    assert_eq!(out["success"], false, "{out}");
    assert!(out["error"].as_str().unwrap().contains("send to gem@kit."), "{out}");
    w.not_sent();
}

/// The install id is the other computer's own claim, so two can share a name and the start of one.
#[tokio::test]
async fn two_computers_with_one_name_and_one_start_of_an_id_each_have_an_address() {
    let w = world().await;
    assert_eq!(w.send("gem@kit").await["success"], true);
    let (second, third) = (peer().await, peer().await);
    pair(&w.state, &w.wan, "their-other", "loc:kit2", second.port);
    assert_eq!(w.send("gem@kit-thei").await["success"], true);
    pair(&w.state, &w.wan, "their-third", "loc:kit3", third.port);
    announce(&w.state, &[("their-install", w.peer.port), ("their-other", second.port), ("their-third", third.port)]);
    for to in ["gem@kit", "gem@kit-thei", "gem@kit-their-th"] {
        let out = w.send(to).await;
        assert_eq!(out["success"], true, "{to}: {out}");
    }
    let got = |peer: &Peer| peer.got.lock().unwrap().len();
    assert_eq!((got(&w.peer), got(&second), got(&third)), (2, 2, 1), "each address reaches its own computer");
}

#[tokio::test]
async fn a_computer_whose_every_handle_is_anothers_has_no_address() {
    let w = world().await;
    for held in ["kit", "kit-thei", "kit-their-in", "kit-their-instal", "kit-their-install"] {
        w.wan.lan_handle_claim(held, "someone-else").unwrap();
    }
    for to in ["gem@kit", "gem@kit-their-install", "gem@kits-laptop", "gem"] {
        let out = w.send(to).await;
        assert_eq!(out["success"], false, "{to}: {out}");
        assert!(!out.to_string().contains("send to"), "{to}: {out}");
    }
    w.not_sent();
}

/// A handle is worked out from the pairings there are, so it could come to name another computer. An address does not.
#[tokio::test]
async fn an_address_never_moves_to_another_computer() {
    let w = world().await;
    assert_eq!(w.send("gem@kit").await["success"], true);
    w.wan.lan_pairing_end("their-install", 2, "me").unwrap();
    pair(&w.state, &w.wan, "other-install", "loc:kit2", w.peer.port);
    let out = w.send("gem@kit").await;
    assert_eq!(out["error"].as_str(), Some("agent not found: gem@kit"), "{out}");
    assert_eq!(w.sent().len(), 1, "only the first message was sent");
    assert_eq!(w.send("gem@kit-othe").await["success"], true);
}
