// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! When a ticked computer is told, against a stand-in that keeps what it is sent.

use std::sync::{Arc, Mutex};

use super::*;
use crate::server::lan_gate::classify::{self, Dir};
use crate::server::lan_gate::test_support::peer_id;
use crate::server::tests::two_srv::{start_host, Host};

/// The offers the other computer was sent, and the status it answers them with.
#[derive(Clone)]
struct Other {
    got: Arc<Mutex<Vec<ViewerOffer>>>,
}

impl Other {
    /// Start it, and announce it on `host`'s network as the install `id`.
    async fn on(host: &Host, id: &str, answers: StatusCode) -> Other {
        let other = Other { got: Default::default() };
        let got = other.got.clone();
        let router = axum::Router::new().route(
            PATH,
            axum::routing::post(move |body: Bytes| {
                let got = got.clone();
                async move {
                    got.lock().unwrap().push(serde_json::from_slice(&body).unwrap());
                    answers
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let found = serde_json::from_value(json!({
            "instance_id": "v0", "hostname": "study-pc", "version": "0.61.0", "address": "127.0.0.1", "port": port, "auth_key": "k",
            "agents": [], "first_seen": 0, "last_seen": 0, "other_ttl_secs": 4500, "install_id": id
        }))
        .unwrap();
        host.state.lan_discovery.seed_peers_for_test(vec![found]);
        other
    }

    fn offers(&self) -> Vec<(bool, bool)> {
        self.got.lock().unwrap().iter().map(|o| (o.watch, o.drive)).collect()
    }
}

fn block(host: &Host, on: bool) {
    let mut settings = host.state.config_watcher.get_settings();
    settings.extra.insert(lan_computers::SETTING_BLOCK_COMPUTERS.to_string(), json!(on));
    host.state.config_watcher.update_settings(settings);
}

fn tick(host: &Host, id: &str, watch: bool) {
    lan_computers::identity(&host.state).unwrap().lan_grant_set(id, watch, false, 1).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_blocked_computer_is_sent_nothing_and_is_offered_to_once_unblocked() {
    let host = start_host();
    let mine = peer_id(&host.state);
    let other = Other::on(&host, &mine, StatusCode::ACCEPTED).await;
    tick(&host, &mine, true);
    block(&host, true);
    let mut memory = Memory::default();
    look(&host.state, &mut memory, 100).await;
    assert!(matches!(send(&host.state, &mine).await, Err(NotSent::Waiting(_))));
    assert!(other.offers().is_empty(), "no withdrawal over a block");

    block(&host, false);
    look(&host.state, &mut memory, 115).await;
    assert_eq!(other.offers(), [(true, false)]);
    look(&host.state, &mut memory, 130).await;
    assert_eq!(other.offers().len(), 1, "once is enough");

    tick(&host, &mine, false);
    assert!(matches!(send(&host.state, &mine).await, Ok(false)));
    assert_eq!(other.offers().last(), Some(&(false, false)), "an untick is told");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_account_computer_is_sent_nothing_while_the_directory_cannot_be_asked() {
    let host = start_host();
    let _ = peer_id(&host.state);
    let id = "offer-directory-unreachable";
    let other = Other::on(&host, id, StatusCode::ACCEPTED).await;
    tick(&host, id, true);
    classify::directory_says_for_test(id, Dir::Unknown);
    let mut memory = Memory::default();
    look(&host.state, &mut memory, 100).await;
    assert!(other.offers().is_empty(), "no withdrawal on no answer");

    classify::directory_says_for_test(id, Dir::Live);
    look(&host.state, &mut memory, 115).await;
    assert_eq!(other.offers(), [(true, false)]);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agentmux_too_old_for_offers_is_named_and_asked_less_and_less_often() {
    let host = start_host();
    let mine = peer_id(&host.state);
    let other = Other::on(&host, &mine, StatusCode::NOT_FOUND).await;
    tick(&host, &mine, true);
    let mut memory = Memory::default();
    let mut now = 0;
    // An hour of looks, one every fifteen seconds.
    for _ in 0..240 {
        look(&host.state, &mut memory, now).await;
        now += EVERY.as_secs() as i64;
    }
    assert!((5..=9).contains(&other.offers().len()), "{}", other.offers().len());
    assert_eq!(host.state.viewer.offer_trouble.lock().get(&mine), Some(&"too_old"));
}
