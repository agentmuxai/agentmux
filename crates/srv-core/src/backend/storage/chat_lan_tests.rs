// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! What Chat keeps for a conversation that more than one machine has (`chat_lan.rs`): the copy a member's machine holds, the
//! ids and dates a message from another machine keeps, the outbox, and what is refused in a shared conversation.

use super::chat::{NewConversation, NewMessage};
use crate::backend::chat::{ChatAttachment, ChatAttachmentKind, ChatAttachmentRef};
use super::chat_lan::{Mirror, MAX_OUTBOX_PER_INSTALL, OUTBOX_KEEP_MS};
use super::store::Store;
use crate::backend::chat::{ChatConversationKind, ChatError, ChatMessageState, ChatPrincipal, ChatPrincipalKind, ChatRole};

fn person(id: &str) -> ChatPrincipal {
    ChatPrincipal { kind: ChatPrincipalKind::Person, id: id.to_string(), name: id.to_string() }
}

fn me() -> ChatPrincipal {
    crate::backend::chat::local_person()
}

fn store() -> Store {
    Store::open_in_memory().unwrap()
}

fn mirror(id: &str, kind: ChatConversationKind, name: &str, members: &[(&ChatPrincipal, ChatRole)]) -> Mirror {
    Mirror { id: id.to_string(), kind, name: name.to_string(), topic: String::new(), created: 50, members: members.iter().map(|(p, r)| ((*p).clone(), *r)).collect() }
}

#[test]
fn a_copy_is_made_by_the_home_updated_by_it_and_ended_when_the_person_is_not_listed() {
    let s = store();
    let (bob, cy) = (person("loc_bob"), person("loc_cy"));
    let group = mirror("G1", ChatConversationKind::Group, "", &[(&bob, ChatRole::Member), (&me(), ChatRole::Member), (&cy, ChatRole::Member)]);
    let made = s.chat_mirror_conversation(&group, "install-bob", &me(), 100).unwrap().unwrap();
    assert_eq!(made.members.len(), 3);
    assert_eq!(s.chat_home("G1").unwrap().as_deref(), Some("install-bob"));
    assert!(s.chat_is_shared("G1").unwrap());
    // The home changes who is in it: one goes, one comes.
    let dee = person("loc_dee");
    let next = mirror("G1", ChatConversationKind::Group, "Crew", &[(&bob, ChatRole::Member), (&me(), ChatRole::Member), (&dee, ChatRole::Member)]);
    let updated = s.chat_mirror_conversation(&next, "install-bob", &me(), 200).unwrap().unwrap();
    assert_eq!((updated.name.as_str(), updated.members.len()), ("Crew", 3));
    assert!(updated.members.iter().all(|m| m.principal.key() != "person:loc_cy"));
    // Another machine cannot take it over, nor change what kind it is.
    assert!(matches!(s.chat_mirror_conversation(&next, "install-other", &me(), 300), Err(ChatError::Forbidden(_))));
    let as_channel = mirror("G1", ChatConversationKind::Channel, "x", &[(&me(), ChatRole::Owner)]);
    assert!(matches!(s.chat_mirror_conversation(&as_channel, "install-bob", &me(), 300), Err(ChatError::Forbidden(_))));
    // Not listed any more: the copy goes.
    let gone = mirror("G1", ChatConversationKind::Group, "Crew", &[(&bob, ChatRole::Member), (&dee, ChatRole::Member)]);
    assert!(s.chat_mirror_conversation(&gone, "install-bob", &me(), 400).unwrap().is_none());
    assert!(s.chat_conversations(&me()).unwrap().is_empty());
}

#[test]
fn a_copy_never_takes_the_name_of_a_channel_made_here_nor_is_a_system_conversation() {
    let s = store();
    let local = NewConversation { kind: ChatConversationKind::Channel, name: Some("ops".into()), topic: None, members: vec![] };
    s.chat_conversation_create(&local, &me(), 10).unwrap();
    let theirs = mirror("C9", ChatConversationKind::Channel, "ops", &[(&person("loc_bob"), ChatRole::Owner), (&me(), ChatRole::Member)]);
    assert!(s.chat_mirror_conversation(&theirs, "install-bob", &me(), 20).unwrap().is_some(), "two channels may be called ops, one here and one of Bob's");
    let system = mirror("S1", ChatConversationKind::System, "feed", &[(&me(), ChatRole::Member)]);
    assert!(matches!(s.chat_mirror_conversation(&system, "install-bob", &me(), 30), Err(ChatError::Forbidden(_))));
    assert!(s.chat_mirror_conversation(&theirs, "", &me(), 30).is_err(), "a home is an install");
}

#[test]
fn a_message_from_another_machine_keeps_its_id_and_its_date_and_is_stored_once() {
    let s = store();
    let bob = person("loc_bob");
    s.chat_mirror_conversation(&mirror("G1", ChatConversationKind::Group, "", &[(&bob, ChatRole::Member), (&me(), ChatRole::Member), (&person("loc_cy"), ChatRole::Member)]), "install-bob", &me(), 100).unwrap();
    let theirs = NewMessage { body: "hello".into(), id: Some("01HZ-BOB-1".into()), created: Some(1_000), ..Default::default() };
    let (stored, inserted) = s.chat_post("G1", &bob, &theirs, 5_000).unwrap();
    assert!(inserted);
    assert_eq!((stored.id.as_str(), stored.created, stored.state), ("01HZ-BOB-1", 1_000, ChatMessageState::Delivered));
    // The same message again (a retry) stores nothing and answers the one there.
    let (again, inserted) = s.chat_post("G1", &bob, &theirs, 6_000).unwrap();
    assert!(!inserted);
    assert_eq!(again.id, stored.id);
    // A date far ahead is held to a few minutes from now; an id that is not an id is refused.
    let ahead = NewMessage { body: "later".into(), id: Some("01HZ-BOB-2".into()), created: Some(i64::MAX / 2), ..Default::default() };
    assert_eq!(s.chat_post("G1", &bob, &ahead, 7_000).unwrap().0.created, 7_000 + 5 * 60 * 1000);
    let bad = NewMessage { body: "x".into(), id: Some("a,b".into()), ..Default::default() };
    assert!(matches!(s.chat_post("G1", &bob, &bad, 8_000), Err(ChatError::Invalid(_))));
    // Someone who is not in the conversation cannot post in it, and an id cannot be reused in another conversation.
    assert_eq!(s.chat_post("G1", &person("loc_eve"), &NewMessage { body: "hi".into(), ..Default::default() }, 9_000).unwrap_err(), ChatError::NotMember);
    let other = NewConversation { kind: ChatConversationKind::Group, name: None, topic: None, members: vec![person("a"), person("b")] };
    let g2 = s.chat_conversation_create(&other, &me(), 10).unwrap().id;
    assert!(matches!(s.chat_post(&g2, &me(), &theirs, 9_500), Err(ChatError::Invalid(_))));
}

#[test]
fn my_own_message_in_a_copy_waits_for_the_home_and_is_then_delivered_or_failed() {
    let s = store();
    s.chat_mirror_conversation(&mirror("G1", ChatConversationKind::Group, "", &[(&person("loc_bob"), ChatRole::Member), (&me(), ChatRole::Member), (&person("loc_cy"), ChatRole::Member)]), "install-bob", &me(), 100).unwrap();
    let mine = NewMessage { body: "on my way".into(), sending: true, ..Default::default() };
    let (stored, _) = s.chat_post("G1", &me(), &mine, 200).unwrap();
    assert_eq!(stored.state, ChatMessageState::Sending);
    assert_eq!(s.chat_message_state_set(&stored.id, ChatMessageState::Held).unwrap().state, ChatMessageState::Held);
    assert_eq!(s.chat_message_state_set(&stored.id, ChatMessageState::Delivered).unwrap().state, ChatMessageState::Delivered);
    // Once taken it stays delivered: another machine of the person that does not answer does not undo it.
    assert_eq!(s.chat_message_state_set(&stored.id, ChatMessageState::Held).unwrap().state, ChatMessageState::Delivered);
    assert_eq!(s.chat_message_state_set(&stored.id, ChatMessageState::Failed).unwrap().state, ChatMessageState::Delivered);
}

#[test]
fn a_shared_conversation_refuses_a_member_change_a_copy_has_no_say_in() {
    let s = store();
    let bob = person("loc_bob");
    s.chat_mirror_conversation(&mirror("G1", ChatConversationKind::Group, "", &[(&bob, ChatRole::Member), (&me(), ChatRole::Member), (&person("loc_cy"), ChatRole::Member)]), "install-bob", &me(), 100).unwrap();
    assert!(matches!(s.chat_add_member("G1", &me(), &person("loc_dee"), 300), Err(ChatError::Forbidden(_))), "only the home changes who is in it");
    assert!(matches!(s.chat_remove_member("G1", &me(), "person:local"), Err(ChatError::Forbidden(_))));
    // A conversation made here with a person of another machine in it is shared too; one with local people only is not.
    let with_bob = NewConversation { kind: ChatConversationKind::Group, name: None, topic: None, members: vec![bob.clone(), person("loc_cy")] };
    let mine = s.chat_conversation_create(&with_bob, &me(), 400).unwrap().id;
    assert!(s.chat_is_shared(&mine).unwrap());
    assert_eq!(s.chat_home(&mine).unwrap(), None, "this machine is the home of what it started");
    let plain = NewConversation { kind: ChatConversationKind::Group, name: None, topic: None, members: vec![person("a"), person("b")] };
    let local = s.chat_conversation_create(&plain, &me(), 700).unwrap().id;
    assert!(!s.chat_is_shared(&local).unwrap());
    let (note, _) = s.chat_post(&local, &me(), &NewMessage { body: "x".into(), ..Default::default() }, 800).unwrap();
    assert!(s.chat_edit(&note.id, &me(), "y", 900).is_ok());
}

#[test]
fn the_outbox_keeps_order_per_peer_drops_the_oldest_when_full_and_lets_go_of_what_is_old_or_unpaired() {
    let s = store();
    assert!(s.chat_outbox_add("peer-a", "one", Some("m1"), 1_000).unwrap().is_empty());
    s.chat_outbox_add("peer-a", "two", None, 2_000).unwrap();
    s.chat_outbox_add("peer-b", "other", Some("m9"), 2_500).unwrap();
    let rows = s.chat_outbox_for("peer-a", 10).unwrap();
    assert_eq!(rows.iter().map(|r| r.payload.as_str()).collect::<Vec<_>>(), vec!["one", "two"]);
    assert_eq!(s.chat_outbox_installs().unwrap(), vec!["peer-a".to_string(), "peer-b".to_string()]);
    s.chat_outbox_tried(rows[0].id).unwrap();
    assert_eq!(s.chat_outbox_for("peer-a", 1).unwrap()[0].tries, 1);
    s.chat_outbox_done(rows[0].id).unwrap();
    assert_eq!(s.chat_outbox_for("peer-a", 10).unwrap().len(), 1);
    // A peer's outbox holds so many; the oldest of what falls out is told back.
    let mut dropped = Vec::new();
    for i in 0..=MAX_OUTBOX_PER_INSTALL {
        dropped.extend(s.chat_outbox_add("peer-c", &format!("p{i}"), Some(&format!("m{i}")), 3_000 + i).unwrap());
    }
    assert_eq!(dropped, vec!["m0".to_string()]);
    assert_eq!(s.chat_outbox_for("peer-c", 1_000).unwrap().len() as i64, MAX_OUTBOX_PER_INSTALL);
    // What waited a day goes, and what carried a message names it.
    let expired = s.chat_outbox_expire(2_500 + OUTBOX_KEEP_MS + 1).unwrap();
    assert!(expired.contains(&"m9".to_string()));
    assert!(s.chat_outbox_for("peer-b", 10).unwrap().is_empty());
    // No longer paired: everything for it goes and its messages are named.
    assert_eq!(s.chat_outbox_forget("peer-c").unwrap().len() as i64, MAX_OUTBOX_PER_INSTALL);
    assert!(s.chat_outbox_installs().unwrap().is_empty() || s.chat_outbox_installs().unwrap() == vec!["peer-a".to_string()]);
}

fn with_file(hash: &str) -> NewMessage {
    NewMessage {
        body: "here".into(),
        attachments: vec![ChatAttachmentRef { hash: hash.to_string(), name: "plan.pdf".into() }],
        details: vec![ChatAttachment { hash: hash.to_string(), name: "plan.pdf".into(), mime: "application/pdf".into(), size: 10, kind: ChatAttachmentKind::File }],
        ..Default::default()
    }
}

fn dm_with(s: &Store, who: &ChatPrincipal, now_ms: i64) -> String {
    let new = NewConversation { kind: ChatConversationKind::Dm, name: None, topic: None, members: vec![who.clone()] };
    s.chat_conversation_create(&new, &me(), now_ms).unwrap().id
}

#[test]
fn a_direct_message_never_has_another_machine_for_its_home() {
    let s = store();
    let cy = person("loc_cy");
    let theirs = mirror("D1", ChatConversationKind::Dm, "", &[(&cy, ChatRole::Member), (&me(), ChatRole::Member)]);
    assert!(matches!(s.chat_mirror_conversation(&theirs, "install-bob", &me(), 10), Err(ChatError::Forbidden(_))));
    // One stored before this rule is not taken for the direct message with Cy, and goes when the store opens.
    let old = dm_with(&s, &cy, 20);
    s.conn().lock().unwrap().execute("UPDATE chat_conversation SET home_instance = 'install-bob' WHERE id = ?1", rusqlite::params![old]).unwrap();
    let (waiting, _) = s.chat_post(&old, &me(), &NewMessage { body: "x".into(), sending: true, ..Default::default() }, 30).unwrap();
    s.chat_outbox_add("install-bob", "{}", Some(&waiting.id), 30).unwrap();
    let fresh = dm_with(&s, &cy, 40);
    assert_ne!(fresh, old);
    assert_eq!(s.chat_home(&fresh).unwrap(), None);
    super::chat::apply_schema(&s.conn().lock().unwrap()).unwrap();
    let left: Vec<String> = s.chat_conversations(&me()).unwrap().into_iter().map(|c| c.id).collect();
    assert_eq!(left, vec![fresh]);
    assert!(s.chat_outbox_for("install-bob", 10).unwrap().is_empty());
}

#[test]
fn a_file_is_not_served_to_another_person_on_the_strength_of_their_own_word() {
    let s = store();
    let (bob, cy) = (person("loc_bob"), person("loc_cy"));
    let hash = "ab".repeat(32);
    // Held here from a conversation Bob is not in.
    let with_cy = dm_with(&s, &cy, 100);
    s.chat_post(&with_cy, &me(), &with_file(&hash), 110).unwrap();
    // Bob's own message names it.
    let with_bob = dm_with(&s, &bob, 200);
    s.chat_post(&with_bob, &bob, &with_file(&hash), 210).unwrap();
    assert!(!s.chat_file_visible(&hash, &bob, "install-bob").unwrap());
    // In a conversation Bob's machine keeps, it says who wrote what: only what was written here counts.
    let group = mirror("G1", ChatConversationKind::Group, "", &[(&bob, ChatRole::Member), (&me(), ChatRole::Member), (&cy, ChatRole::Member)]);
    s.chat_mirror_conversation(&group, "install-bob", &me(), 300).unwrap();
    s.chat_post("G1", &cy, &with_file(&hash), 310).unwrap();
    assert!(!s.chat_file_visible(&hash, &bob, "install-bob").unwrap());
    // What I send there, its keeper fetches.
    s.chat_post("G1", &me(), &NewMessage { sending: true, ..with_file(&hash) }, 320).unwrap();
    assert!(s.chat_file_visible(&hash, &bob, "install-bob").unwrap());
}

#[test]
fn a_file_is_read_only_by_someone_in_a_conversation_it_was_sent_to_and_from_when_they_joined() {
    let s = store();
    let (bob, eve) = (person("loc_bob"), person("loc_eve"));
    let new = NewConversation { kind: ChatConversationKind::Group, name: None, topic: None, members: vec![bob.clone(), person("loc_cy")] };
    let group = s.chat_conversation_create(&new, &me(), 100).unwrap().id;
    let hash = "ab".repeat(32);
    let sent = NewMessage {
        body: "the plan".into(),
        attachments: vec![ChatAttachmentRef { hash: hash.clone(), name: "plan.pdf".into() }],
        details: vec![ChatAttachment { hash: hash.clone(), name: "plan.pdf".into(), mime: "application/pdf".into(), size: 10, kind: ChatAttachmentKind::File }],
        ..Default::default()
    };
    let (message, _) = s.chat_post(&group, &me(), &sent, 200).unwrap();
    assert!(s.chat_file_visible(&hash, &bob, "install-bob").unwrap(), "a member reads it");
    assert!(s.chat_file_visible(&hash, &me(), "install-bob").unwrap());
    assert!(!s.chat_file_visible(&hash, &eve, "install-bob").unwrap(), "someone who is not in it does not");
    assert!(!s.chat_file_visible(&"cd".repeat(32), &bob, "install-bob").unwrap(), "nor a file that was never sent here");
    // Someone added later reads nothing sent before they came.
    s.chat_add_member(&group, &me(), &eve, 300).unwrap();
    assert!(!s.chat_file_visible(&hash, &eve, "install-bob").unwrap());
    // Deleted, the file is no one's to read through the chat.
    s.chat_delete(&message.id, &me(), 400).unwrap();
    assert!(!s.chat_file_visible(&hash, &bob, "install-bob").unwrap());
}

#[test]
fn nobody_is_added_to_a_shared_group_once_its_keepers_person_has_left() {
    let s = store();
    let (bob, cy, dee) = (person("loc_bob"), person("loc_cy"), person("loc_dee"));
    let new = NewConversation { kind: ChatConversationKind::Group, name: None, topic: None, members: vec![bob.clone(), cy] };
    let group = s.chat_conversation_create(&new, &me(), 100).unwrap().id;
    s.chat_remove_member(&group, &me(), "person:local").unwrap();
    let refused = s.chat_add_member(&group, &bob, &dee, 300).unwrap_err();
    assert!(matches!(&refused, ChatError::Forbidden(why) if why.contains("has left it, so nobody can be added")), "{refused:?}");
    assert_eq!(s.chat_conversation_any(&group).unwrap().members.len(), 2, "nobody's list changed");
}

#[test]
fn an_edit_or_a_delete_waits_more_than_a_day_for_a_peer_that_is_away() {
    use crate::backend::chat::wire::{WireChange, WireOp, WIRE_VERSION};
    let s = store();
    let delete = serde_json::to_string(&WireOp::DmChange { v: WIRE_VERSION, message: "m1".into(), change: WireChange::Delete }).unwrap();
    let edit = serde_json::to_string(&WireOp::Changed { v: WIRE_VERSION, conversation: "c".into(), message: "m2".into(), by: "acct:me".into(), change: WireChange::Edit { body: "fixed".into() } }).unwrap();
    s.chat_outbox_add("peer-a", &delete, None, 1_000).unwrap();
    s.chat_outbox_add("peer-a", "something else", Some("m3"), 1_000).unwrap();
    s.chat_outbox_add("peer-a", &edit, None, 1_000).unwrap();
    assert_eq!(s.chat_outbox_expire(1_000 + 2 * OUTBOX_KEEP_MS).unwrap(), vec!["m3".to_string()]);
    let left: Vec<String> = s.chat_outbox_for("peer-a", 10).unwrap().into_iter().map(|r| r.payload).collect();
    assert_eq!(left, vec![delete, edit]);
}
