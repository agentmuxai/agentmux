// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A machine on the LAN is reached directly: with a proxy on the shared client, none of the calls to a peer goes to the proxy.
//! One test for each kind of call. That the direct client ignores the environment's proxy is tested where it is built
//! (`http_client::tests`).

use std::sync::{Arc, Mutex};

use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::*;
use crate::backend::lan::discovery::LanInstance;
use crate::server::tests::test_state;

/// A server on the loopback that notes the first line of every request and answers `answer`.
struct Noting {
    port: u16,
    seen: Arc<Mutex<Vec<String>>>,
}

impl Noting {
    async fn start(answer: &'static str) -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let noted = seen.clone();
        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let mut buf = vec![0u8; 16 * 1024];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let first = String::from_utf8_lossy(&buf[..n]).lines().next().unwrap_or("").to_string();
                noted.lock().unwrap().push(first);
                let head = format!("HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", answer.len());
                let _ = sock.write_all(format!("{head}{answer}").as_bytes()).await;
                let _ = sock.shutdown().await;
                // What is left of the request is read, so closing does not cut the answer off.
                while matches!(sock.read(&mut buf).await, Ok(n) if n > 0) {}
            }
        });
        Self { port, seen }
    }

    fn url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    fn seen(&self) -> Vec<String> {
        self.seen.lock().unwrap().clone()
    }
}

/// A server whose shared client has a proxy, the proxy, and a peer that answers `answer`.
async fn behind_a_proxy(answer: &'static str) -> (AppState, Noting, Noting) {
    let (proxy, peer) = (Noting::start("{}").await, Noting::start(answer).await);
    let mut state = test_state();
    state.http_client = reqwest::Client::builder().proxy(reqwest::Proxy::all(proxy.url()).unwrap()).build().unwrap();
    (state, proxy, peer)
}

fn on_the_lan(peer: &Noting) -> LanInstance {
    serde_json::from_value(serde_json::json!({
        "instance_id": "v0", "hostname": "somewhere", "version": "0.60.91", "address": "127.0.0.1", "port": peer.port, "auth_key": "k",
        "agents": [], "first_seen": 0, "last_seen": 0, "other_ttl_secs": 4500, "install_id": ""
    }))
    .unwrap()
}

/// The peer got the one request `line` starts, and the proxy none.
fn went_straight_to(peer: &Noting, proxy: &Noting, line: &str) {
    assert_eq!(proxy.seen(), Vec::<String>::new(), "a call to a machine on the LAN went to the proxy");
    let seen = peer.seen();
    assert!(seen.len() == 1 && seen[0].starts_with(line), "the peer saw {seen:?}, not {line}");
}

#[tokio::test]
async fn a_message_forward_goes_straight_to_the_peer() {
    let (state, proxy, peer) = behind_a_proxy(r#"{"success":true}"#).await;
    let req = InjectionRequest { target_agent: "korp".into(), message: "hello".into(), ..Default::default() };
    let to = peer.url();
    let at = ForwardPeer { url: &to, auth_key: "k", kind: "lan-peer", channel: None, trust: EchoTrust::of(&req) };
    let _ = forward_inject_to_peer(&state, &req, &req, at).await;
    went_straight_to(&peer, &proxy, "POST /agentmux/reactive/inject ");
}

#[tokio::test]
async fn a_question_about_an_agent_goes_straight_to_the_peer() {
    let (state, proxy, peer) = behind_a_proxy(r#"{"jekt_versions":[1,2]}"#).await;
    let answer = lan_v2::peer_jekt(&state, &peer.url(), "k", "korp", &mut Default::default()).await;
    assert_eq!(answer.map(|a| a.versions.clone()), Some(vec![1, 2]));
    went_straight_to(&peer, &proxy, "GET /agentmux/reactive/agent?id=korp ");
}

#[tokio::test]
async fn a_pairing_message_goes_straight_to_the_peer() {
    use crate::backend::lan::pairing::wire::Signed;
    let (state, proxy, peer) = behind_a_proxy("{}").await;
    let msg = Signed { kind: "hello".into(), key: String::new(), body: "{}".into(), sig: String::new() };
    assert_eq!(crate::server::lan_pairing::post(&state, &on_the_lan(&peer), "hello", &msg).await, Ok(()));
    went_straight_to(&peer, &proxy, "POST /agentmux/");
}

#[tokio::test]
async fn a_remote_operation_goes_straight_to_the_peer() {
    use crate::server::remote_ops::op::SignedRemoteOp;
    let (state, proxy, peer) = behind_a_proxy("{}").await;
    let signed: SignedRemoteOp = serde_json::from_value(serde_json::json!({
        "v": 1, "op": "app.version", "requester": { "agent_uid": "u", "slug": "korp" }, "audience": "lan-x", "ts": 0, "nonce": "n", "sig": ""
    }))
    .unwrap();
    let _ = crate::server::remote_ops::send::post(&state, &on_the_lan(&peer), &signed).await;
    went_straight_to(&peer, &proxy, "POST /agentmux/remote/op ");
}

#[tokio::test]
async fn a_chat_message_to_another_machine_goes_straight_to_the_peer() {
    let (state, proxy, peer) = behind_a_proxy("sealed answer").await;
    let answer = crate::server::chat_lan::post_sealed(&state, &on_the_lan(&peer), b"sealed".to_vec()).await;
    assert_eq!(answer, Ok(b"sealed answer".to_vec()));
    went_straight_to(&peer, &proxy, "POST /agentmux/");
}

#[tokio::test]
async fn a_broadcast_to_an_agent_of_another_machine_goes_straight_to_the_peer() {
    let (state, proxy, peer) = behind_a_proxy(r#"{"success":true}"#).await;
    let route = crate::backend::swarm_remote::PeerRoute { url: peer.url(), auth_key: "k".into() };
    let sent = crate::server::app_api::fleet::LanSender::for_state(&state).deliver(&route, "korp", "hello all", 2).await;
    assert_eq!(sent, Ok(()));
    went_straight_to(&peer, &proxy, "POST /agentmux/reactive/inject ");
}

/// A peer holds a message back for its order wait when a number before it never comes (a cancelled message): its answer is still
/// waited for, or the message is reported as failed just as the peer delivers it.
#[tokio::test]
async fn an_envelope_held_for_its_turn_is_not_reported_as_failed() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    tokio::spawn(async move {
        let Ok((mut sock, _)) = listener.accept().await else { return };
        let mut buf = vec![0u8; 16 * 1024];
        let _ = sock.read(&mut buf).await;
        tokio::time::sleep(std::time::Duration::from_secs(crate::backend::jekt_v2::DEFAULT_WAIT_SECS as u64 + 1)).await;
        let _ = sock.write_all(b"HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 16\r\nconnection: close\r\n\r\n{\"success\":true}").await;
    });
    let state = test_state();
    let message = format!("{}envelope", crate::backend::jekt_v2::PREFIX);
    let req = InjectionRequest { target_agent: "korp".into(), message, ..Default::default() };
    let at = ForwardPeer { url: &url, auth_key: "k", kind: "lan-peer", channel: None, trust: EchoTrust::of(&req) };
    let outcome = forward_inject_to_peer(&state, &req, &req, at).await;
    assert!(matches!(outcome, ForwardOutcome::Delivered(_)), "the peer delivered it after its wait");
}
