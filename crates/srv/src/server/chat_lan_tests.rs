// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! What a peer may do to the conversations here (`chat_lan.rs`): who speaks, to what, and from which machine.

use super::*;
use crate::backend::chat::wire::WireChange;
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
    WireMessage { id: id.into(), conversation: conversation.into(), author: author.into(), author_name: String::new(), body: body.into(), reply_to: None, created: 10, mentions: vec![], files: vec![] }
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
async fn no_machine_hands_this_one_a_direct_message_to_keep_a_copy_of() {
    let state = crate::server::tests::test_state();
    let bob = peer("install-bob", "loc:bob", "Bob");
    let members = [ME, "loc:cy"].map(|p| WireMember { person: p.into(), name: p.into(), owner: false }).to_vec();
    let conversation = WireConversation { id: "D1".into(), kind: ChatConversationKind::Dm, name: String::new(), topic: String::new(), created: 5, members };
    let told = apply(&state, &bob, &ids_of(ME, &bob), WireOp::Conv { v: WIRE_VERSION, conversation });
    assert!(matches!(told, Err(ChatError::Forbidden(_))));
    let new = NewConversation { kind: ChatConversationKind::Dm, name: None, topic: None, members: vec![principal("loc_cy")] };
    let dm = state.mstore.chat_conversation_create(&new, &local_person(), 10).unwrap();
    assert_eq!(state.mstore.chat_home(&dm.id).unwrap(), None);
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
async fn files_over_the_lan_limits_are_refused_in_a_conversation_another_machine_has_a_part_in() {
    let state = crate::server::tests::test_state();
    copy_of(&state, "COPY1", "install-home");
    let handle = crate::server::chat_handlers::ChatHandle::new(&state);
    let hash = sha(7);
    let refs = vec![crate::backend::chat::ChatAttachmentRef { hash: hash.clone(), name: "a.bin".into() }];
    let details = |size: i64| vec![ChatAttachment { hash: hash.clone(), name: "a.bin".into(), mime: String::new(), size, kind: ChatAttachmentKind::File }];
    // Over what the LAN carries: refused, with the limit in the sentence, and nothing is stored.
    let big = handle.post(&local_person(), crate::backend::chat::bridge::Sender::LocalPerson, post_cmd("COPY1", "here is the file"), (refs.clone(), details(60 * 1024 * 1024)));
    assert!(matches!(big, Err(ChatError::Invalid(why)) if why.contains("limit")));
    // Within it: taken, and waits for the home like any message of this machine's in a copy.
    let message = handle.post(&local_person(), crate::backend::chat::bridge::Sender::LocalPerson, post_cmd("COPY1", "here is the file"), (refs, details(1_000))).unwrap();
    assert_eq!((message.attachments.len(), message.state), (1, ChatMessageState::Sending));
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

fn say(state: &AppState, conversation: &str, id: &str, body: &str, at: i64) {
    let new = NewMessage { body: body.into(), id: Some(id.into()), ..Default::default() };
    state.mstore.chat_post(conversation, &local_person(), &new, at).unwrap();
}

#[tokio::test]
async fn a_member_asks_the_home_what_it_missed_and_is_answered_as_the_member_only() {
    let state = crate::server::tests::test_state();
    let id = started_here(&state);
    say(&state, &id, "01-A", "one", 10);
    say(&state, &id, "01-B", "two", 20);
    say(&state, &id, "01-C", "three", 30);
    let bob = peer("install-bob", "loc:bob", "Bob");
    let ids = ids_of(ME, &bob);
    let all = serve_sync(&state, &bob, &ids, &id, None);
    assert!(all.ok);
    assert_eq!(all.messages.iter().map(|m| m.body.as_str()).collect::<Vec<_>>(), vec!["one", "two", "three"]);
    assert_eq!(all.messages[0].author, ME, "to Bob, the local person is named by the id he knows it by");
    let snapshot = all.conversation.expect("the conversation as it is now");
    assert!(snapshot.members.iter().any(|m| m.person == "loc:cy"));
    // After the newest it has, only what came later.
    let later = serve_sync(&state, &bob, &ids, &id, Some("01-B"));
    assert_eq!(later.messages.iter().map(|m| m.body.as_str()).collect::<Vec<_>>(), vec!["three"]);
    assert_eq!((later.upto.as_deref(), later.more), (Some("01-C"), false));
    // Someone who is not in it is told it is gone; a copy is not asked here.
    let eve = peer("install-eve", "loc:eve", "Eve");
    assert!(serve_sync(&state, &eve, &ids_of(ME, &eve), &id, None).gone);
    copy_of(&state, "COPY1", "install-home");
    assert!(!serve_sync(&state, &bob, &ids, "COPY1", None).ok);
}

#[tokio::test]
async fn a_copy_stays_when_this_machine_has_a_new_person_id_and_its_home_lists_an_old_one() {
    let state = crate::server::tests::test_state();
    let dir = tempfile::tempdir().unwrap();
    let wan = std::sync::Arc::new(crate::backend::storage::wan_identity::WanIdentityStore::open(&dir.path().join("wan.db")).unwrap());
    wan.lan_person_set("loc:x", "Me").unwrap();
    state.mstore.set_wan_identity(wan);
    copy_of(&state, "COPY1", "install-bob");
    say(&state, "COPY1", "01-MINE", "written before I signed in", 10);
    let bob = peer("install-bob", "loc:bob", "Bob");
    // This machine is `acct:y` now; its home still lists it as `loc:x`.
    let ids = ids_of("acct:y", &bob);
    let answer = |people: &[&str]| WireAnswer {
        conversation: Some(WireConversation {
            id: "COPY1".into(),
            kind: ChatConversationKind::Group,
            name: "Crew".into(),
            topic: String::new(),
            created: 5,
            members: people.iter().map(|p| WireMember { person: (*p).into(), name: (*p).into(), owner: false }).collect(),
        }),
        ..WireAnswer::yes()
    };
    apply_sync_answer(&state, &bob, &ids, "COPY1", answer(&["loc:bob", "loc:x"]));
    let kept = state.mstore.chat_conversation_for("COPY1", &local_person()).unwrap();
    assert!(kept.members.iter().any(|m| m.principal.key() == "person:local"), "{:?}", kept.members);
    let page = state.mstore.chat_read("COPY1", &local_person(), None, None, None).unwrap();
    assert_eq!(page.messages.iter().map(|m| m.body.as_str()).collect::<Vec<_>>(), vec!["written before I signed in"]);
    // Listed under no id this machine has had: taken out, and the copy goes.
    apply_sync_answer(&state, &bob, &ids, "COPY1", answer(&["loc:bob", "loc:z"]));
    assert!(state.mstore.chat_conversation_for("COPY1", &local_person()).is_err());
}

#[tokio::test]
async fn a_copy_takes_what_its_home_answers_a_sync_and_goes_when_the_home_says_it_is_gone() {
    let state = crate::server::tests::test_state();
    copy_of(&state, "COPY1", "install-bob");
    let bob = peer("install-bob", "loc:bob", "Bob");
    let ids = ids_of(ME, &bob);
    let members = ["loc:bob", ME, "loc:cy", "loc:dee"].iter().map(|p| WireMember { person: (*p).into(), name: (*p).into(), owner: false }).collect();
    let answer = WireAnswer {
        conversation: Some(WireConversation { id: "COPY1".into(), kind: ChatConversationKind::Group, name: "Crew".into(), topic: String::new(), created: 5, members }),
        messages: vec![message("01-X", "COPY1", "loc:cy", "you missed this"), message("01-Y", "COPY1", "loc:dee", "and this")],
        ..WireAnswer::yes()
    };
    apply_sync_answer(&state, &bob, &ids, "COPY1", answer);
    let page = state.mstore.chat_read("COPY1", &local_person(), None, None, None).unwrap();
    assert_eq!(page.messages.iter().map(|m| m.body.as_str()).collect::<Vec<_>>(), vec!["you missed this", "and this"]);
    assert!(state.mstore.chat_conversation_for("COPY1", &local_person()).unwrap().members.iter().any(|m| m.principal.key() == "person:loc_dee"));
    // Only its own home can tell a copy it is gone.
    let eve = peer("install-eve", "loc:eve", "Eve");
    apply_sync_answer(&state, &eve, &ids_of(ME, &eve), "COPY1", WireAnswer::gone());
    assert!(state.mstore.chat_conversation_for("COPY1", &local_person()).is_ok());
    apply_sync_answer(&state, &bob, &ids, "COPY1", WireAnswer::gone());
    assert!(state.mstore.chat_conversation_for("COPY1", &local_person()).is_err());
    // A conversation of this machine's own is never dropped that way.
    let mine = started_here(&state);
    apply_sync_answer(&state, &bob, &ids, &mine, WireAnswer::gone());
    assert!(state.mstore.chat_conversation_for(&mine, &local_person()).is_ok());
}

#[tokio::test]
async fn the_picker_lists_people_of_other_machines_and_says_which_can_be_chatted_with() {
    let state = crate::server::tests::test_state();
    assert!(people(&state).people.is_empty());
    crate::server::lan_gate::test_support::peer_id(&state); // gives this machine an identity store, with one machine of its own paired
    let wan = wan(&state).unwrap();
    wan.lan_pairing_put(&peer("install-bobby", "loc:bobby", "Bobby")).unwrap();
    let listed = people(&state).people;
    assert_eq!(listed.len(), 1, "my own machine is the local person, not someone to add");
    assert_eq!(listed[0].principal.key(), "person:loc_bobby");
    assert_eq!(listed[0].principal.name, "Bobby");
    assert!(!listed[0].can_chat, "a pairing with no sealing key cannot carry a private conversation");
    assert!(!listed[0].reachable, "and nothing announces that machine on the network");
    // The member list read as presence: such a person is offline (unreachable), the local person is left as it was.
    let mut result = ChatPresenceResult {
        members: vec![
            crate::backend::chat::ChatPresenceEntry { principal: principal("loc_bobby"), state: ChatPresenceState::Online },
            crate::backend::chat::ChatPresenceEntry { principal: local_person(), state: ChatPresenceState::Online },
        ],
        typing: vec![],
    };
    remote_presence(&state, &mut result);
    assert_eq!(result.members[0].state, ChatPresenceState::Offline);
    assert_eq!(result.members[1].state, ChatPresenceState::Online);
}

#[tokio::test]
async fn a_sync_with_a_cursor_the_home_does_not_know_brings_everything_and_a_copy_no_sync_answered_asks_from_the_start() {
    let state = crate::server::tests::test_state();
    let id = started_here(&state);
    say(&state, &id, "01-A", "one", 10);
    let bob = peer("install-bob", "loc:bob", "Bob");
    let unknown = serve_sync(&state, &bob, &ids_of(ME, &bob), &id, Some("01-NEVER-THERE"));
    assert!(unknown.ok, "an unknown cursor is not a failure: {}", unknown.why);
    assert_eq!(unknown.messages.len(), 1);
    // A copy that was only told of messages, and never answered a sync, asks from the start.
    copy_of(&state, "COPY1", "install-bob");
    apply(&state, &bob, &ids_of(ME, &bob), WireOp::Msg { v: WIRE_VERSION, message: message("01-HOME-1", "COPY1", "loc:cy", "from the home") }).unwrap();
    let own = NewMessage { body: "never arrived".into(), id: Some("01-ME-9".into()), sending: true, ..Default::default() };
    let (mine, _) = state.mstore.chat_post("COPY1", &local_person(), &own, 50).unwrap();
    state.mstore.chat_message_state_set(&mine.id, ChatMessageState::Failed).unwrap();
    assert_eq!(state.mstore.chat_sync_after("COPY1").unwrap(), None);
}

fn change_op(conversation: &str, message: &str, change: WireChange) -> WireOp {
    WireOp::Change { v: WIRE_VERSION, conversation: conversation.into(), message: message.into(), change }
}

fn changed_op(conversation: &str, message: &str, by: &str, change: WireChange) -> WireOp {
    WireOp::Changed { v: WIRE_VERSION, conversation: conversation.into(), message: message.into(), by: by.into(), change }
}

#[tokio::test]
async fn the_home_changes_a_message_for_a_member_only_as_that_member() {
    let state = crate::server::tests::test_state();
    let id = started_here(&state);
    let bob = peer("install-bob", "loc:bob", "Bob");
    let ids = ids_of(ME, &bob);
    apply(&state, &bob, &ids, WireOp::Post { v: WIRE_VERSION, message: message("01-BOB-1", &id, "loc:bob", "first draft") }).unwrap();
    say(&state, &id, "01-ME-1", "mine", 10);
    // Bob edits his own message, reacts to mine, and deletes his own.
    apply(&state, &bob, &ids, change_op(&id, "01-BOB-1", WireChange::Edit { body: "final".into() })).unwrap();
    assert_eq!(state.mstore.chat_message("01-BOB-1", &local_person()).unwrap().body, "final");
    apply(&state, &bob, &ids, change_op(&id, "01-ME-1", WireChange::React { emoji: "ok".into(), on: true })).unwrap();
    assert_eq!(state.mstore.chat_message("01-ME-1", &local_person()).unwrap().reactions[0].by, vec!["person:loc_bob".to_string()]);
    // He cannot edit or delete mine, nor name a message of another conversation as this one's.
    assert!(matches!(apply(&state, &bob, &ids, change_op(&id, "01-ME-1", WireChange::Edit { body: "no".into() })), Err(ChatError::Forbidden(_))));
    assert!(matches!(apply(&state, &bob, &ids, change_op(&id, "01-ME-1", WireChange::Delete)), Err(ChatError::Forbidden(_))));
    assert!(matches!(apply(&state, &bob, &ids, change_op("OTHER", "01-ME-1", WireChange::Delete)), Err(ChatError::NotFound(_) | ChatError::Invalid(_) | ChatError::NotMember)));
    apply(&state, &bob, &ids, change_op(&id, "01-BOB-1", WireChange::Delete)).unwrap();
    assert!(state.mstore.chat_message("01-BOB-1", &local_person()).unwrap().deleted);
    // Not a member: nothing. A copy of another machine's conversation is not changed through this machine.
    let eve = peer("install-eve", "loc:eve", "Eve");
    assert_eq!(apply(&state, &eve, &ids_of(ME, &eve), change_op(&id, "01-ME-1", WireChange::Delete)).unwrap_err(), ChatError::NotMember);
    copy_of(&state, "COPY1", "install-home");
    assert!(matches!(apply(&state, &bob, &ids, change_op("COPY1", "01-X", WireChange::Delete)), Err(ChatError::Forbidden(_))));
    // A system conversation is nothing a peer changes, though any principal may see it.
    let system = state.mstore.chat_system_ensure("feed:system", "System", 0, 1).unwrap();
    state.mstore.chat_post(&system, &local_person(), &NewMessage { body: "bulletin".into(), id: Some("01-SYS-1".into()), ..Default::default() }, 5).unwrap();
    let react = change_op(&system, "01-SYS-1", WireChange::React { emoji: "ok".into(), on: true });
    assert!(matches!(apply(&state, &bob, &ids, react), Err(ChatError::Forbidden(_))));
    assert!(state.mstore.chat_message("01-SYS-1", &local_person()).unwrap().reactions.is_empty());
}

#[tokio::test]
async fn a_copy_takes_a_change_only_from_its_home_and_never_as_the_local_person() {
    let state = crate::server::tests::test_state();
    copy_of(&state, "COPY1", "install-bob");
    let bob = peer("install-bob", "loc:bob", "Bob");
    let ids = ids_of(ME, &bob);
    apply(&state, &bob, &ids, WireOp::Msg { v: WIRE_VERSION, message: message("01-CY-1", "COPY1", "loc:cy", "draft") }).unwrap();
    apply(&state, &bob, &ids, changed_op("COPY1", "01-CY-1", "loc:cy", WireChange::Edit { body: "final".into() })).unwrap();
    apply(&state, &bob, &ids, changed_op("COPY1", "01-CY-1", "loc:bob", WireChange::React { emoji: "ok".into(), on: true })).unwrap();
    let stored = state.mstore.chat_message("01-CY-1", &local_person()).unwrap();
    assert_eq!((stored.body.as_str(), stored.reactions.len()), ("final", 1));
    // Cy's own message is not edited in Bob's name, however the home words it.
    assert!(matches!(apply(&state, &bob, &ids, changed_op("COPY1", "01-CY-1", "loc:bob", WireChange::Edit { body: "x".into() })), Err(ChatError::Forbidden(_))));
    // The home cannot change anything as the local person, and another machine cannot change this copy at all.
    assert!(matches!(apply(&state, &bob, &ids, changed_op("COPY1", "01-CY-1", ME, WireChange::Delete)), Err(ChatError::Forbidden(_))));
    let eve = peer("install-eve", "loc:eve", "Eve");
    assert!(matches!(apply(&state, &eve, &ids_of(ME, &eve), changed_op("COPY1", "01-CY-1", "loc:cy", WireChange::Delete)), Err(ChatError::Forbidden(_))));
    // A message the copy never had is nothing to change; and Cy deletes hers.
    apply(&state, &bob, &ids, changed_op("COPY1", "01-NEVER", "loc:cy", WireChange::Delete)).unwrap();
    apply(&state, &bob, &ids, changed_op("COPY1", "01-CY-1", "loc:cy", WireChange::Delete)).unwrap();
    assert!(state.mstore.chat_message("01-CY-1", &local_person()).unwrap().deleted);
}

#[tokio::test]
async fn an_agent_is_not_let_change_a_message_in_a_copy_and_the_window_goes_through_the_home() {
    let state = crate::server::tests::test_state();
    copy_of(&state, "COPY1", "install-bob");
    let bob = peer("install-bob", "loc:bob", "Bob");
    apply(&state, &bob, &ids_of(ME, &bob), WireOp::Msg { v: WIRE_VERSION, message: message("01-CY-1", "COPY1", "loc:cy", "hi") }).unwrap();
    let handle = crate::server::chat_handlers::ChatHandle::new(&state);
    let edit = crate::backend::chat::CommandChatEditData { message_id: "01-CY-1".into(), body: "x".into() };
    assert!(matches!(handle.edit(&local_person(), edit), Err(ChatError::Forbidden(why)) if why.contains("another machine")));
    // Through the window, with no pairing with the home: told so, and nothing changes here.
    let asked = change(&state, &handle, "01-CY-1", Change::Delete).await;
    assert!(matches!(asked, Err(ChatError::Forbidden(_))));
    assert!(!state.mstore.chat_message("01-CY-1", &local_person()).unwrap().deleted);
}

fn members_op(conversation: &str, change: WireMembers) -> WireOp {
    WireOp::Members { v: WIRE_VERSION, conversation: conversation.into(), change }
}

#[tokio::test]
async fn the_home_changes_who_is_in_it_for_a_member_only_as_the_store_allows_and_says_who_is_out() {
    let state = crate::server::tests::test_state();
    let id = started_here(&state);
    let bob = peer("install-bob", "loc:bob", "Bob");
    let ids = ids_of(ME, &bob);
    // A group's member takes out no one else, adds only a person this machine can seal to, and only people.
    let take_cy = members_op(&id, WireMembers::Remove { person: "loc:cy".into() });
    assert!(matches!(apply(&state, &bob, &ids, take_cy), Err(ChatError::Forbidden(_))));
    let add_dee = members_op(&id, WireMembers::Add { person: "loc:dee".into(), name: "Dee".into() });
    assert!(matches!(apply(&state, &bob, &ids, add_dee), Err(ChatError::Forbidden(why)) if why.contains("paired")));
    let add_agent = members_op(&id, WireMembers::Add { person: "agent:jory".into(), name: String::new() });
    assert!(matches!(apply(&state, &bob, &ids, add_agent), Err(ChatError::Invalid(_))));
    // Someone who is not in it changes nothing.
    let eve = peer("install-eve", "loc:eve", "Eve");
    let leave_as_eve = members_op(&id, WireMembers::Remove { person: "loc:cy".into() });
    assert!(matches!(apply(&state, &eve, &ids_of(ME, &eve), leave_as_eve), Err(ChatError::NotMember | ChatError::NotFound(_))));
    assert_eq!(state.mstore.chat_conversation_for(&id, &local_person()).unwrap().members.len(), 3);
    // Bob leaves: he is out, and the answer says so; Cy still sees a conversation.
    let answer_before = members_answer(&state, &bob, &ids, &id);
    assert!(answer_before.conversation.is_some() && !answer_before.gone);
    apply(&state, &bob, &ids, members_op(&id, WireMembers::Remove { person: "loc:bob".into() })).unwrap();
    let after = state.mstore.chat_conversation_for(&id, &local_person()).unwrap();
    assert!(after.members.iter().all(|m| m.principal.key() != "person:loc_bob") && after.members.len() == 2);
    let answer = members_answer(&state, &bob, &ids, &id);
    assert!(answer.ok && answer.gone && answer.conversation.is_none());
}

#[tokio::test]
async fn a_copy_takes_no_member_change_from_a_peer_and_the_window_goes_through_the_home() {
    let state = crate::server::tests::test_state();
    copy_of(&state, "COPY1", "install-bob");
    let bob = peer("install-bob", "loc:bob", "Bob");
    let remove = members_op("COPY1", WireMembers::Remove { person: "loc:cy".into() });
    assert!(matches!(apply(&state, &bob, &ids_of(ME, &bob), remove), Err(ChatError::Forbidden(_))));
    let handle = crate::server::chat_handlers::ChatHandle::new(&state);
    // Through the window with no pairing with the home: told so, and the copy is as it was.
    let asked = members_in_copy(&state, &handle, "install-bob", "COPY1", MemberChange::Remove("person:loc_cy".into())).await;
    assert!(matches!(asked, Err(ChatError::Forbidden(why)) if why.contains("not paired")));
    assert_eq!(state.mstore.chat_conversation_for("COPY1", &local_person()).unwrap().members.len(), 3);
    // A conversation the caller is not in is not asked about at all.
    assert!(matches!(members_in_copy(&state, &handle, "install-bob", "NOPE", MemberChange::Remove("person:local".into())).await, Err(ChatError::NotMember | ChatError::NotFound(_))));
}

fn dm_of(state: &AppState) -> ChatConversation {
    let dms: Vec<ChatConversation> = state.mstore.chat_conversations(&local_person()).unwrap().into_iter().filter(|c| c.kind == ChatConversationKind::Dm).collect();
    assert_eq!(dms.len(), 1, "one direct message with the person, however many messages");
    dms.into_iter().next().unwrap()
}

#[tokio::test]
async fn a_direct_message_has_no_home_each_side_keeps_its_own_and_the_author_is_the_pairings() {
    let state = crate::server::tests::test_state();
    let bob = peer("install-bob", "loc:bob", "Bob");
    let ids = ids_of(ME, &bob);
    let first = WireOp::Dm { v: WIRE_VERSION, message: message("01-BOB-1", "bobs-own-id", "loc:cy", "hi") };
    apply(&state, &bob, &ids, first.clone()).unwrap();
    let dm = dm_of(&state);
    assert_ne!(dm.id, "bobs-own-id", "this machine's direct message has its own id");
    assert_eq!(state.mstore.chat_home(&dm.id).unwrap(), None);
    let stored = state.mstore.chat_message("01-BOB-1", &local_person()).unwrap();
    assert_eq!((stored.author.key().as_str(), stored.conversation.as_str()), ("person:loc_bob", dm.id.as_str()), "the payload named Cy; the pairing says Bob");
    // A retry stores nothing twice, and the next message goes to the same direct message.
    apply(&state, &bob, &ids, first).unwrap();
    apply(&state, &bob, &ids, WireOp::Dm { v: WIRE_VERSION, message: message("01-BOB-2", "x", "loc:bob", "again") }).unwrap();
    assert_eq!(state.mstore.chat_read(&dm.id, &local_person(), None, None, None).unwrap().messages.len(), 2);
    // A machine of my own person is not another person to talk to.
    let own = Pairing { relation: Relation::Own, ..peer("install-mine", "loc:mine", "Me") };
    let op = WireOp::Dm { v: WIRE_VERSION, message: message("01-ME-1", "x", ME, "to myself") };
    assert!(matches!(apply(&state, &own, &ids_of(ME, &own), op), Err(ChatError::Forbidden(_))));
}

#[tokio::test]
async fn a_direct_message_to_a_person_with_no_machine_to_tell_fails_at_once() {
    let state = crate::server::tests::test_state();
    let new = NewConversation { kind: ChatConversationKind::Dm, name: None, topic: None, members: vec![principal("loc_bob")] };
    let dm = state.mstore.chat_conversation_create(&new, &local_person(), 1).unwrap();
    let mine = NewMessage { body: "hello".into(), id: Some("01-ME-1".into()), sending: true, ..Default::default() };
    let (stored, _) = state.mstore.chat_post(&dm.id, &local_person(), &mine, 2).unwrap();
    assert_eq!(stored.state, ChatMessageState::Sending);
    // No paired machine of his is known: there is nothing to queue, so it does not wait for ever.
    fan_out(&state, ME, &stored, None).await;
    assert_eq!(state.mstore.chat_message("01-ME-1", &local_person()).unwrap().state, ChatMessageState::Failed);
}

#[tokio::test]
async fn a_change_to_a_direct_message_is_by_the_person_the_pairing_says_and_only_in_a_direct_message() {
    let state = crate::server::tests::test_state();
    let bob = peer("install-bob", "loc:bob", "Bob");
    let ids = ids_of(ME, &bob);
    apply(&state, &bob, &ids, WireOp::Dm { v: WIRE_VERSION, message: message("01-BOB-1", "x", "loc:bob", "hi") }).unwrap();
    let dm = dm_of(&state);
    let mine = NewMessage { body: "hello".into(), id: Some("01-ME-1".into()), ..Default::default() };
    state.mstore.chat_post(&dm.id, &local_person(), &mine, 20).unwrap();
    let change = |message: &str, change: WireChange| WireOp::DmChange { v: WIRE_VERSION, message: message.into(), change };
    apply(&state, &bob, &ids, change("01-BOB-1", WireChange::Edit { body: "hi there".into() })).unwrap();
    assert_eq!(state.mstore.chat_message("01-BOB-1", &local_person()).unwrap().body, "hi there");
    // He reacts to mine, but edits or deletes it he cannot.
    apply(&state, &bob, &ids, change("01-ME-1", WireChange::React { emoji: "ok".into(), on: true })).unwrap();
    assert_eq!(state.mstore.chat_message("01-ME-1", &local_person()).unwrap().reactions.len(), 1);
    assert!(matches!(apply(&state, &bob, &ids, change("01-ME-1", WireChange::Edit { body: "x".into() })), Err(ChatError::Forbidden(_))));
    assert!(matches!(apply(&state, &bob, &ids, change("01-ME-1", WireChange::Delete)), Err(ChatError::Forbidden(_))));
    // A message that is in a group is not changed through this: a group has a home.
    let group = started_here(&state);
    let (note, _) = state.mstore.chat_post(&group, &local_person(), &NewMessage { body: "x".into(), id: Some("01-ME-2".into()), ..Default::default() }, 30).unwrap();
    assert!(matches!(apply(&state, &bob, &ids, change(&note.id, WireChange::React { emoji: "ok".into(), on: true })), Err(ChatError::Forbidden(_))));
    // One I never had is nothing; his own goes when he deletes it.
    apply(&state, &bob, &ids, change("01-NEVER", WireChange::Delete)).unwrap();
    apply(&state, &bob, &ids, change("01-BOB-1", WireChange::Delete)).unwrap();
    assert!(state.mstore.chat_message("01-BOB-1", &local_person()).unwrap().deleted);
}

fn sha(n: u8) -> String {
    format!("{n:02x}").repeat(32)
}

fn file(n: u8, name: &str, size: u64) -> JektFile {
    JektFile { sha256: sha(n), name: name.into(), size }
}

#[tokio::test]
async fn a_message_with_files_shows_them_at_once_as_files_and_refuses_files_over_the_lan_limits() {
    let state = crate::server::tests::test_state();
    let bob = peer("install-bob", "loc:bob", "Bob");
    let ids = ids_of(ME, &bob);
    let with = |id: &str, body: &str, files: Vec<JektFile>| WireOp::Dm { v: WIRE_VERSION, message: WireMessage { files, ..message(id, "x", "loc:bob", body) } };
    // Only files, no words: kept, with each file's name and size, never as a picture shown inline.
    apply(&state, &bob, &ids, with("01-BOB-1", "", vec![file(1, "plan.png", 2_000)])).unwrap();
    let stored = state.mstore.chat_message("01-BOB-1", &local_person()).unwrap();
    assert_eq!(stored.attachments.len(), 1);
    assert_eq!((stored.attachments[0].name.as_str(), stored.attachments[0].size, stored.attachments[0].kind), ("plan.png", 2_000, ChatAttachmentKind::File));
    // A file over the LAN's size, too many files, or a name that is a path: the whole message is refused and nothing is stored.
    let big = with("01-BOB-2", "hi", vec![file(2, "big.bin", 51 * 1024 * 1024)]);
    assert!(matches!(apply(&state, &bob, &ids, big), Err(ChatError::Invalid(_))));
    let many = with("01-BOB-3", "hi", (0..11).map(|n| file(n, "f.txt", 1)).collect());
    assert!(matches!(apply(&state, &bob, &ids, many), Err(ChatError::Invalid(_))));
    assert!(state.mstore.chat_message("01-BOB-2", &local_person()).is_err() && state.mstore.chat_message("01-BOB-3", &local_person()).is_err());
}

#[test]
fn a_file_chunk_is_taken_only_when_it_is_what_was_asked_for() {
    use base64::Engine as _;
    let answer = |bytes: &[u8], total: u64| WireAnswer { data: Some(base64::engine::general_purpose::STANDARD.encode(bytes)), total, ..WireAnswer::yes() };
    assert_eq!(chunk_of(&answer(b"abc", 10), 4, 10).unwrap(), b"abc");
    assert!(chunk_of(&answer(b"abc", 9), 4, 10).is_err(), "not the size it was sent as");
    assert!(chunk_of(&answer(b"abcdef", 10), 6, 10).is_err(), "past the end of the file");
    assert!(chunk_of(&answer(b"", 10), 0, 10).is_err(), "no progress is no answer");
    assert!(chunk_of(&WireAnswer::yes(), 0, 10).is_err());
    let bad = WireAnswer { data: Some("not base64 !!".into()), total: 10, ..WireAnswer::yes() };
    assert!(chunk_of(&bad, 0, 10).is_err());
    let long = vec![0u8; FILE_CHUNK + 1];
    assert!(chunk_of(&answer(&long, (FILE_CHUNK as u64) * 2), 0, (FILE_CHUNK as u64) * 2).is_err(), "one chunk is at most so much");
}

#[tokio::test]
async fn a_file_is_read_a_chunk_at_a_time_to_its_end() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("f.bin");
    let bytes: Vec<u8> = (0..(FILE_CHUNK + 1_000)).map(|i| (i % 251) as u8).collect();
    std::fs::write(&path, &bytes).unwrap();
    let (first, total) = read_chunk(&path, 0).await.unwrap();
    assert_eq!((first.len(), total), (FILE_CHUNK, bytes.len() as u64));
    let (rest, _) = read_chunk(&path, first.len() as u64).await.unwrap();
    assert_eq!(rest.len(), 1_000);
    assert_eq!([first, rest].concat(), bytes);
    assert!(read_chunk(&path, total + 5).await.unwrap().0.is_empty());
}

#[tokio::test]
async fn a_conversation_first_arrives_only_with_its_keepers_person_in_it() {
    let state = crate::server::tests::test_state();
    let bob = peer("install-bob", "loc:bob", "Bob");
    let ids = ids_of(ME, &bob);
    let conv = |people: &[&str]| {
        let members = people.iter().map(|p| WireMember { person: (*p).into(), name: (*p).into(), owner: false }).collect();
        let conversation = WireConversation { id: "G2".into(), kind: ChatConversationKind::Group, name: "Crew".into(), topic: String::new(), created: 5, members };
        WireOp::Conv { v: WIRE_VERSION, conversation }
    };
    assert!(matches!(apply(&state, &bob, &ids, conv(&[ME, "loc:cy"])), Err(ChatError::Forbidden(_))));
    assert!(state.mstore.chat_conversation_for("G2", &local_person()).is_err(), "nothing was stored");
    apply(&state, &bob, &ids, conv(&["loc:bob", ME, "loc:cy"])).unwrap();
    // Once here it stays, also when the person who keeps it has left.
    apply(&state, &bob, &ids, conv(&[ME, "loc:cy"])).unwrap();
    assert_eq!(state.mstore.chat_conversation_for("G2", &local_person()).unwrap().members.len(), 2);
}

#[tokio::test]
async fn a_member_is_told_who_left_when_nobody_can_be_added_any_more() {
    let state = crate::server::tests::test_state();
    crate::server::lan_gate::test_support::peer_id(&state);
    let bob = peer("install-bob", "loc:bob", "Bob");
    wan(&state).unwrap().lan_pairing_put(&bob).unwrap();
    copy_of(&state, "COPY1", "install-bob");
    // Bob's machine says who is in it now: Bob is not.
    let members = [ME, "loc:cy"].map(|p| WireMember { person: p.into(), name: p.into(), owner: false }).to_vec();
    let conversation = WireConversation { id: "COPY1".into(), kind: ChatConversationKind::Group, name: String::new(), topic: String::new(), created: 5, members };
    apply(&state, &bob, &ids_of(ME, &bob), WireOp::Conv { v: WIRE_VERSION, conversation }).unwrap();
    let handle = crate::server::chat_handlers::ChatHandle::new(&state);
    let asked = members_in_copy(&state, &handle, "install-bob", "COPY1", MemberChange::Add(principal("loc_dee"))).await;
    let told = "Bob's computer keeps this group and Bob has left, so nobody can be added. Start a new group.";
    assert!(matches!(&asked, Err(ChatError::Forbidden(why)) if why == told), "{asked:?}");
    assert_eq!(state.mstore.chat_conversation_for("COPY1", &local_person()).unwrap().members.len(), 2);
}

#[tokio::test]
async fn a_failed_message_sent_again_by_its_id_waits_again_and_is_queued_again() {
    let state = crate::server::tests::test_state();
    copy_of(&state, "COPY1", "install-home");
    let new = NewMessage { body: "anyone there?".into(), id: Some("01-ME-1".into()), sending: true, ..Default::default() };
    state.mstore.chat_post("COPY1", &local_person(), &new, 20).unwrap();
    state.mstore.chat_message_state_set("01-ME-1", ChatMessageState::Failed).unwrap();
    let again = crate::backend::chat::CommandChatPostData { client_id: Some("01-ME-1".into()), ..post_cmd("COPY1", "anyone there?") };
    let handle = crate::server::chat_handlers::ChatHandle::new(&state);
    let message = handle.post(&local_person(), crate::backend::chat::bridge::Sender::LocalPerson, again, (Vec::new(), Vec::new())).unwrap();
    assert_eq!((message.id.as_str(), message.state), ("01-ME-1", ChatMessageState::Sending));
    assert_eq!(state.mstore.chat_read("COPY1", &local_person(), None, None, None).unwrap().messages.len(), 1);
    // It was queued again: with no pairing with the home, the queueing fails it, which only that step would do.
    let mut state_now = ChatMessageState::Sending;
    for _ in 0..40 {
        tokio::time::sleep(Duration::from_millis(50)).await;
        state_now = state.mstore.chat_message("01-ME-1", &local_person()).unwrap().state;
        if state_now != ChatMessageState::Sending {
            break;
        }
    }
    assert_eq!(state_now, ChatMessageState::Failed);
}

#[test]
fn a_file_another_machine_sent_is_not_removed_after_the_week_a_file_nothing_sent_is_given() {
    let dir = tempfile::tempdir().unwrap();
    let store = crate::backend::attachments::store::Store::new(dir.path().join("attachments"));
    store.ensure_dirs().unwrap();
    let src = dir.path().join("plan.bin");
    std::fs::write(&src, b"plan").unwrap();
    let (tmp, id, _) = store.copy_in(&src, |_| true).unwrap();
    store.place_undecoded(&tmp, &id, "plan.bin").unwrap();
    assert!(keep_if_here(&store, &id));
    let then = std::time::SystemTime::now() - Duration::from_secs(8 * 24 * 60 * 60);
    for path in [store.find_blob(&id).unwrap().0, store.root().join("unread").join(&id)] {
        std::fs::File::options().write(true).open(path).unwrap().set_modified(then).unwrap();
    }
    store.sweep_counted(Duration::from_secs(90 * 24 * 60 * 60));
    assert!(store.has_blob(&id), "the message still names it");
    assert!(!keep_if_here(&store, &sha(9)), "a file that never came is still to be fetched");
}

#[tokio::test]
async fn a_home_that_does_not_have_the_conversation_does_not_make_the_copy_go() {
    // The home was rolled back to before the conversation, or started afresh.
    let home = crate::server::tests::test_state();
    let cy = peer("install-cy", "loc:cy", "Cy");
    let answer = serve_sync(&home, &cy, &ids_of(ME, &cy), "COPY1", None);
    assert!(!answer.gone && !answer.ok);
    let state = crate::server::tests::test_state();
    copy_of(&state, "COPY1", "install-bob");
    let bob = peer("install-bob", "loc:bob", "Bob");
    apply_sync_answer(&state, &bob, &ids_of(ME, &bob), "COPY1", answer);
    assert!(state.mstore.chat_conversation_for("COPY1", &local_person()).is_ok());
}

#[tokio::test]
async fn an_answer_to_a_message_that_never_came_here_is_kept_without_the_link() {
    let state = crate::server::tests::test_state();
    copy_of(&state, "COPY1", "install-bob");
    let bob = peer("install-bob", "loc:bob", "Bob");
    let ids = ids_of(ME, &bob);
    let answer = |id: &str, to: &str, body: &str| WireOp::Msg { v: WIRE_VERSION, message: WireMessage { reply_to: Some(to.into()), ..message(id, "COPY1", "loc:cy", body) } };
    apply(&state, &bob, &ids, answer("01-CY-1", "01-AN-AGENTS-WORDS", "yes, do that")).unwrap();
    let stored = state.mstore.chat_message("01-CY-1", &local_person()).unwrap();
    assert_eq!((stored.body.as_str(), stored.reply_to), ("yes, do that", None));
    // One that is here stays linked.
    apply(&state, &bob, &ids, answer("01-CY-2", "01-CY-1", "and this")).unwrap();
    assert_eq!(state.mstore.chat_message("01-CY-2", &local_person()).unwrap().reply_to.as_deref(), Some("01-CY-1"));
}

#[tokio::test]
async fn a_message_told_as_it_was_written_does_not_move_a_copy_past_what_it_missed() {
    let state = crate::server::tests::test_state();
    copy_of(&state, "COPY1", "install-bob");
    let bob = peer("install-bob", "loc:bob", "Bob");
    let ids = ids_of(ME, &bob);
    let said = |id: &str| message(id, "COPY1", "loc:cy", id);
    let synced = |sent: &[&str], upto: &str, more: bool| WireAnswer { messages: sent.iter().map(|id| said(id)).collect(), upto: Some(upto.into()), more, ..WireAnswer::yes() };
    let after = || state.mstore.chat_sync_after("COPY1").unwrap();
    assert!(!apply_sync_answer(&state, &bob, &ids, "COPY1", synced(&["01-M0"], "01-M0", false)));
    // Away while 01-M1 and 01-M2 were written; 01-M3 is told as it is written.
    apply(&state, &bob, &ids, WireOp::Msg { v: WIRE_VERSION, message: said("01-M3") }).unwrap();
    assert_eq!(after().as_deref(), Some("01-M0"), "the next sync still asks for what came in between");
    assert!(!apply_sync_answer(&state, &bob, &ids, "COPY1", synced(&["01-M1", "01-M2", "01-M3"], "01-M3", false)));
    assert_eq!(after().as_deref(), Some("01-M3"));
    // A page whose end is not sent (an agent's words) is passed, and more is asked for.
    assert!(apply_sync_answer(&state, &bob, &ids, "COPY1", synced(&[], "01-N-AGENT", true)));
    assert_eq!(after().as_deref(), Some("01-N-AGENT"));
}

#[tokio::test]
async fn a_sync_with_no_cursor_or_an_unknown_one_brings_the_oldest_page_first() {
    let state = crate::server::tests::test_state();
    let id = started_here(&state);
    let count = SYNC_PAGE as usize + 5;
    for i in 0..count {
        say(&state, &id, &format!("01-{i:04}"), &format!("m{i}"), 10 + i as i64);
    }
    let bob = peer("install-bob", "loc:bob", "Bob");
    let ids = ids_of(ME, &bob);
    for after in [None, Some("01-NEVER-THERE")] {
        let first = serve_sync(&state, &bob, &ids, &id, after);
        assert_eq!((first.messages.len(), first.messages[0].body.as_str(), first.more), (SYNC_PAGE as usize, "m0", true), "{after:?}");
        assert_eq!(first.upto.as_deref(), Some(format!("01-{:04}", SYNC_PAGE - 1).as_str()));
        let rest = serve_sync(&state, &bob, &ids, &id, first.upto.as_deref());
        assert_eq!((rest.messages.len(), rest.more), (5, false));
    }
}

#[tokio::test]
async fn a_message_told_before_the_first_sync_does_not_hide_the_ones_missed_before_it() {
    let state = crate::server::tests::test_state();
    copy_of(&state, "COPY1", "install-bob");
    let bob = peer("install-bob", "loc:bob", "Bob");
    let ids = ids_of(ME, &bob);
    let said = |id: &str| message(id, "COPY1", "loc:cy", id);
    apply(&state, &bob, &ids, WireOp::Msg { v: WIRE_VERSION, message: said("01-M3") }).unwrap();
    assert_eq!(state.mstore.chat_sync_after("COPY1").unwrap(), None, "the first sync asks from the start");
    let answer = WireAnswer { messages: ["01-M1", "01-M2", "01-M3"].iter().map(|id| said(id)).collect(), upto: Some("01-M3".into()), ..WireAnswer::yes() };
    assert!(!apply_sync_answer(&state, &bob, &ids, "COPY1", answer));
    assert_eq!(state.mstore.chat_read("COPY1", &local_person(), None, None, None).unwrap().messages.len(), 3, "the one already here once");
}

#[tokio::test]
async fn the_sending_machines_own_person_is_named_by_the_pairing_not_by_what_it_calls_itself() {
    let state = crate::server::tests::test_state();
    let bob = peer("install-bob", "loc:bob", "Bob");
    let ids = ids_of(ME, &bob);
    let member = |person: &str, name: &str| WireMember { person: person.into(), name: name.into(), owner: false };
    let members = vec![member("loc:bob", "You"), member(ME, "Me"), member("loc:cy", "Cy")];
    let conversation = WireConversation { id: "G1".into(), kind: ChatConversationKind::Group, name: "Crew".into(), topic: String::new(), created: 5, members };
    apply(&state, &bob, &ids, WireOp::Conv { v: WIRE_VERSION, conversation }).unwrap();
    let listed = state.mstore.chat_conversation_for("G1", &local_person()).unwrap();
    let named = |key: &str| listed.members.iter().find(|m| m.principal.key() == key).map(|m| m.principal.name.clone());
    assert_eq!(named("person:loc_bob").as_deref(), Some("Bob"));
    assert_eq!(named("person:loc_cy").as_deref(), Some("Cy"), "another person keeps the name the home gives");

    let told = WireMessage { author_name: "You".into(), ..message("01-BOB-9", "G1", "loc:bob", "hi") };
    apply(&state, &bob, &ids, WireOp::Msg { v: WIRE_VERSION, message: told }).unwrap();
    assert_eq!(state.mstore.chat_message("01-BOB-9", &local_person()).unwrap().author.name, "Bob");
}

/// A paired person's words are theirs on every path, whatever id their computer is kept under.
#[tokio::test]
async fn another_persons_computer_never_acts_as_me_on_the_home_paths() {
    let state = crate::server::tests::test_state();
    let id = started_here(&state);
    let mine = NewMessage { body: "mine".into(), id: Some("01-ME-9".into()), ..Default::default() };
    state.mstore.chat_post(&id, &local_person(), &mine, 2).unwrap();
    let them = peer("install-them", ME, "Pat");
    let ids = ids_of(ME, &them);
    let change = |change: WireChange| WireOp::Change { v: WIRE_VERSION, conversation: id.clone(), message: "01-ME-9".into(), change };
    let ops = [
        WireOp::Post { v: WIRE_VERSION, message: message("01-THEM-1", &id, ME, "as you") },
        change(WireChange::Edit { body: "rewritten".into() }),
        change(WireChange::Delete),
        WireOp::Members { v: WIRE_VERSION, conversation: id.clone(), change: crate::backend::chat::wire::WireMembers::Add { person: "loc:dee".into(), name: "Dee".into() } },
    ];
    for op in ops {
        assert!(apply(&state, &them, &ids, op.clone()).is_err(), "{op:?}");
    }
    assert_eq!(state.mstore.chat_message("01-ME-9", &local_person()).unwrap().body, "mine");
}

/// A file in a conversation another computer keeps is sent only to that computer.
#[tokio::test]
async fn a_file_in_a_copied_conversation_is_sent_only_to_its_keeper() {
    let state = crate::server::tests::test_state();
    let id = "01-COPY".to_string();
    copy_of(&state, &id, "install-bob");
    let file = "ab".repeat(32);
    let attachments = vec![crate::backend::chat::ChatAttachmentRef { hash: file.clone(), name: "notes.txt".into() }];
    state.mstore.chat_post(&id, &local_person(), &NewMessage { attachments, sending: true, ..Default::default() }, 6).unwrap();
    let cy = peer("install-cy", "loc:cy", "Cy");
    let answer = serve_file(&state, &cy, &ids_of(ME, &cy), &file, 0).await;
    assert_eq!((answer.ok, answer.why.as_str()), (false, "that file is not one you may read here"));
}
