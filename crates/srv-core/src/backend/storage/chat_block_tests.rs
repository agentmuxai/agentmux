// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! The block list (`chat_block.rs`): a block is the blocker's own, folds what the blocked principal wrote, leaves it out of the
//! blocker's counts, and refuses nothing the blocked principal does.

use super::chat::{NewConversation, NewMessage};
use super::store::Store;
use crate::backend::chat::{ChatConversationKind, ChatError, ChatPrincipal, ChatPrincipalKind};

fn person(id: &str) -> ChatPrincipal {
    ChatPrincipal { kind: ChatPrincipalKind::Person, id: id.to_string(), name: id.to_string() }
}

fn agent(id: &str) -> ChatPrincipal {
    ChatPrincipal { kind: ChatPrincipalKind::Agent, id: id.to_string(), name: id.to_string() }
}

fn say(store: &Store, conversation: &str, who: &ChatPrincipal, body: &str, at: i64) -> String {
    store.chat_post(conversation, who, &NewMessage { body: body.to_string(), ..Default::default() }, at).unwrap().0.id
}

fn channel(store: &Store, owner: &ChatPrincipal, others: Vec<ChatPrincipal>) -> String {
    let new = NewConversation { kind: ChatConversationKind::Channel, name: Some("dev".into()), topic: None, members: others };
    store.chat_conversation_create(&new, owner, 1_000).unwrap().id
}

#[test]
fn a_blocked_authors_messages_are_folded_for_the_blocker_only() {
    let s = Store::open_in_memory().unwrap();
    let (me, ana, jory) = (person("me"), person("ana"), agent("jory"));
    let c = channel(&s, &me, vec![ana.clone(), jory.clone()]);
    let from_ana = say(&s, &c, &ana, "hello", 10);
    let from_jory = say(&s, &c, &jory, "hi", 11);
    s.chat_block(&me, "person:ana", 20).unwrap();

    let mine = s.chat_read(&c, &me, None, None, None).unwrap().messages;
    let folded: Vec<_> = mine.iter().map(|m| (m.id.clone(), m.collapsed)).collect();
    assert_eq!(folded, vec![(from_ana.clone(), true), (from_jory.clone(), false)]);
    assert!(s.chat_message(&from_ana, &me).unwrap().collapsed);
    // Everyone else reads it as it was: the block is the blocker's own.
    let theirs = s.chat_read(&c, &jory, None, None, None).unwrap().messages;
    assert!(theirs.iter().all(|m| !m.collapsed));
    assert!(!s.chat_message(&from_ana, &ana).unwrap().collapsed);
}

#[test]
fn a_blocked_authors_messages_do_not_count_as_unread_or_mentions() {
    let s = Store::open_in_memory().unwrap();
    let (me, ana, jory) = (person("me"), person("ana"), agent("jory"));
    let c = channel(&s, &me, vec![ana.clone(), jory.clone()]);
    let note = NewMessage { body: "for you".into(), mentions: vec!["person:me".into()], ..Default::default() };
    s.chat_post(&c, &ana, &note, 10).unwrap();
    s.chat_post(&c, &jory, &note, 11).unwrap();
    assert_eq!((s.chat_unread(&c, &me).unwrap().unread, s.chat_unread(&c, &me).unwrap().mentions), (2, 2));
    s.chat_block(&me, "person:ana", 20).unwrap();
    let after = s.chat_unread(&c, &me).unwrap();
    assert_eq!((after.unread, after.mentions), (1, 1), "only the agent's message still counts");
    s.chat_unblock(&me, "person:ana").unwrap();
    assert_eq!(s.chat_unread(&c, &me).unwrap().unread, 2);
}

#[test]
fn blocking_refuses_nothing_the_blocked_principal_does_and_changes_no_membership() {
    let s = Store::open_in_memory().unwrap();
    let (me, jory) = (person("me"), agent("jory"));
    let new = NewConversation { kind: ChatConversationKind::Dm, name: None, topic: None, members: vec![jory.clone()] };
    let dm = s.chat_conversation_create(&new, &me, 10).unwrap().id;
    s.chat_block(&me, "agent:jory", 20).unwrap();
    // The blocked agent still posts (a refusal would tell it that it is blocked) and is still a member.
    let m = s.chat_post(&dm, &jory, &NewMessage { body: "still here".into(), ..Default::default() }, 30).unwrap().0;
    assert_eq!(m.author.key(), "agent:jory");
    assert_eq!(s.chat_conversation_for(&dm, &me).unwrap().members.len(), 2);
    assert!(s.chat_read(&dm, &me, None, None, None).unwrap().messages[0].collapsed);
}

#[test]
fn only_a_person_blocks_and_never_themselves_and_the_list_is_the_blockers_own() {
    let s = Store::open_in_memory().unwrap();
    let (me, ana, jory) = (person("me"), person("ana"), agent("jory"));
    assert!(matches!(s.chat_block(&jory, "person:ana", 1), Err(ChatError::Forbidden(_))), "an agent has no block list");
    assert!(matches!(s.chat_block(&me, "person:me", 1), Err(ChatError::Invalid(_))));
    for bad in ["ana", "person:", "person:a,b", "robot:x"] {
        assert!(matches!(s.chat_block(&me, bad, 1), Err(ChatError::Invalid(_))), "{bad:?}");
    }
    s.chat_block(&me, "person:ana", 5).unwrap();
    s.chat_block(&me, "person:ana", 6).unwrap();
    s.chat_block(&me, "agent:jory", 7).unwrap();
    let keys: Vec<_> = s.chat_blocks(&me).unwrap().iter().map(|p| p.key()).collect();
    assert_eq!(keys, vec!["agent:jory", "person:ana"], "most recent first, once each");
    assert!(s.chat_blocks(&ana).unwrap().is_empty(), "ana does not see, or inherit, my list");
    s.chat_unblock(&me, "agent:jory").unwrap();
    s.chat_unblock(&me, "agent:jory").unwrap();
    assert_eq!(s.chat_blocks(&me).unwrap().len(), 1);
}

#[test]
fn search_and_the_callers_own_actions_answer_a_blocked_authors_message_folded() {
    let s = Store::open_in_memory().unwrap();
    let (me, ana) = (person("me"), person("ana"));
    let c = channel(&s, &me, vec![ana.clone()]);
    let theirs = say(&s, &c, &ana, "needle", 10);
    s.chat_block(&me, "person:ana", 20).unwrap();
    assert!(s.chat_search(&c, &me, "needle", None, None).unwrap().messages[0].collapsed);
    // A reaction, and the owner's delete, answer the message as the caller reads it, so a pane does not unfold it.
    assert!(s.chat_react(&theirs, &me, "+1", true, 30).unwrap().collapsed);
    assert!(s.chat_delete(&theirs, &me, 40).unwrap().collapsed);
    assert!(!s.chat_search(&c, &ana, "needle", None, None).unwrap().messages.iter().any(|m| m.collapsed));
}
