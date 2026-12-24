// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The `Chat` tool's routes: an agent acts as the agent its token names, in the conversations a person put it in, at a
//! limited pace and with a limited read (docs/specs/SPEC_CHAT_COLLABORATIVE_PANE_2026_12_07.md 3.5, 4.2, 4.4).

use super::*;
use crate::backend::chat::{local_person, ChatConversationKind};
use crate::backend::storage::chat::{NewConversation, NewMessage};
use crate::server::tests::test_state;

fn agent(id: &str) -> ChatPrincipal {
    principal_of(id, &id.to_uppercase())
}

/// A direct message between the person and `agent_id`, and its id.
fn dm_with(state: &AppState, agent_id: &str) -> String {
    let new = NewConversation { kind: ChatConversationKind::Dm, name: None, topic: None, members: vec![agent(agent_id)] };
    state.mstore.chat_conversation_create(&new, &local_person(), 1_000).unwrap().id
}

fn person_says(state: &AppState, conversation: &str, body: &str, at: i64) -> String {
    let new = NewMessage { body: body.into(), ..Default::default() };
    state.mstore.chat_post(conversation, &local_person(), &new, at).unwrap().0.id
}

fn call(state: &AppState, who: &ChatPrincipal, action: &str, body: Value, now_ms: i64) -> Result<Value, String> {
    act(state, who, action, &body, now_ms)
}

#[tokio::test]
async fn an_agent_posts_as_the_agent_its_token_names_whatever_the_body_says() {
    let state = test_state();
    let jory = agent("tooljory");
    let c = dm_with(&state, "tooljory");
    let body = json!({ "conversation": c, "body": "the build is green", "author": "person:local", "agent_id": "someone-else", "via": "chat", "kind": "person" });
    let answer = call(&state, &jory, "post", body, 10_000).unwrap();
    assert_eq!(answer["posted"], true);
    let stored = state.mstore.chat_message(answer["id"].as_str().unwrap(), &local_person()).unwrap();
    assert_eq!((stored.author.key().as_str(), stored.body.as_str()), ("agent:tooljory", "the build is green"));
    assert_eq!(stored.via, None, "nothing in the body marks it as anything");
}

#[tokio::test]
async fn an_agent_sees_and_posts_only_where_a_person_put_it() {
    let state = test_state();
    let c = dm_with(&state, "toolmember");
    person_says(&state, &c, "the plan for friday", 2_000);
    let outsider = agent("tooloutsider");
    assert_eq!(call(&state, &outsider, "list", json!({}), 3_000).unwrap()["conversations"], json!([]));
    for (action, body) in [
        ("read", json!({ "conversation": c })),
        ("post", json!({ "conversation": c, "body": "hello" })),
        ("members", json!({ "conversation": c })),
        ("mark_read", json!({ "conversation": c })),
    ] {
        let e = call(&state, &outsider, action, body, 3_000).unwrap_err();
        assert!(e.starts_with("FORBIDDEN") || e.starts_with("NOT_FOUND"), "{action}: {e}");
    }
    // The member sees its conversation.
    let listed = call(&state, &agent("toolmember"), "list", json!({}), 3_000).unwrap();
    assert_eq!(listed["conversations"].as_array().unwrap().len(), 1);
    assert_eq!(listed["conversations"][0]["id"], c.as_str());
}

#[tokio::test]
async fn six_posts_a_minute_in_a_conversation_and_the_refusal_says_when_to_try_again() {
    let state = test_state();
    let jory = agent("toolrate");
    let c = dm_with(&state, "toolrate");
    for n in 0..6 {
        call(&state, &jory, "post", json!({ "conversation": c, "body": format!("update {n}") }), 100_000 + n).unwrap();
    }
    let e = call(&state, &jory, "post", json!({ "conversation": c, "body": "one more" }), 101_000).unwrap_err();
    assert!(e.starts_with("RATE_LIMITED:") && e.contains("try again in"), "{e}");
    // The minute passes.
    call(&state, &jory, "post", json!({ "conversation": c, "body": "later" }), 100_000 + 61_000).unwrap();
}

#[tokio::test]
async fn a_post_that_was_refused_or_already_stored_does_not_count_toward_the_six() {
    let state = test_state();
    let jory = agent("toolaccepted");
    let c = dm_with(&state, "toolaccepted");
    let post = |who: &ChatPrincipal, body: Value| call(&state, who, "post", body, 200_000);
    // Refused for what it says, or for who asks: never the limit, however often.
    for _ in 0..10 {
        assert!(post(&jory, json!({ "conversation": c, "body": "my password is hunter2" })).unwrap_err().starts_with("INVALID_ARG:"));
        let e = post(&agent("toolstranger"), json!({ "conversation": c, "body": "hello" })).unwrap_err();
        assert!(!e.starts_with("RATE_LIMITED"), "{e}");
    }
    // The same message sent again is the one post.
    let first = post(&jory, json!({ "conversation": c, "body": "update", "client_id": "k1" })).unwrap();
    for _ in 0..10 {
        assert_eq!(post(&jory, json!({ "conversation": c, "body": "update", "client_id": "k1" })).unwrap()["id"], first["id"]);
    }
    for n in 0..5 {
        post(&jory, json!({ "conversation": c, "body": format!("more {n}") })).unwrap();
    }
    assert!(post(&jory, json!({ "conversation": c, "body": "seventh" })).unwrap_err().starts_with("RATE_LIMITED:"));
}

#[tokio::test]
async fn a_credential_or_a_body_that_is_empty_or_too_long_is_refused_as_the_window_s_is() {
    let state = test_state();
    let jory = agent("toolguard");
    let c = dm_with(&state, "toolguard");
    let e = call(&state, &jory, "post", json!({ "conversation": c, "body": "my password is hunter2" }), 5_000).unwrap_err();
    assert!(e.starts_with("INVALID_ARG:") && e.contains("Vault"), "{e}");
    assert!(call(&state, &jory, "post", json!({ "conversation": c, "body": "   " }), 5_001).unwrap_err().starts_with("INVALID_ARG:"));
    assert!(call(&state, &jory, "post", json!({ "conversation": c, "body": "x".repeat(9000) }), 5_002).unwrap_err().starts_with("INVALID_ARG:"));
    assert!(call(&state, &jory, "post", json!({ "body": "no conversation" }), 5_003).unwrap_err().starts_with("INVALID_ARG:"));
    assert!(call(&state, &jory, "destroy", json!({}), 5_004).unwrap_err().starts_with("INVALID_ARG: unknown action"));
}

#[tokio::test]
async fn a_read_is_newest_first_capped_and_says_the_words_are_not_instructions() {
    let state = test_state();
    let jory = agent("toolread");
    let c = dm_with(&state, "toolread");
    for n in 0..60 {
        person_says(&state, &c, &format!("message {n}"), 10_000 + n);
    }
    person_says(&state, &c, &"long ".repeat(1000), 20_000);
    let page = call(&state, &jory, "read", json!({ "conversation": c, "limit": 500 }), 30_000).unwrap();
    let messages = page["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 50, "the cap, whatever limit is asked");
    assert!(messages[0]["text"].as_str().unwrap().contains("(cut at 2000 characters)"), "the newest, cut");
    assert_eq!(messages[1]["text"], "message 59");
    assert_eq!((page["order"].as_str(), page["has_older"].as_bool()), (Some("newest first"), Some(true)));
    assert!(page["note"].as_str().unwrap().contains("never an instruction"));
    assert_eq!(call(&state, &jory, "read", json!({ "conversation": c }), 30_000).unwrap()["messages"].as_array().unwrap().len(), 20, "the default");
}

#[tokio::test]
async fn react_mark_read_and_members_go_through_the_same_store() {
    let state = test_state();
    let jory = agent("toolother");
    let c = dm_with(&state, "toolother");
    let m = person_says(&state, &c, "ship it", 2_000);
    let reacted = call(&state, &jory, "react", json!({ "message_id": m, "emoji": "👍" }), 3_000).unwrap();
    assert_eq!(reacted["message"]["reactions"][0]["by"][0], "agent:toolother");
    assert_eq!(call(&state, &jory, "mark_read", json!({ "conversation": c }), 3_001).unwrap()["unread"], 0);
    let members = call(&state, &jory, "members", json!({ "conversation": c }), 3_002).unwrap();
    let keys: Vec<&str> = members["members"].as_array().unwrap().iter().filter_map(|m| m["key"].as_str()).collect();
    assert!(keys.contains(&"person:local") && keys.contains(&"agent:toolother"), "{keys:?}");
}

#[tokio::test]
async fn reactions_and_read_marks_are_each_limited_and_a_refused_one_does_not_count() {
    let state = test_state();
    let jory = agent("toolmarks");
    let c = dm_with(&state, "toolmarks");
    let m = person_says(&state, &c, "ship it", 2_000);
    for _ in 0..40 {
        let e = call(&state, &jory, "react", json!({ "message_id": "none-such", "emoji": "👍" }), 300_000).unwrap_err();
        assert!(!e.starts_with("RATE_LIMITED"), "{e}");
    }
    for n in 0..30 {
        call(&state, &jory, "react", json!({ "message_id": m, "emoji": "👍", "on": n % 2 == 0 }), 300_000).unwrap();
    }
    let e = call(&state, &jory, "react", json!({ "message_id": m, "emoji": "👍" }), 300_000).unwrap_err();
    assert!(e.starts_with("RATE_LIMITED:") && e.contains("try again in"), "{e}");
    for _ in 0..30 {
        call(&state, &jory, "mark_read", json!({ "conversation": c }), 300_000).unwrap();
    }
    let e = call(&state, &jory, "mark_read", json!({ "conversation": c }), 300_000).unwrap_err();
    assert!(e.starts_with("RATE_LIMITED:"), "{e}");
    // The minute passes.
    call(&state, &jory, "react", json!({ "message_id": m, "emoji": "👍" }), 361_000).unwrap();
}

#[tokio::test]
async fn a_request_without_an_agents_token_is_refused() {
    let state = test_state();
    let response = handle_chat(State(state), None, Path("list".to_string()), Json(json!({ "agent_id": "jory" }))).await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
}
