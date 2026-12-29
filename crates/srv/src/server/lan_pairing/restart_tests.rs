// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A message to a computer whose AgentMux restarted, while the list still holds the entry from before the restart. The old
//! entry is first in the list in each test, so none depends on the order a map gives.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::{peer_on_network, post};
use crate::backend::lan::discovery::LanInstance;
use crate::backend::lan::pairing::wire::{self, NoticeData, Signed};
use crate::server::tests::test_state;

const INSTALL: &str = "install-of-the-other-computer";

/// A listener on loopback that gives every request the answer `status`, and how many it was given.
async fn answering(status: &'static str) -> (u16, Arc<AtomicUsize>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let asked = Arc::new(AtomicUsize::new(0));
    let counted = asked.clone();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            counted.fetch_add(1, Ordering::SeqCst);
            tokio::spawn(async move {
                let mut request = [0u8; 8192];
                let _ = stream.read(&mut request).await;
                let answer = format!("HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}");
                let _ = stream.write_all(answer.as_bytes()).await;
            });
        }
    });
    (port, asked)
}

/// The entry from before the restart answered a moment ago; the one announced after it has not been polled yet.
fn before_and_after(old: u16, new: u16) -> Vec<LanInstance> {
    let now = agentmux_common::time::now_secs_u64();
    let entry = |port: u16, key: &str, first_seen: u64, polled: u64| -> LanInstance {
        serde_json::from_value(serde_json::json!({
            "instance_id": "v0", "hostname": "other-computer", "version": "0.60.9", "address": "127.0.0.1", "port": port,
            "auth_key": key, "agents": [], "first_seen": first_seen, "last_seen": now, "last_polled_ok": polled,
            "other_ttl_secs": 4500, "install_id": INSTALL
        }))
        .unwrap()
    };
    vec![entry(old, "old-key", now - 600, now - 5), entry(new, "new-key", now, 0)]
}

fn notice() -> Signed {
    let head = wire::Head { sid: "s1".into(), from: "this-install".into(), to: INSTALL.into(), ts: agentmux_common::time::now_secs() };
    wire::sign(&[7; 32], wire::UNPAIR, &head, &NoticeData::default())
}

async fn send_with_old_port(old: u16) -> (Result<(), String>, usize) {
    let state = test_state();
    let (new, asked) = answering("200 OK").await;
    state.lan_discovery.seed_peers_for_test(before_and_after(old, new));
    let peer = peer_on_network(&state, INSTALL).expect("the computer is listed");
    let sent = post(&state, &peer, "unpair", &notice()).await;
    (sent, asked.load(Ordering::SeqCst))
}

#[tokio::test]
async fn a_message_gets_through_when_nothing_listens_on_the_old_port() {
    let closed = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap().local_addr().unwrap().port();
    let (sent, asked) = send_with_old_port(closed).await;
    assert_eq!((sent, asked), (Ok(()), 1));
}

#[tokio::test]
async fn a_message_gets_through_when_the_old_port_refuses_the_old_key() {
    let (old, _) = answering("401 Unauthorized").await;
    let (sent, asked) = send_with_old_port(old).await;
    assert_eq!((sent, asked), (Ok(()), 1));
}

#[tokio::test]
async fn the_second_try_never_goes_to_another_channel_of_that_install() {
    let state = test_state();
    let closed = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap().local_addr().unwrap().port();
    let (new, asked) = answering("200 OK").await;
    let mut entries = before_and_after(closed, new);
    entries[1].channel = "dev".into();
    state.lan_discovery.seed_peers_for_test(entries);
    let peer = peer_on_network(&state, INSTALL).expect("the computer is listed");
    assert!(post(&state, &peer, "unpair", &notice()).await.is_err());
    assert_eq!(asked.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn a_message_that_may_have_arrived_is_not_sent_a_second_time() {
    let (old, first) = answering("500 Internal Server Error").await;
    let (sent, asked) = send_with_old_port(old).await;
    assert!(sent.is_err());
    assert_eq!((first.load(Ordering::SeqCst), asked), (1, 0));
}
