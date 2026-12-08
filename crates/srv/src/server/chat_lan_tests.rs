// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! What a peer may do to the conversations here (`chat_lan.rs`): who speaks, to what, and from which machine.

use super::*;
use crate::backend::storage::chat::NewConversation;
use crate::backend::storage::wan_identity::pairings::Made;

const ME: &str = "acct:me";

fn peer(install: &str, person: &str, name: &str) -> Pairing {
    Pairing {
        install_id: install.into(),
        public_key: String::new(),
        host_hint: "peer".into(),
        person_id: person.into(),
        person_name: name.into(),
        nickname: String::new(),
        relation: Relation::Other,
        made: Made::Code,
        paired_at: 1,
        last_seen_at: 1,
        seal: String::new(),
    }
}

fn message(id: &str, conversation: &str, author: &str, body: &str) -> WireMessage {
    WireMessage { id: id.into(), conversation: conversation.into(), author: author.into(), author_name: String::new(), body: body.into(), reply_to: None, created: 10, mentions: vec![] }
}

fn principal(id: &str) -> ChatPrincipal {
    ChatPrincipal { kind: ChatPrincipalKind::Person, id: id.into(), name: id.into() }
}

fn started_here(state: &AppState) -> String {
    let new = NewConversation { kind: ChatConversationKind::Group, name: None, topic: None, members: vec![principal("loc_bob"), principal("loc_cy")] };
    state.mstore.chat_conversation_create(&new, &local_person(), 1).unwrap().id
}

fn copy_of(state: &AppState, id: &str, home: &str) {
    let members = vec![(principal("loc_bob"), ChatRole::Member), (local_person(), ChatRole::Member), (principal("loc_cy"), ChatRole::Member)];
    let mirror = Mirror { id: id.into(), kind: ChatConversationKind::Group, name: String::new(), topic: String::new(), created: 5, members };
    state.mstore.chat_mirror_conversation(&mirror, home, &local_person(), 5).unwrap();
}

#[tokio::test]
async fn a_post_to_the_home_is_by_the_person_the_pairing_names_whatever_the_payload_says() {
    let state = crate::server::tests::test_state();
    let id = started_here(&state);
    let bob = peer("install-bob", "loc:bob", "Bob");
    let ids = ids_of(ME, &bob);
    let op = WireOp::Post { v: WIRE_VERSION, message: message("01-BOB-1", &id, "loc:cy", "hello") };
    apply(&state, &bob, &ids, op.clone()).unwrap();
    let stored = state.mstore.chat_message("01-BOB-1", &local_person()).unwrap();
    assert_eq!(stored.author.key(), "person:loc_bob", "the payload named Cy; the pairing says Bob");
    // A retry stores nothing twice.
    apply(&state, &bob, &ids, op).unwrap();
    assert_eq!(state.mstore.chat_read(&id, &local_person(), None, None, None).unwrap().messages.len(), 1);
}

#[tokio::test]
async fn a_peer_posts_only_to_a_conversation_it_is_in_and_this_machine_keeps() {
    let state = crate::server::tests::test_state();
    let id = started_here(&state);
    let eve = peer("install-eve", "loc:eve", "Eve");
    let post = WireOp::Post { v: WIRE_VERSION, message: message("01-EVE-1", &id, "loc:eve", "let me in") };
    assert_eq!(apply(&state, &eve, &ids_of(ME, &eve), post).unwrap_err(), ChatError::NotMember);
    // A copy of another machine's conversation is not posted to here, even by a member.
    copy_of(&state, "COPY1", "install-home");
    let bob = peer("install-bob", "loc:bob", "Bob");
    let op = WireOp::Post { v: WIRE_VERSION, message: message("01-BOB-2", "COPY1", "loc:bob", "x") };
    assert!(matches!(apply(&state, &bob, &ids_of(ME, &bob), op), Err(ChatError::Forbidden(_))));
    // A system conversation is nobody's to post in from another machine.
    let system = state.mstore.chat_system_ensure("feed:system", "System", 0, 1).unwrap();
    let op = WireOp::Post { v: WIRE_VERSION, message: message("01-BOB-3", &system, "loc:bob", "x") };
    assert!(apply(&state, &bob, &ids_of(ME, &bob), op).is_err());
}

#[tokio::test]
async fn only_the_home_tells_a_copy_about_messages_and_cannot_write_as_the_local_person() {
    let state = crate::server::tests::test_state();
    copy_of(&state, "COPY1", "install-bob");
    let bob = peer("install-bob", "loc:bob", "Bob");
    let ids = ids_of(ME, &bob);
    let from_cy = WireOp::Msg { v: WIRE_VERSION, message: message("01-CY-1", "COPY1", "loc:cy", "hi all") };
    apply(&state, &bob, &ids, from_cy.clone()).unwrap();
    assert_eq!(state.mstore.chat_message("01-CY-1", &local_person()).unwrap().author.key(), "person:loc_cy");
    // Another machine that is not the home of that copy says nothing about it.
    let eve = peer("install-eve", "loc:eve", "Eve");
    assert!(matches!(apply(&state, &eve, &ids_of(ME, &eve), from_cy), Err(ChatError::Forbidden(_))));
    // The home cannot invent a message of mine.
    let forged = WireOp::Msg { v: WIRE_VERSION, message: message("01-ME-1", "COPY1", ME, "I agree to everything") };
    assert!(matches!(apply(&state, &bob, &ids, forged), Err(ChatError::Forbidden(_))));
    assert!(state.mstore.chat_message("01-ME-1", &local_person()).is_err());
    // A message of mine that the home hands back is delivered.
    let own = NewMessage { body: "ok".into(), id: Some("01-ME-2".into()), sending: true, ..Default::default() };
    let (mine, _) = state.mstore.chat_post("COPY1", &local_person(), &own, 20).unwrap();
    apply(&state, &bob, &ids, WireOp::Msg { v: WIRE_VERSION, message: message(&mine.id, "COPY1", ME, "ok") }).unwrap();
    assert_eq!(state.mstore.chat_message(&mine.id, &local_person()).unwrap().state, ChatMessageState::Delivered);
}

#[tokio::test]
async fn a_conversation_comes_from_its_home_and_goes_when_the_person_is_not_listed() {
    let state = crate::server::tests::test_state();
    let bob = peer("install-bob", "loc:bob", "Bob");
    let ids = ids_of(ME, &bob);
    let conv = |members: Vec<WireMember>| WireOp::Conv {
        v: WIRE_VERSION,
        conversation: WireConversation { id: "G1".into(), kind: ChatConversationKind::Group, name: "Crew".into(), topic: String::new(), created: 5, members },
    };
    let member = |person: &str| WireMember { person: person.into(), name: person.into(), owner: false };
    apply(&state, &bob, &ids, conv(vec![member("loc:bob"), member(ME), member("loc:cy")])).unwrap();
    assert_eq!(state.mstore.chat_home("G1").unwrap().as_deref(), Some("install-bob"));
    let listed = state.mstore.chat_conversation_for("G1", &local_person()).unwrap();
    assert!(listed.members.iter().any(|m| m.principal.key() == "person:loc_bob") && listed.members.iter().any(|m| m.principal.key() == "person:local"));
    // Another machine cannot take it over.
    let eve = peer("install-eve", "loc:eve", "Eve");
    assert!(matches!(apply(&state, &eve, &ids_of(ME, &eve), conv(vec![member("loc:eve"), member(ME)])), Err(ChatError::Forbidden(_))));
    // Taken out: the copy goes.
    apply(&state, &bob, &ids, conv(vec![member("loc:bob"), member("loc:cy")])).unwrap();
    assert!(state.mstore.chat_conversation_for("G1", &local_person()).is_err());
}

#[tokio::test]
async fn a_person_of_another_machine_is_a_member_only_when_paired_by_a_code() {
    let state = crate::server::tests::test_state();
    // No pairing: refused, with a sentence to read; local people need nothing.
    assert!(matches!(members_reachable(&state, &[principal("loc_bob")]), Err(ChatError::Forbidden(why)) if why.contains("paired")));
    assert!(members_reachable(&state, &[principal("someone"), local_person()]).is_ok());
}

fn post_cmd(conversation: &str, body: &str) -> crate::backend::chat::CommandChatPostData {
    crate::backend::chat::CommandChatPostData { conversation: conversation.into(), body: body.into(), reply_to: None, client_id: None, mentions: vec![], attachments: vec![] }
}

#[tokio::test]
async fn a_message_that_cannot_reach_its_home_at_all_fails_at_once_and_is_not_left_sending() {
    let state = crate::server::tests::test_state();
    copy_of(&state, "COPY1", "install-home");
    let handle = crate::server::chat_handlers::ChatHandle::new(&state);
    let message = handle.post(&local_person(), crate::backend::chat::bridge::Sender::LocalPerson, post_cmd("COPY1", "anyone there?"), (Vec::new(), Vec::new())).unwrap();
    assert_eq!(message.state, ChatMessageState::Sending);
    // This machine has no pairing with the home (and no identity here at all): nothing would ever settle it, so it fails.
    let mut state_now = ChatMessageState::Sending;
    for _ in 0..40 {
        state_now = state.mstore.chat_message(&message.id, &local_person()).unwrap().state;
        if state_now != ChatMessageState::Sending {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(state_now, ChatMessageState::Failed);
}

#[tokio::test]
async fn files_are_refused_in_a_conversation_another_machine_has_a_part_in() {
    let state = crate::server::tests::test_state();
    copy_of(&state, "COPY1", "install-home");
    let handle = crate::server::chat_handlers::ChatHandle::new(&state);
    let cmd = post_cmd("COPY1", "here is the file");
    let files = vec![crate::backend::chat::ChatAttachmentRef { hash: "abc123".into(), name: "a.txt".into() }];
    assert!(matches!(handle.post(&local_person(), crate::backend::chat::bridge::Sender::LocalPerson, cmd, (files, Vec::new())), Err(ChatError::Forbidden(why)) if why.contains("files")));
}

#[tokio::test]
async fn every_message_waiting_for_a_peer_that_does_not_answer_is_held_not_only_the_first() {
    let state = crate::server::tests::test_state();
    copy_of(&state, "COPY1", "install-home");
    let mut waiting = Vec::new();
    for (i, id) in ["01-ME-A", "01-ME-B"].iter().enumerate() {
        let new = NewMessage { body: format!("m{i}"), id: Some((*id).into()), sending: true, ..Default::default() };
        state.mstore.chat_post("COPY1", &local_person(), &new, 20 + i as i64).unwrap();
        state.mstore.chat_outbox_add("install-home", "{}", Some(id), 30).unwrap();
        waiting.push(*id);
    }
    held_behind(&state, &state.mstore.chat_outbox_for("install-home", 10).unwrap());
    for id in waiting {
        assert_eq!(state.mstore.chat_message(id, &local_person()).unwrap().state, ChatMessageState::Held, "{id}");
    }
    assert!(state.mstore.chat_outbox_for("install-home", 10).unwrap().iter().all(|r| r.tries == 1));
}

#[tokio::test]
async fn the_others_can_be_told_who_is_in_a_conversation_after_the_local_person_left_it() {
    let state = crate::server::tests::test_state();
    let id = started_here(&state);
    state.mstore.chat_remove_member(&id, &local_person(), "person:local").unwrap();
    assert!(state.mstore.chat_conversation_for(&id, &local_person()).is_err());
    let seen = state.mstore.chat_conversation_any(&id).unwrap();
    assert!(seen.members.iter().all(|m| m.principal.key() != "person:local") && seen.members.len() == 2);
}
