// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Offers and asks to a computer whose AgentMux restarted, against stand-ins that each take one LAN key, as one start of
//! it does. Where the list holds both starts, the earlier one is first, so no test depends on the order a map gives.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};

use super::tests::tick;
use super::*;
use crate::backend::lan::discovery::LanInstance;
use crate::backend::tower::peers::test_support::peers_in;
use crate::server::lan_gate::test_support::peer_id;
use crate::server::tests::two_srv::{start_host, Host};

/// One start of the other computer's AgentMux: its port, the offers it took, and its listener.
struct Start {
    port: u16,
    offered: Arc<AtomicU32>,
    serving: tokio::task::JoinHandle<()>,
}

impl Start {
    fn offers(&self) -> u32 {
        self.offered.load(Ordering::SeqCst)
    }
}

/// An answer that closes its connection, so that a listener that has stopped is not reached over one kept open.
fn closing(status: StatusCode, body: serde_json::Value) -> Response {
    (status, [(header::CONNECTION, "close")], Json(body)).into_response()
}

fn holds(headers: &HeaderMap, key: &str) -> bool {
    headers.get(agentmux_common::AUTH_KEY_HEADER).is_some_and(|sent| sent.as_bytes() == key.as_bytes())
}

/// Start one that takes only `key`, answers an offer with `status` and an ask with "not ticked".
async fn started(key: &'static str, status: StatusCode) -> Start {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let offered = Arc::new(AtomicU32::new(0));
    let counted = offered.clone();
    let offer = move |headers: HeaderMap| {
        let counted = counted.clone();
        async move {
            if !holds(&headers, key) {
                return closing(StatusCode::UNAUTHORIZED, json!({}));
            }
            counted.fetch_add(1, Ordering::SeqCst);
            closing(status, json!({}))
        }
    };
    let ask = move |headers: HeaderMap| async move {
        match holds(&headers, key) {
            true => closing(StatusCode::OK, json!({ "watch": false })),
            false => closing(StatusCode::UNAUTHORIZED, json!({})),
        }
    };
    let router = axum::Router::new().route(PATH, axum::routing::post(offer)).route(ASK_PATH, axum::routing::post(ask));
    let serving = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    Start { port, offered, serving }
}

/// A port nothing listens on.
fn closed() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

/// The entry held for a start on `port` with `key`: one that was polled a moment ago, or one announced and not yet polled.
fn entry(id: &str, port: u16, key: &str, polled: bool) -> LanInstance {
    let now = agentmux_common::time::now_secs_u64();
    let (first_seen, last_polled_ok) = if polled { (now - 600, now - 5) } else { (now, 0) };
    serde_json::from_value(json!({
        "instance_id": "v0", "hostname": "study-pc", "version": "0.61.0", "address": "127.0.0.1", "port": port,
        "auth_key": key, "agents": [], "first_seen": first_seen, "last_seen": now, "last_polled_ok": last_polled_ok,
        "other_ttl_secs": 4500, "install_id": id
    }))
    .unwrap()
}

/// This computer with the other one ticked to watch it, and the other one's id.
fn ticking() -> (Host, String) {
    let host = start_host();
    let other = peer_id(&host.state);
    host.state.viewer.advertised_port_handle().store(host.addr.port(), Ordering::Relaxed);
    tick(&host, &other, true);
    (host, other)
}

fn network(host: &Host, entries: Vec<LanInstance>) {
    host.state.lan_discovery.seed_peers_for_test(entries);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_offer_reaches_the_new_start_when_nothing_listens_on_the_old_port() {
    let (host, other) = ticking();
    let new = started("k1", StatusCode::ACCEPTED).await;
    network(&host, vec![entry(&other, closed(), "k1", true), entry(&other, new.port, "k1", false)]);
    look(&host.state, &mut Memory::default(), 100).await;
    assert_eq!(new.offers(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_offer_reaches_the_new_start_when_the_old_port_refuses_the_old_key() {
    let (host, other) = ticking();
    let old = started("k2", StatusCode::ACCEPTED).await;
    let new = started("k2", StatusCode::ACCEPTED).await;
    network(&host, vec![entry(&other, old.port, "k1", true), entry(&other, new.port, "k2", false)]);
    look(&host.state, &mut Memory::default(), 100).await;
    assert_eq!((old.offers(), new.offers()), (0, 1));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_offer_that_may_have_arrived_is_not_sent_to_the_new_start() {
    let (host, other) = ticking();
    let old = started("k1", StatusCode::INTERNAL_SERVER_ERROR).await;
    let new = started("k2", StatusCode::ACCEPTED).await;
    network(&host, vec![entry(&other, old.port, "k1", true), entry(&other, new.port, "k2", false)]);
    look(&host.state, &mut Memory::default(), 100).await;
    assert_eq!((old.offers(), new.offers()), (1, 0));
}

/// An offer to it fails while nothing listens, and it is back on another port with `key`, well before the next try was due.
async fn back_on_another_port(key: &'static str) -> u32 {
    let (host, other) = ticking();
    let old = closed();
    let mut memory = Memory::default();
    network(&host, vec![entry(&other, old, "k1", true)]);
    look(&host.state, &mut memory, 100).await;
    let new = started(key, StatusCode::ACCEPTED).await;
    network(&host, vec![entry(&other, old, "k1", true), entry(&other, new.port, key, false)]);
    look(&host.state, &mut memory, 115).await;
    new.offers()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_computer_back_on_a_new_port_is_offered_to_at_once() {
    assert_eq!(back_on_another_port("k1").await, 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_computer_back_on_a_new_port_with_a_new_key_is_offered_to_at_once() {
    assert_eq!(back_on_another_port("k2").await, 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_computer_back_with_a_new_key_is_offered_to_at_once() {
    let (host, other) = ticking();
    let there = started("k2", StatusCode::ACCEPTED).await;
    let mut memory = Memory::default();
    network(&host, vec![entry(&other, there.port, "k1", true)]);
    look(&host.state, &mut memory, 100).await;
    assert_eq!(there.offers(), 0, "the key from before is refused");
    network(&host, vec![entry(&other, there.port, "k2", false)]);
    look(&host.state, &mut memory, 115).await;
    assert_eq!(there.offers(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_computer_that_restarted_before_it_connected_is_offered_to_at_once() {
    let (host, other) = ticking();
    let first = started("k1", StatusCode::ACCEPTED).await;
    let mut memory = Memory::default();
    network(&host, vec![entry(&other, first.port, "k1", true)]);
    look(&host.state, &mut memory, 100).await;
    assert_eq!(first.offers(), 1);

    let second = started("k2", StatusCode::ACCEPTED).await;
    first.serving.abort();
    let _ = first.serving.await;
    network(&host, vec![entry(&other, first.port, "k1", true), entry(&other, second.port, "k2", false)]);
    look(&host.state, &mut memory, 115).await;
    assert_eq!(second.offers(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_computer_that_did_not_restart_keeps_its_wait() {
    let (host, other) = ticking();
    let there = started("k1", StatusCode::INTERNAL_SERVER_ERROR).await;
    let mut memory = Memory::default();
    for now in [100, 115] {
        network(&host, vec![entry(&other, there.port, "k1", true)]);
        look(&host.state, &mut memory, now).await;
    }
    assert_eq!(there.offers(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn asking_reaches_the_new_start() {
    let (host, other) = ticking();
    let dir = tempfile::tempdir().unwrap();
    let (peers, _tokens) = peers_in(dir.path());
    let new = started("k1", StatusCode::ACCEPTED).await;
    network(&host, vec![entry(&other, closed(), "k1", true), entry(&other, new.port, "k1", false)]);
    assert_eq!(ask(&host.state, peers, &other).await, Ok(Outcome::NotTicked));
}
