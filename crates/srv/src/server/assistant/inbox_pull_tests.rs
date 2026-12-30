// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The leader's answers in an assistant's inbox, through the real pull and post path: a stand-in for AgentMux Cloud hands
//! out a `Message inbox` call, the pull loop runs it through the gate and posts the answer, and the stand-in accepts or
//! refuses that post. What leaves the inbox follows from what was accepted.

use std::sync::{Arc, Mutex};

use axum::extract::State;
use axum::http::{Method, StatusCode, Uri};
use serde_json::{json, Value};

use super::super::pull::answer_waiting;
use super::*;
use crate::server::tests::test_state;

#[derive(Default)]
struct Relay {
    connection: String,
    pulls: usize,
    /// How many of the next replies are refused.
    refuse: usize,
    /// Each reply posted: whether it was accepted, and the text of the messages it carried.
    replies: Vec<(bool, Vec<String>)>,
}

async fn serve(State(relay): State<Arc<Mutex<Relay>>>, method: Method, uri: Uri, body: String) -> (StatusCode, String) {
    let mut relay = relay.lock().unwrap();
    if method == Method::GET && uri.path() == "/api/assistant/v1/calls" {
        relay.pulls += 1;
        let call = json!({ "id": format!("call_{}", relay.pulls), "connection": { "id": relay.connection }, "tool": "Message", "arguments": { "action": "inbox" } });
        return (StatusCode::OK, json!({ "calls": [call] }).to_string());
    }
    if method == Method::POST && uri.path().ends_with("/result") {
        let sent: Value = serde_json::from_str(&body).unwrap();
        assert!(sent.get("isError").is_none(), "the inbox call was refused: {sent}");
        let answer: Value = serde_json::from_str(sent["content"][0]["text"].as_str().unwrap()).unwrap();
        let carried = answer["messages"].as_array().unwrap().iter().map(|m| m["text"].as_str().unwrap().to_string()).collect();
        let accepted = relay.refuse == 0;
        relay.refuse = relay.refuse.saturating_sub(1);
        relay.replies.push((accepted, carried));
        return (if accepted { StatusCode::OK } else { StatusCode::INTERNAL_SERVER_ERROR }, String::new());
    }
    (StatusCode::NOT_FOUND, String::new())
}

/// One computer with one connection, and the stand-in it pulls from.
struct Desk {
    state: AppState,
    base: String,
    relay: Arc<Mutex<Relay>>,
    entry: Entry,
}

impl Desk {
    async fn new() -> Desk {
        // An id of its own: the tests of one process share the inbox file.
        let id = format!("conn_{}", uuid::Uuid::new_v4().simple());
        let relay = Arc::new(Mutex::new(Relay { connection: id.clone(), ..Relay::default() }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let app = axum::Router::new().fallback(serve).with_state(relay.clone());
        tokio::spawn(async move { axum::serve(listener, app).await.ok() });
        let entry = Entry {
            id,
            name: "Claude".into(),
            vendor: "claude".into(),
            scopes: vec!["message:leader".into()],
            status: "active".into(),
            created_at: 0,
            last_used_at: None,
            paused_for: None,
            paused_until: None,
            home: None,
            expires_at: None,
        };
        Desk { state: test_state(), base, relay, entry }
    }

    /// The leader's answer, put where `Message send` to the connection puts it.
    fn leader_answers(&self, text: &str, after: i64) {
        assert!(put_in_inbox(&self.entry.id, text, agentmux_common::time::now_ms() + after));
    }

    fn refuse_next_reply(&self) {
        self.relay.lock().unwrap().refuse = 1;
    }

    /// One round of the pull loop: what its reply carried, and whether the reply was accepted.
    async fn pull(&self) -> (bool, Vec<String>) {
        let before = self.relay.lock().unwrap().replies.len();
        answer_waiting(&self.state, &self.base, "test-token", std::slice::from_ref(&self.entry), &mut None).await;
        let relay = self.relay.lock().unwrap();
        assert_eq!(relay.replies.len(), before + 1, "one call, one reply");
        relay.replies[before].clone()
    }
}

fn texts(all: &[&str]) -> Vec<String> {
    all.iter().map(|t| t.to_string()).collect()
}

#[tokio::test]
async fn an_answer_whose_reply_was_accepted_is_read_once_and_not_again() {
    let desk = Desk::new().await;
    desk.leader_answers("done", 0);
    assert_eq!(desk.pull().await, (true, texts(&["done"])));
    assert_eq!(desk.pull().await, (true, texts(&[])));
}

#[tokio::test]
async fn an_answer_whose_reply_failed_is_there_at_the_next_read() {
    let desk = Desk::new().await;
    desk.leader_answers("kept", 0);
    desk.refuse_next_reply();
    assert_eq!(desk.pull().await, (false, texts(&["kept"])));
    assert_eq!(desk.pull().await, (true, texts(&["kept"])), "the reply failed: it is still there");
    assert_eq!(desk.pull().await, (true, texts(&[])));
}

#[tokio::test]
async fn more_answers_than_one_reply_carries_arrive_oldest_first_and_each_once() {
    let desk = Desk::new().await;
    let sent: Vec<String> = (0..20).map(|i| format!("{i:02}{}", "x".repeat(MAX_TEXT - 2))).collect();
    for (i, text) in sent.iter().enumerate() {
        desk.leader_answers(text, i as i64);
    }
    let (mut arrived, mut replies) = (Vec::new(), 0);
    for read in 0..sent.len() + 2 {
        // The second reply does not arrive: what it carried comes again, in its place.
        if read == 1 {
            desk.refuse_next_reply();
        }
        let (accepted, carried) = desk.pull().await;
        if !accepted {
            continue;
        }
        if carried.is_empty() {
            break;
        }
        replies += 1;
        arrived.extend(carried);
    }
    assert!(replies > 1, "eighty thousand characters are more than one reply");
    let order = |all: &[String]| all.iter().map(|t| t[..2].to_string()).collect::<Vec<_>>();
    assert_eq!(order(&arrived), order(&sent), "each once, oldest first");
    assert_eq!(arrived, sent, "and whole");
}
