// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Characterisation of `run_session` against a fake Gateway on a local socket.

use std::future::Future;
use std::time::Duration;

use serde_json::{json, Value};
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::WebSocketStream;

use super::*;

type Server = WebSocketStream<TcpStream>;

/// Starts a fake Gateway that runs `script` on the first connection; returns its `ws://` address.
async fn serve<F, Fut>(script: F) -> String
where
    F: FnOnce(Server) -> Fut + Send + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let (sock, _) = listener.accept().await.unwrap();
        let ws = tokio_tungstenite::accept_async(sock).await.unwrap();
        script(ws).await;
    });
    url
}

fn text(v: Value) -> Message {
    Message::Text(v.to_string().into())
}

fn hello(interval_ms: u64) -> Message {
    text(json!({"op": 10, "d": {"heartbeat_interval": interval_ms}}))
}

fn ready(session_id: &str) -> Message {
    text(json!({"op": 0, "s": 1, "t": "READY", "d": {
        "session_id": session_id,
        "resume_gateway_url": "wss://resume.example",
        "user": {"id": "1", "username": "bot", "bot": true},
    }}))
}

fn dispatch(event: &str, seq: u64) -> Message {
    text(json!({"op": 0, "s": seq, "t": event, "d": {}}))
}

async fn next_json(ws: &mut Server) -> Value {
    loop {
        match ws.next().await.expect("client closed").expect("ws error") {
            Message::Text(t) => return serde_json::from_str(&t.to_string()).unwrap(),
            _ => continue,
        }
    }
}

/// Reads until the client closes (a Close frame, the end, or an error).
async fn drain(ws: &mut Server) -> bool {
    let mut saw_close = false;
    while let Some(Ok(m)) = ws.next().await {
        if matches!(m, Message::Close(_)) {
            saw_close = true;
        }
    }
    saw_close
}

async fn run(
    url: &str,
    resume: Option<Session>,
) -> (Result<Option<Session>, String>, Arc<Mutex<BridgeHealth>>) {
    let health = Arc::new(Mutex::new(BridgeHealth::connecting("discord")));
    let (tx, mut rx) = mpsc::unbounded_channel::<OutboundMsg>();
    let http = reqwest::Client::new();
    let result = tokio::time::timeout(
        Duration::from_secs(10),
        run_session("tok", "chan", &None, url, &http, &mut rx, &health, resume),
    )
    .await
    .expect("run_session did not return");
    drop(tx);
    (result, health)
}

fn session(id: &str, seq: u64) -> Session {
    Session { session_id: id.into(), resume_url: "wss://old.example".into(), last_seq: seq }
}

#[tokio::test]
async fn a_fresh_session_identifies_and_keeps_the_highest_sequence_it_sees() {
    let url = serve(|mut ws| async move {
        ws.send(hello(60_000)).await.unwrap();
        let id = next_json(&mut ws).await;
        assert_eq!(id["op"], 2);
        assert_eq!(id["d"]["token"], "tok");
        assert_eq!(id["d"]["intents"], INTENTS);
        assert_eq!(id["d"]["properties"]["browser"], "agentmux");
        assert_eq!(id["d"]["properties"]["device"], "agentmux");
        ws.send(ready("sess-1")).await.unwrap();
        ws.send(dispatch("OTHER", 5)).await.unwrap();
        ws.send(dispatch("OTHER", 3)).await.unwrap();
        ws.send(text(json!({"op": 7, "d": null}))).await.unwrap();
        assert!(drain(&mut ws).await);
    })
    .await;
    let (result, health) = run(&url, None).await;
    let s = result.unwrap().expect("a reconnect keeps the session");
    assert_eq!((s.session_id.as_str(), s.resume_url.as_str()), ("sess-1", "wss://resume.example"));
    // READY's own sequence is not counted (the session did not exist yet); a lower one never lowers it.
    assert_eq!(s.last_seq, 5);
    assert_eq!(health.lock().unwrap().status, BridgeStatus::Connected);
}

#[tokio::test]
async fn a_known_session_resumes_instead_of_identifying() {
    let url = serve(|mut ws| async move {
        ws.send(hello(60_000)).await.unwrap();
        let r = next_json(&mut ws).await;
        assert_eq!(r["op"], 6);
        assert_eq!(r["d"]["token"], "tok");
        assert_eq!(r["d"]["session_id"], "old");
        assert_eq!(r["d"]["seq"], 42);
        ws.send(dispatch("RESUMED", 43)).await.unwrap();
        ws.send(Message::Close(None)).await.unwrap();
        drain(&mut ws).await;
    })
    .await;
    let (result, health) = run(&url, Some(session("old", 42))).await;
    let s = result.unwrap().expect("the resumed session is kept");
    assert_eq!((s.session_id.as_str(), s.last_seq), ("old", 43));
    assert_eq!(health.lock().unwrap().status, BridgeStatus::Connected);
}

#[tokio::test]
async fn invalid_session_keeps_the_session_only_when_resumable() {
    for resumable in [false, true] {
        let url = serve(move |mut ws| async move {
            ws.send(hello(60_000)).await.unwrap();
            next_json(&mut ws).await;
            ws.send(ready("sess-1")).await.unwrap();
            ws.send(text(json!({"op": 9, "d": resumable}))).await.unwrap();
            assert!(drain(&mut ws).await);
        })
        .await;
        let (result, _) = run(&url, None).await;
        assert_eq!(result.unwrap().is_some(), resumable, "resumable={resumable}");
    }
}

#[tokio::test]
async fn invalid_session_with_no_flag_is_not_resumable() {
    let url = serve(|mut ws| async move {
        ws.send(hello(60_000)).await.unwrap();
        next_json(&mut ws).await;
        ws.send(ready("sess-1")).await.unwrap();
        ws.send(text(json!({"op": 9}))).await.unwrap();
        drain(&mut ws).await;
    })
    .await;
    assert!(run(&url, None).await.0.unwrap().is_none());
}

#[tokio::test]
async fn a_heartbeat_request_is_answered_with_the_last_sequence() {
    let url = serve(|mut ws| async move {
        ws.send(hello(60_000)).await.unwrap();
        next_json(&mut ws).await;
        ws.send(text(json!({"op": 1, "d": null}))).await.unwrap();
        let first = next_json(&mut ws).await;
        assert_eq!((first["op"].clone(), first["d"].clone()), (json!(1), Value::Null));
        ws.send(ready("sess-1")).await.unwrap();
        ws.send(dispatch("OTHER", 9)).await.unwrap();
        ws.send(text(json!({"op": 1, "d": null}))).await.unwrap();
        let second = next_json(&mut ws).await;
        assert_eq!((second["op"].clone(), second["d"].clone()), (json!(1), json!(9)));
        ws.send(Message::Close(None)).await.unwrap();
        drain(&mut ws).await;
    })
    .await;
    assert!(run(&url, None).await.0.is_ok());
}

#[tokio::test]
async fn a_missed_heartbeat_ack_closes_the_connection_and_keeps_the_session() {
    let url = serve(|mut ws| async move {
        ws.send(hello(150)).await.unwrap();
        next_json(&mut ws).await;
        ws.send(ready("sess-1")).await.unwrap();
        ws.send(dispatch("OTHER", 9)).await.unwrap();
        let hb = next_json(&mut ws).await;
        assert_eq!((hb["op"].clone(), hb["d"].clone()), (json!(1), json!(9)));
        // no ACK: the next tick finds the connection a zombie
        assert!(drain(&mut ws).await, "the client sends a Close frame");
    })
    .await;
    let (result, _) = run(&url, None).await;
    assert_eq!(result.unwrap().expect("kept for RESUME").last_seq, 9);
}

#[tokio::test]
async fn acked_heartbeats_keep_the_connection_and_mark_it_healthy() {
    let url = serve(|mut ws| async move {
        ws.send(hello(60)).await.unwrap();
        next_json(&mut ws).await;
        for _ in 0..3 {
            let hb = next_json(&mut ws).await;
            assert_eq!(hb["op"], 1);
            ws.send(text(json!({"op": 11}))).await.unwrap();
        }
        ws.send(Message::Close(None)).await.unwrap();
        drain(&mut ws).await;
    })
    .await;
    let health = Arc::new(Mutex::new(BridgeHealth::connecting("discord")));
    health.lock().unwrap().error = Some("earlier failure".into());
    let (_tx, mut rx) = mpsc::unbounded_channel::<OutboundMsg>();
    let http = reqwest::Client::new();
    let result = run_session("tok", "chan", &None, &url, &http, &mut rx, &health, None).await;
    assert!(result.unwrap().is_none());
    let h = health.lock().unwrap();
    assert_eq!(h.status, BridgeStatus::Connected);
    assert!(h.error.is_none());
    assert!(h.last_event_at.is_some());
}

#[tokio::test]
async fn a_closed_outbound_queue_ends_the_session() {
    let url = serve(|mut ws| async move {
        ws.send(hello(60_000)).await.unwrap();
        drain(&mut ws).await;
    })
    .await;
    let health = Arc::new(Mutex::new(BridgeHealth::connecting("discord")));
    let (tx, mut rx) = mpsc::unbounded_channel::<OutboundMsg>();
    drop(tx);
    let http = reqwest::Client::new();
    let result = tokio::time::timeout(
        Duration::from_secs(10),
        run_session("tok", "chan", &None, &url, &http, &mut rx, &health, None),
    )
    .await
    .expect("run_session did not return");
    assert!(result.unwrap().is_none());
}

#[tokio::test]
async fn pings_are_answered_and_noise_is_skipped() {
    let url = serve(|mut ws| async move {
        ws.send(hello(60_000)).await.unwrap();
        next_json(&mut ws).await;
        ws.send(Message::Ping(b"x".to_vec().into())).await.unwrap();
        ws.send(Message::Text("not json".into())).await.unwrap();
        ws.send(Message::Binary(vec![1, 2, 3].into())).await.unwrap();
        ws.send(text(json!({"op": 99, "d": null}))).await.unwrap();
        let mut pong = None;
        while pong.is_none() {
            if let Message::Pong(p) = ws.next().await.unwrap().unwrap() {
                pong = Some(p);
            }
        }
        assert_eq!(&pong.unwrap()[..], b"x");
        ws.send(Message::Close(None)).await.unwrap();
        drain(&mut ws).await;
    })
    .await;
    assert!(run(&url, None).await.0.unwrap().is_none());
}

#[tokio::test]
async fn a_gateway_that_cannot_be_reached_is_an_error_naming_the_connect() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    drop(listener);
    let err = run(&url, None).await.0.err().expect("the connect fails");
    assert!(err.starts_with("ws connect: "), "{err}");
}

// A MESSAGE_CREATE only marks the connection as active when a person wrote it in the configured channel; a bot's,
// another channel's, one that doesn't parse and one with no data change nothing. With no target agent, nothing is
// injected.
#[test]
fn only_a_persons_message_in_the_configured_channel_marks_the_connection_active() {
    let message = |channel: &str, bot: Option<bool>| {
        json!({ "id": "m1", "channel_id": channel, "content": "hi", "author": { "id": "u1", "username": "alice", "bot": bot } })
    };
    let last_event = |data: Option<Value>| {
        let health = Arc::new(Mutex::new(BridgeHealth::connecting("discord")));
        handle_dispatch(Some("MESSAGE_CREATE"), data, "chan", &None, &mut None, &health);
        let at = health.lock().unwrap().last_event_at;
        at
    };
    assert!(last_event(Some(message("chan", Some(true)))).is_none(), "a bot's message");
    assert!(last_event(Some(message("elsewhere", None))).is_none(), "another channel");
    assert!(last_event(Some(json!({ "id": 7 }))).is_none(), "one that doesn't parse");
    assert!(last_event(None).is_none(), "no data");
    assert!(last_event(Some(message("chan", None))).is_some(), "a person's message in the channel");
}

// RESUMED says the connection is back: connected, with no error.
#[test]
fn resumed_marks_the_connection_connected_and_clears_its_error() {
    let health = Arc::new(Mutex::new(BridgeHealth::connecting("discord")));
    {
        let mut h = health.lock().unwrap();
        h.status = BridgeStatus::Error;
        h.error = Some("dropped".to_string());
    }
    handle_dispatch(Some("RESUMED"), None, "chan", &None, &mut None, &health);
    let h = health.lock().unwrap();
    assert!(matches!(h.status, BridgeStatus::Connected));
    assert!(h.error.is_none());
}
