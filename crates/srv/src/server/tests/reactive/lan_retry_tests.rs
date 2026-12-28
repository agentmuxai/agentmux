// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A message or file sent just after the other computer's AgentMux restarted: what this one remembers of it is out of date,
//! so the agent is looked up again and the send tried once more. Only when the first try left nothing there.

use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex};

use agentmux_common::jekt_files::JektFile;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::*;
use crate::backend::lan::discovery::LanInstance;
use crate::server::lan_gate::test_support::peer_id;
use crate::server::tests::test_state;
use crate::server::ReactiveAuthVia::FullAuthKey;

const BYTES: &[u8] = b"eleven byte";

#[derive(Clone, Default)]
struct Seen {
    /// The value of the auth header this machine lets in.
    lets_in: Arc<Mutex<String>>,
    lookups: Arc<AtomicUsize>,
    /// Messages sent to it, let in or not.
    sent: Arc<AtomicUsize>,
    /// Messages it took.
    taken: Arc<AtomicUsize>,
}

impl Seen {
    fn lets(&self, headers: &HeaderMap) -> bool {
        headers.get(agentmux_common::AUTH_KEY_HEADER).and_then(|v| v.to_str().ok()) == Some(self.lets_in.lock().unwrap().as_str())
    }

    fn answer(&self, headers: &HeaderMap, body: Value) -> Response {
        let (status, body) = if self.lets(headers) { (StatusCode::OK, body) } else { (StatusCode::UNAUTHORIZED, json!({ "error": "unauthorized" })) };
        // No connection is kept open, so a machine that was shut down is one that refuses a connection.
        (status, [(header::CONNECTION, "close")], axum::Json(body)).into_response()
    }

    fn take(&self, headers: &HeaderMap) -> Response {
        self.sent.fetch_add(1, SeqCst);
        if self.lets(headers) {
            self.taken.fetch_add(1, SeqCst);
        }
        self.answer(headers, json!({ "success": true, "request_id": "from-the-peer" }))
    }
}

/// Another computer's AgentMux that has the agent. (`Seen` is what it was asked.)
struct Machine {
    port: u16,
    seen: Seen,
    stop: tokio_util::sync::CancellationToken,
    served: tokio::task::JoinHandle<()>,
}

impl Machine {
    async fn start(lets_in: &str) -> Self {
        let seen = Seen::default();
        *seen.lets_in.lock().unwrap() = lets_in.to_string();
        let (looked, plain, filed) = (seen.clone(), seen.clone(), seen.clone());
        let app = axum::Router::new()
            .route(
                "/agentmux/reactive/agent",
                get(move |headers: HeaderMap| async move {
                    looked.lookups.fetch_add(1, SeqCst);
                    looked.answer(&headers, json!({ "jekt_features": [agentmux_common::jekt_files::FEATURE] }))
                }),
            )
            .route("/agentmux/reactive/inject", post(move |headers: HeaderMap, _body: axum::body::Bytes| async move { plain.take(&headers) }))
            .route("/agentmux/reactive/inject-files", post(move |headers: HeaderMap, _body: axum::body::Bytes| async move { filed.take(&headers) }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let stop = tokio_util::sync::CancellationToken::new();
        let stopped = stop.clone();
        let served = tokio::spawn(async move {
            let _ = axum::serve(listener, app).with_graceful_shutdown(async move { stopped.cancelled().await }).await;
        });
        Self { port, seen, stop, served }
    }

    /// Restarted where it was: what let a sender in before does not now.
    fn restarts_in_place(&self, lets_in: &str) {
        *self.seen.lets_in.lock().unwrap() = lets_in.to_string();
    }

    async fn shut_down(&mut self) {
        self.stop.cancel();
        let _ = (&mut self.served).await;
    }

    fn announced(&self, auth_key: &str, install: &str) -> LanInstance {
        announced(self.port, auth_key, install)
    }

    fn sent(&self) -> usize {
        self.seen.sent.load(SeqCst)
    }

    fn taken(&self) -> usize {
        self.seen.taken.load(SeqCst)
    }

    fn lookups(&self) -> usize {
        self.seen.lookups.load(SeqCst)
    }
}

/// What discovery lists for the machine at `port`.
fn announced(port: u16, auth_key: &str, install: &str) -> LanInstance {
    serde_json::from_value(json!({
        "instance_id": format!("peer-{port}"), "hostname": "somewhere", "version": "0.60.91", "address": "127.0.0.1", "port": port,
        "auth_key": auth_key, "agents": [], "first_seen": 0, "last_seen": agentmux_common::time::now_secs_u64(),
        "other_ttl_secs": 4500, "install_id": install
    }))
    .unwrap()
}

/// What a machine does with a message it neither takes nor refuses.
#[derive(Clone, Copy)]
enum Fails {
    CutsTheConnection,
    SaysNothing,
    /// Answers the first lookup, then nothing, another lookup included.
    GoesMute,
}

const LOOKUP_YES: &[u8] = b"HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 2\r\nconnection: close\r\n\r\n{}";

/// A client that gives up soon, on a connection (as the app's does after a few seconds) and on an answer.
fn quick_to_give_up() -> reqwest::Client {
    crate::http_client::local_client_with(|b| b.connect_timeout(std::time::Duration::from_secs(1)).timeout(std::time::Duration::from_secs(3)))
}

/// A machine that answers a lookup, and fails on anything else. Returns its port and how often it was sent a message.
async fn failing(how: Fails) -> (u16, Arc<AtomicUsize>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let sent = Arc::new(AtomicUsize::new(0));
    let counted = sent.clone();
    tokio::spawn(async move {
        let mut silent = Vec::new();
        let mut looked_up = false;
        while let Ok((mut sock, _)) = listener.accept().await {
            let mut buf = vec![0u8; 16 * 1024];
            let n = sock.read(&mut buf).await.unwrap_or(0);
            let lookup = buf[..n].starts_with(b"GET ");
            if lookup && !(looked_up && matches!(how, Fails::GoesMute)) {
                looked_up = true;
                let _ = sock.write_all(LOOKUP_YES).await;
                let _ = sock.shutdown().await;
                continue;
            }
            if !lookup {
                counted.fetch_add(1, SeqCst);
            }
            match how {
                Fails::CutsTheConnection => drop(sock),
                Fails::SaysNothing | Fails::GoesMute => silent.push(sock),
            }
        }
    });
    (port, sent)
}

/// A machine that answers one lookup, then accepts no more: once its queue is full, a new connection hears nothing back,
/// as at a port where nothing listens on many computers. Linux drops such a connection without a word. What is returned
/// keeps it so.
#[cfg(target_os = "linux")]
async fn goes_silent_after_a_lookup(rig: &Rig) -> (tokio::net::TcpListener, Vec<tokio::net::TcpStream>) {
    let socket = tokio::net::TcpSocket::new_v4().unwrap();
    socket.bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let listener = socket.listen(0).unwrap();
    let port = listener.local_addr().unwrap().port();
    rig.sees(&[announced(port, "k", &rig.install)]);
    let answered = tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await.unwrap();
        let mut buf = vec![0u8; 16 * 1024];
        let _ = sock.read(&mut buf).await;
        let _ = sock.write_all(LOOKUP_YES).await;
        let _ = sock.shutdown().await;
        listener
    });
    rig.remembers_what_it_sees().await;
    let listener = answered.await.unwrap();
    let mut queued = Vec::new();
    let wait = std::time::Duration::from_millis(500);
    while let Ok(Ok(conn)) = tokio::time::timeout(wait, tokio::net::TcpStream::connect(("127.0.0.1", port))).await {
        queued.push(conn);
        assert!(queued.len() < 64, "the queue never filled");
    }
    (listener, queued)
}

/// This computer, with an agent that runs on another one.
struct Rig {
    state: AppState,
    /// An install paired with this one as the person's own.
    install: String,
    target: String,
    _home: tempfile::TempDir,
    _env: std::sync::MutexGuard<'static, ()>,
}

impl Drop for Rig {
    fn drop(&mut self) {
        std::env::remove_var("AGENTMUX_HOME_OVERRIDE");
    }
}

fn rig() -> Rig {
    let env = crate::test_support::ISOLATED_AUTH_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let home = tempfile::TempDir::new().unwrap();
    std::env::set_var("AGENTMUX_HOME_OVERRIDE", home.path());
    let state = test_state();
    let install = peer_id(&state);
    let target = format!("far-{}", &uuid::Uuid::new_v4().to_string()[..8]);
    Rig { state, install, target, _home: home, _env: env }
}

impl Rig {
    fn sees(&self, peers: &[LanInstance]) {
        self.state.lan_discovery.seed_peers_for_test(peers.to_vec());
    }

    /// The lookup a message makes, so what it finds is remembered.
    async fn remembers_what_it_sees(&self) {
        assert!(!self.state.lan_discovery.find_agent_all(&self.target, &self.state.local_http_client).await.is_empty());
    }

    async fn send(&self, id: &str) -> Value {
        let req = InjectionRequest { target_agent: self.target.clone(), message: "hello".into(), request_id: Some(id.into()), ..Default::default() };
        deliver(&self.state, FullAuthKey, "", req).await
    }

    async fn send_a_file(&self, id: &str) -> Value {
        use sha2::Digest;
        let store = crate::backend::attachments::init(self.state.broker.clone(), self.state.config_watcher.clone());
        let sha = hex::encode(sha2::Sha256::digest(BYTES));
        let tmp = store.store().new_incoming_path();
        std::fs::create_dir_all(tmp.parent().unwrap()).unwrap();
        std::fs::write(&tmp, BYTES).unwrap();
        store.commit_upload(tmp, sha.clone(), "notes.txt".into()).await.map(|_| ()).map_err(|e| e.message).unwrap();
        let files = vec![JektFile { sha256: sha, name: "notes.txt".into(), size: BYTES.len() as u64 }];
        let req = InjectionRequest {
            target_agent: self.target.clone(),
            message: "see the file".into(),
            request_id: Some(agentmux_common::jekt_files::bind_msgid(id, &files)),
            files: Some(files),
            delivery_tier: Some("host".into()),
            ..Default::default()
        };
        deliver(&self.state, FullAuthKey, "", req).await
    }
}

#[tokio::test]
async fn a_message_is_delivered_after_the_peer_restarted_on_the_same_port() {
    let rig = rig();
    let peer = Machine::start("before").await;
    rig.sees(&[peer.announced("before", &rig.install)]);
    let first = rig.send("same-1").await;
    assert_eq!(first["success"], true, "{first}");

    peer.restarts_in_place("after");
    rig.sees(&[peer.announced("after", &rig.install)]);
    let out = rig.send("same-2").await;
    assert_eq!(out["success"], true, "{out}");
    assert_eq!(peer.taken(), 2);
}

#[tokio::test]
async fn a_message_is_delivered_after_the_peer_restarted_on_a_new_port() {
    let rig = rig();
    let mut old = Machine::start("before").await;
    rig.sees(&[old.announced("before", &rig.install)]);
    let first = rig.send("port-1").await;
    assert_eq!(first["success"], true, "{first}");

    let new = Machine::start("after").await;
    old.shut_down().await;
    rig.sees(&[new.announced("after", &rig.install)]);
    let out = rig.send("port-2").await;
    assert_eq!(out["success"], true, "{out}");
    assert_eq!(new.taken(), 1);
}

#[tokio::test]
async fn a_file_is_delivered_after_the_peer_restarted_on_the_same_port() {
    let rig = rig();
    let peer = Machine::start("before").await;
    rig.sees(&[peer.announced("before", &rig.install)]);
    rig.remembers_what_it_sees().await;

    peer.restarts_in_place("after");
    rig.sees(&[peer.announced("after", &rig.install)]);
    let out = rig.send_a_file("file-same").await;
    assert_eq!(out["success"], true, "{out}");
    assert_eq!(peer.taken(), 1);
}

#[tokio::test]
async fn a_file_is_delivered_after_the_peer_restarted_on_a_new_port() {
    let rig = rig();
    let mut old = Machine::start("before").await;
    rig.sees(&[old.announced("before", &rig.install)]);
    rig.remembers_what_it_sees().await;

    let new = Machine::start("after").await;
    old.shut_down().await;
    rig.sees(&[new.announced("after", &rig.install)]);
    let out = rig.send_a_file("file-port").await;
    assert_eq!(out["success"], true, "{out}");
    assert_eq!(new.taken(), 1);
}

/// Refused or silent, a connection never made leaves nothing there.
#[tokio::test]
async fn a_connection_never_made_leaves_nothing_there_whether_refused_or_silent() {
    use crate::server::lan_retry::{reach_of_error, Reach};
    let client = crate::http_client::local_client_with(|b| b.connect_timeout(std::time::Duration::from_secs(3)).timeout(std::time::Duration::from_secs(8)));
    // Refused: a port just freed.
    let freed = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
    // Silent, or no way there: an address kept for documentation, where nothing is.
    for url in [format!("http://{freed}"), "http://192.0.2.1:9".to_string()] {
        let e = client.post(&url).send().await.expect_err("nothing is there");
        assert!(e.is_connect(), "{url}: {e:?}");
        assert_eq!(reach_of_error(&e), Reach::Gone, "{url}");
    }
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_message_is_delivered_when_the_old_address_has_gone_silent() {
    let mut rig = rig();
    rig.state.local_http_client = quick_to_give_up();
    let _old = goes_silent_after_a_lookup(&rig).await;

    let new = Machine::start("k2").await;
    rig.sees(&[new.announced("k2", &rig.install)]);
    let out = rig.send("silent-text").await;
    assert_eq!(out["success"], true, "{out}");
    assert_eq!(new.taken(), 1);
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_file_is_delivered_when_the_old_address_has_gone_silent() {
    let mut rig = rig();
    rig.state.local_http_client = quick_to_give_up();
    let _old = goes_silent_after_a_lookup(&rig).await;

    let new = Machine::start("k2").await;
    rig.sees(&[new.announced("k2", &rig.install)]);
    let out = rig.send_a_file("silent-file").await;
    assert_eq!(out["success"], true, "{out}");
    assert_eq!(new.taken(), 1);
}

/// A file's question carries no message: connected and not answered, nothing was taken.
#[tokio::test]
async fn a_file_is_delivered_when_the_old_address_connects_and_answers_nothing() {
    let mut rig = rig();
    rig.state.local_http_client = quick_to_give_up();
    let (port, _) = failing(Fails::GoesMute).await;
    rig.sees(&[announced(port, "k", &rig.install)]);
    rig.remembers_what_it_sees().await;

    let new = Machine::start("k2").await;
    rig.sees(&[new.announced("k2", &rig.install)]);
    let out = rig.send_a_file("mute-file").await;
    assert_eq!(out["success"], true, "{out}");
    assert_eq!(new.taken(), 1);
}

#[tokio::test]
async fn a_cut_connection_is_not_followed_by_a_second_try() {
    let rig = rig();
    let (port, sent) = failing(Fails::CutsTheConnection).await;
    rig.sees(&[announced(port, "k", &rig.install)]);
    rig.remembers_what_it_sees().await;

    let other = Machine::start("k2").await;
    rig.sees(&[other.announced("k2", &rig.install)]);
    let out = rig.send("cut").await;
    assert_eq!(out["success"], false, "{out}");
    assert_eq!((sent.load(SeqCst), other.sent()), (1, 0), "it may have the message: {out}");
}

#[tokio::test]
async fn no_answer_in_time_is_not_followed_by_a_second_try() {
    let mut rig = rig();
    rig.state.local_http_client = reqwest::Client::builder().timeout(std::time::Duration::from_secs(3)).build().unwrap();
    let (port, sent) = failing(Fails::SaysNothing).await;
    rig.sees(&[announced(port, "k", &rig.install)]);
    rig.remembers_what_it_sees().await;

    let other = Machine::start("k2").await;
    rig.sees(&[other.announced("k2", &rig.install)]);
    let out = rig.send("silent").await;
    assert_eq!((sent.load(SeqCst), other.sent()), (1, 0), "it may have the message: {out}");
}

/// Two copies on one machine: one is gone, the other may have taken the message.
#[tokio::test]
async fn a_copy_that_may_have_it_stops_the_second_try_for_a_copy_that_is_gone() {
    let rig = rig();
    let mut gone = Machine::start("k").await;
    let (port, sent) = failing(Fails::CutsTheConnection).await;
    rig.sees(&[gone.announced("k", &rig.install), announced(port, "k", &rig.install)]);
    rig.remembers_what_it_sees().await;

    let other = Machine::start("k2").await;
    gone.shut_down().await;
    rig.sees(&[other.announced("k2", &rig.install)]);
    let out = rig.send("two-copies").await;
    assert_eq!((sent.load(SeqCst), other.sent()), (1, 0), "{out}");
}

#[tokio::test]
async fn with_nothing_new_to_try_the_next_message_looks_again() {
    let rig = rig();
    let peer = Machine::start("before").await;
    rig.sees(&[peer.announced("before", &rig.install)]);
    rig.remembers_what_it_sees().await;

    // Restarted, and not heard from since: discovery still lists what it was.
    peer.restarts_in_place("after");
    let out = rig.send("unheard-1").await;
    assert_eq!(out["success"], false, "{out}");

    rig.sees(&[peer.announced("after", &rig.install)]);
    let out = rig.send("unheard-2").await;
    assert_eq!(out["success"], true, "{out}");
}

#[tokio::test]
async fn a_peer_found_again_passes_the_same_checks_as_the_first() {
    let rig = rig();
    let mut mine = Machine::start("k").await;
    rig.sees(&[mine.announced("k", &rig.install)]);
    rig.remembers_what_it_sees().await;

    let someone = Machine::start("k2").await;
    mine.shut_down().await;
    rig.sees(&[someone.announced("k2", "an-install-this-one-never-paired-with")]);
    let out = rig.send("checks").await;
    assert_eq!(out["refused_reason"], "not_paired", "{out}");
    assert_eq!(someone.sent(), 0, "{out}");
}

#[tokio::test]
async fn a_peer_that_keeps_refusing_is_a_refusal_and_is_not_looked_up_in_a_loop() {
    let rig = rig();
    let peer = Machine::start("k").await;
    rig.sees(&[peer.announced("k", &rig.install)]);
    rig.remembers_what_it_sees().await;
    peer.restarts_in_place("nothing-this-machine-has");

    let before = peer.lookups();
    let out = rig.send("refused-1").await;
    assert_eq!(out["success"], false, "{out}");
    assert_ne!(out["held"], true, "{out}");
    assert_eq!(peer.sent(), 1, "{out}");
    // One more lookup: it asks, and asks once more at once, as any lookup of a peer that gives an error does.
    assert!(peer.lookups() - before <= 2, "{} lookups", peer.lookups() - before);

    let out = rig.send("refused-2").await;
    assert_eq!(out["success"], false, "{out}");
    let after_two = peer.lookups();
    let out = rig.send("refused-3").await;
    assert_eq!(out["success"], false, "{out}");
    assert_eq!(peer.sent(), 1, "nothing more is sent to it");
    assert_eq!(peer.lookups(), after_two, "the miss is remembered");
}

/// The second try failing leaves the message where it went before: an agent defined here is held.
#[tokio::test]
async fn when_the_second_try_fails_too_the_message_is_held_as_before() {
    let rig = rig();
    let mut def = crate::backend::storage::agents::test_agent_def("uid-held", &rig.target, "claude", "host", 1, "");
    def.slug = rig.target.clone();
    rig.state.mstore.agent_def_insert(&mut def).unwrap();
    let mut old = Machine::start("k").await;
    rig.sees(&[old.announced("k", &rig.install)]);
    rig.remembers_what_it_sees().await;

    let mut new = Machine::start("k2").await;
    old.shut_down().await;
    new.shut_down().await;
    rig.sees(&[new.announced("k2", &rig.install)]);
    let out = rig.send("held").await;
    assert_eq!(out["held"], true, "{out}");
}

impl Rig {
    /// A message that asks for a release, from an agent here: only such a send asks a peer which message version it
    /// speaks, and it goes only as an envelope. Sent through the forwarding tiers alone, with its words already attested.
    async fn ask_for_a_release(&self, id: &str) -> Value {
        let mut def = crate::backend::storage::agents::test_agent_def("uid-asker", "asker", "claude", "agent", 1, "");
        def.slug = "asker".into();
        self.state.mstore.agent_def_insert(&mut def).unwrap();
        let mut req = InjectionRequest {
            target_agent: self.target.clone(),
            source_agent: Some("asker".into()),
            message: "release it".into(),
            request_id: Some(id.into()),
            delivery_tier: Some("host".into()),
            terms: Some(Box::new(agentmux_common::message_terms::MessageTerms { action: Some("release".into()), ..Default::default() })),
            v2: Some(crate::backend::jekt_v2::Delivery { kind: "work", reply: "optional", priority: "normal", expires: None, due: None, quote: None, service: None, order: None, chain: None }),
            ..Default::default()
        };
        let none_here = crate::backend::reactive::types::InjectionResponse { success: false, request_id: id.into(), block_id: None, error: Some(format!("agent not found: {}", self.target)), timestamp: 0, effective_tier: None, requires_stop: None, channel_verified: None, deferred: None };
        let mut replay = replay::reserve(&mut req, 0);
        let tiers = forward_tiers::Tiers::new(&self.state, FullAuthKey, "uid-asker", &req, &none_here);
        tiers.run(&mut replay).await.unwrap_or_default()
    }
}

#[tokio::test]
async fn a_sensitive_action_looks_the_agent_up_again_when_nothing_listens_at_the_old_port() {
    let rig = rig();
    let mut old = Machine::start("before").await;
    rig.sees(&[old.announced("before", &rig.install)]);
    rig.remembers_what_it_sees().await;

    let new = Machine::start("after").await;
    old.shut_down().await;
    rig.sees(&[new.announced("after", &rig.install)]);
    let out = rig.ask_for_a_release("action-port").await;
    // The new start was asked, and says it takes words only: nothing is sent to it.
    assert!(new.lookups() >= 1, "{out}");
    assert_eq!((new.sent(), out["success"].as_bool()), (0, Some(false)), "{out}");
}

#[tokio::test]
async fn a_sensitive_action_looks_the_agent_up_again_when_the_old_key_is_refused() {
    let rig = rig();
    let peer = Machine::start("before").await;
    rig.sees(&[peer.announced("before", &rig.install)]);
    rig.remembers_what_it_sees().await;

    peer.restarts_in_place("after");
    rig.sees(&[peer.announced("after", &rig.install)]);
    let before = peer.lookups();
    let out = rig.ask_for_a_release("action-key").await;
    // Asked with the old key, looked up, and asked with the new one.
    assert!(peer.lookups() - before >= 2, "{} lookups: {out}", peer.lookups() - before);
    assert_eq!(peer.sent(), 0, "{out}");
}

/// The same setup holds a plain message (`when_the_second_try_fails_too_the_message_is_held_as_before`): an action is
/// refused there instead, and nothing is kept to go later without its words.
#[tokio::test]
async fn a_sensitive_action_whose_second_try_fails_too_is_refused_and_not_held() {
    let rig = rig();
    let mut def = crate::backend::storage::agents::test_agent_def("uid-held", &rig.target, "claude", "host", 1, "");
    def.slug = rig.target.clone();
    rig.state.mstore.agent_def_insert(&mut def).unwrap();
    let mut old = Machine::start("k").await;
    rig.sees(&[old.announced("k", &rig.install)]);
    rig.remembers_what_it_sees().await;

    let mut new = Machine::start("k2").await;
    old.shut_down().await;
    new.shut_down().await;
    rig.sees(&[new.announced("k2", &rig.install)]);
    let out = rig.ask_for_a_release("action-held").await;
    assert_eq!((out["success"].as_bool(), out["refused"].as_bool()), (Some(false), Some(true)), "{out}");
    assert_ne!(out["held"], true, "{out}");
    assert!(out["error"].as_str().unwrap_or("").contains("is not kept for later"), "{out}");
}

#[tokio::test]
async fn a_machine_that_was_not_reached_is_not_said_to_take_words_only() {
    let rig = rig();
    let mut gone = Machine::start("k").await;
    rig.sees(&[gone.announced("k", &rig.install)]);
    rig.remembers_what_it_sees().await;
    gone.shut_down().await;

    let out = rig.ask_for_a_release("action-gone").await;
    assert!(!out["error"].as_str().unwrap_or("").contains("version 1 words"), "{out}");
    assert_ne!(out["held"], true, "an action is not kept for later: {out}");
}
