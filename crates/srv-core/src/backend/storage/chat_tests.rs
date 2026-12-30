// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! The Chat store (`chat.rs`): conversations, members, messages, unread counts and the rules of who may do what.

use super::chat::{NewConversation, NewMessage};
use super::store::Store;
use crate::backend::chat::{
    ChatAttachmentRef, ChatConversationKind, ChatError, ChatMessageState, ChatPrincipal, ChatPrincipalKind, ChatRole, MAX_MEMBERS,
};

fn person(id: &str) -> ChatPrincipal {
    ChatPrincipal { kind: ChatPrincipalKind::Person, id: id.to_string(), name: id.to_string() }
}

fn agent(id: &str) -> ChatPrincipal {
    ChatPrincipal { kind: ChatPrincipalKind::Agent, id: id.to_string(), name: id.to_string() }
}

fn store() -> Store {
    Store::open_in_memory().unwrap()
}

fn channel(store: &Store, name: &str, owner: &ChatPrincipal, others: Vec<ChatPrincipal>) -> String {
    let new = NewConversation { kind: ChatConversationKind::Channel, name: Some(name.to_string()), topic: None, members: others };
    store.chat_conversation_create(&new, owner, 1_000).unwrap().id
}

fn say(store: &Store, conversation: &str, who: &ChatPrincipal, body: &str, at: i64) -> String {
    let new = NewMessage { body: body.to_string(), ..Default::default() };
    store.chat_post(conversation, who, &new, at).unwrap().0.id
}

#[test]
fn a_channel_has_a_unique_name_and_its_creator_owns_it() {
    let s = store();
    let me = person("me");
    let new = NewConversation { kind: ChatConversationKind::Channel, name: Some("Build".into()), topic: Some("the build".into()), members: vec![agent("jory")] };
    let c = s.chat_conversation_create(&new, &me, 10).unwrap();
    assert_eq!((c.kind, c.name.as_str(), c.topic.as_str()), (ChatConversationKind::Channel, "Build", "the build"));
    let roles: Vec<_> = c.members.iter().map(|m| (m.principal.key(), m.role)).collect();
    assert_eq!(roles, vec![("person:me".to_string(), ChatRole::Owner), ("agent:jory".to_string(), ChatRole::Member)]);
    let again = NewConversation { name: Some("build".into()), ..new.clone() };
    assert!(matches!(s.chat_conversation_create(&again, &person("other"), 11), Err(ChatError::Invalid(why)) if why.contains("already a channel")));
    let unnamed = NewConversation { name: None, ..new };
    assert!(s.chat_conversation_create(&unnamed, &me, 12).is_err());
}

#[test]
fn a_direct_message_is_between_two_and_is_made_once() {
    let s = store();
    let (me, jory) = (person("me"), agent("jory"));
    let new = NewConversation { kind: ChatConversationKind::Dm, name: None, topic: None, members: vec![jory.clone()] };
    let first = s.chat_conversation_create(&new, &me, 10).unwrap();
    let second = s.chat_conversation_create(&new, &me, 20).unwrap();
    assert_eq!(first.id, second.id, "the same two have one direct message");
    // From the other side too.
    let back = NewConversation { members: vec![me.clone()], ..new.clone() };
    assert_eq!(s.chat_conversation_create(&back, &jory, 30).unwrap().id, first.id);
    for members in [vec![], vec![jory.clone(), person("x")]] {
        let bad = NewConversation { members, ..new.clone() };
        assert!(s.chat_conversation_create(&bad, &me, 40).is_err());
    }
}

#[test]
fn a_group_has_three_or_more_and_an_agent_brings_in_no_other_agent() {
    let s = store();
    let me = person("me");
    let group = NewConversation { kind: ChatConversationKind::Group, name: None, topic: None, members: vec![person("a"), person("b")] };
    let c = s.chat_conversation_create(&group, &me, 10).unwrap();
    assert_eq!(c.members.len(), 3);
    assert!(c.members.iter().all(|m| m.role == ChatRole::Member));
    assert!(s.chat_conversation_create(&NewConversation { members: vec![person("a")], ..group.clone() }, &me, 11).is_err());
    let by_agent = NewConversation { kind: ChatConversationKind::Group, members: vec![agent("x"), person("p")], ..group.clone() };
    assert!(matches!(s.chat_conversation_create(&by_agent, &agent("jory"), 12), Err(ChatError::Forbidden(_))));
    let system = NewConversation { kind: ChatConversationKind::System, ..group };
    assert!(matches!(s.chat_conversation_create(&system, &me, 13), Err(ChatError::Forbidden(_))));
}

#[test]
fn only_a_member_reads_or_posts() {
    let s = store();
    let (me, other) = (person("me"), person("other"));
    let c = channel(&s, "dev", &me, vec![]);
    let new = NewMessage { body: "hi".into(), ..Default::default() };
    assert_eq!(s.chat_post(&c, &other, &new, 5).unwrap_err(), ChatError::NotMember);
    assert_eq!(s.chat_read(&c, &other, None, None, None).unwrap_err(), ChatError::NotMember);
    assert!(matches!(s.chat_post("nope", &me, &new, 5), Err(ChatError::NotFound(_))));
    assert!(s.chat_conversations(&other).unwrap().is_empty());
    assert_eq!(s.chat_conversations(&me).unwrap().len(), 1);
}

#[test]
fn a_post_is_stored_in_order_and_answers_the_same_client_id_once() {
    let s = store();
    let me = person("me");
    let c = channel(&s, "dev", &me, vec![]);
    let new = NewMessage { body: "one".into(), client_id: Some("k1".into()), ..Default::default() };
    let (a, fresh) = s.chat_post(&c, &me, &new, 10).unwrap();
    assert!(fresh);
    assert_eq!((a.body.as_str(), a.state, a.created), ("one", ChatMessageState::Delivered, 10));
    let (again, fresh) = s.chat_post(&c, &me, &new, 11).unwrap();
    assert!(!fresh);
    assert_eq!(again.id, a.id);
    say(&s, &c, &me, "two", 12);
    let page = s.chat_read(&c, &me, None, None, None).unwrap();
    assert_eq!(page.messages.iter().map(|m| m.body.as_str()).collect::<Vec<_>>(), vec!["one", "two"]);
    assert!(!page.has_older && !page.has_newer);
}

#[test]
fn a_post_refuses_empty_long_sensitive_and_foreign_replies() {
    let s = store();
    let me = person("me");
    let c = channel(&s, "dev", &me, vec![]);
    let d = channel(&s, "other", &me, vec![]);
    let post = |body: &str, reply: Option<String>| s.chat_post(&c, &me, &NewMessage { body: body.into(), reply_to: reply, ..Default::default() }, 5);
    assert!(post("  ", None).is_err());
    assert_eq!(post("my password is hunter2", None).unwrap_err(), ChatError::Sensitive);
    let elsewhere = say(&s, &d, &me, "x", 6);
    assert!(post("answer", Some(elsewhere)).is_err());
    let here = say(&s, &c, &me, "question", 7);
    assert_eq!(post("answer", Some(here.clone())).unwrap().0.reply_to, Some(here));
}

#[test]
fn pages_run_oldest_first_and_say_what_lies_beyond() {
    let s = store();
    let me = person("me");
    let c = channel(&s, "dev", &me, vec![]);
    let ids: Vec<String> = (1..=5).map(|i| say(&s, &c, &me, &format!("m{i}"), 1_000 + i)).collect();
    let bodies = |p: &super::chat::MessagePage| p.messages.iter().map(|m| m.body.clone()).collect::<Vec<_>>();
    let newest = s.chat_read(&c, &me, None, None, Some(2)).unwrap();
    assert_eq!((bodies(&newest), newest.has_older, newest.has_newer), (vec!["m4".into(), "m5".into()], true, false));
    let older = s.chat_read(&c, &me, Some(&ids[3]), None, Some(2)).unwrap();
    assert_eq!((bodies(&older), older.has_older, older.has_newer), (vec!["m2".into(), "m3".into()], true, true));
    let oldest = s.chat_read(&c, &me, Some(&ids[1]), None, Some(2)).unwrap();
    assert_eq!((bodies(&oldest), oldest.has_older, oldest.has_newer), (vec!["m1".into()], false, true));
    let newer = s.chat_read(&c, &me, None, Some(&ids[1]), Some(2)).unwrap();
    assert_eq!((bodies(&newer), newer.has_older, newer.has_newer), (vec!["m3".into(), "m4".into()], true, true));
    assert!(s.chat_read(&c, &me, Some("missing"), None, None).is_err());
}

#[test]
fn a_page_is_in_the_order_written_however_the_messages_arrived() {
    let s = store();
    let (me, other) = (person("me"), person("other"));
    let c = channel(&s, "dev", &me, vec![other.clone()]);
    // A computer that was away gets the newest first, then the older ones it catches up on, then what is said now.
    for (at, id) in ["01A", "01E", "01F", "01G", "01B", "01C", "01D", "01H"].into_iter().enumerate() {
        s.chat_post(&c, &other, &NewMessage { body: format!("note {id}"), id: Some(id.into()), ..Default::default() }, 10 + at as i64).unwrap();
    }
    let ids = |messages: &[crate::backend::chat::ChatMessage]| messages.iter().map(|m| m.id.clone()).collect::<Vec<_>>();
    let page = |before: Option<&str>, after: Option<&str>| {
        let p = s.chat_read(&c, &me, before, after, Some(3)).unwrap();
        (ids(&p.messages).join(" "), p.has_older, p.has_newer)
    };
    assert_eq!(page(None, None), ("01F 01G 01H".to_string(), true, false));
    assert_eq!(page(Some("01F"), None), ("01C 01D 01E".to_string(), true, true));
    assert_eq!(page(Some("01C"), None), ("01A 01B".to_string(), false, true));
    // `after` is what has arrived since that message, so a late one is not missed. Such a page is in the order of arrival:
    // its last message is the one to go on from, and nothing comes twice.
    assert_eq!(page(None, Some("01B")), ("01C 01D 01H".to_string(), true, false));
    assert_eq!(page(None, Some("01G")), ("01B 01C 01D".to_string(), true, true));
    assert_eq!(page(None, Some("01F")), ("01G 01B 01C".to_string(), true, true));
    assert_eq!(page(None, Some("01C")), ("01D 01H".to_string(), true, false));
    let found = s.chat_search(&c, &me, "note", Some("01F"), Some(3)).unwrap();
    assert_eq!((ids(&found.messages).join(" "), found.has_more), ("01E 01D 01C".to_string(), true));
}

#[test]
fn a_member_reads_history_only_from_the_time_they_joined() {
    let s = store();
    let (me, late) = (person("me"), person("late"));
    let c = channel(&s, "dev", &me, vec![]);
    say(&s, &c, &me, "before", 1_100);
    s.chat_add_member(&c, &me, &late, 2_000).unwrap();
    say(&s, &c, &me, "after", 2_100);
    let page = s.chat_read(&c, &late, None, None, None).unwrap();
    assert_eq!(page.messages.iter().map(|m| m.body.as_str()).collect::<Vec<_>>(), vec!["after"]);
    assert!(!page.has_older, "the history before the join is not there to page to");
}

#[test]
fn unread_counts_leave_out_your_own_and_deleted_messages_and_count_mentions() {
    let s = store();
    let (me, jory) = (person("me"), agent("jory"));
    let c = channel(&s, "dev", &me, vec![jory.clone()]);
    say(&s, &c, &me, "mine", 9);
    let first = say(&s, &c, &jory, "one", 10);
    // Ids sort by the millisecond they are made in: what follows must sort after `first`, which is read up to below.
    std::thread::sleep(std::time::Duration::from_millis(2));
    let mention = NewMessage { body: "for you".into(), mentions: vec!["person:me".into(), "bogus".into()], ..Default::default() };
    let (second, _) = s.chat_post(&c, &jory, &mention, 11).unwrap();
    assert_eq!(second.mentions, vec!["person:me".to_string()], "a mention that names no principal is dropped");
    let doomed = say(&s, &c, &jory, "oops", 13);
    let counts = s.chat_unread(&c, &me).unwrap();
    assert_eq!((counts.unread, counts.mentions), (3, 1), "their three, not the one of mine");
    s.chat_delete(&doomed, &jory, 14).unwrap();
    assert_eq!(s.chat_unread(&c, &me).unwrap().unread, 2);
    let after_first = s.chat_mark_read(&c, &me, &first).unwrap();
    assert_eq!((after_first.unread, after_first.mentions), (1, 1));
    // Never moves back.
    let back = s.chat_mark_read(&c, &me, &first).unwrap();
    assert_eq!(back.unread, 1);
    let listed = s.chat_conversations(&me).unwrap();
    assert_eq!((listed[0].unread, listed[0].mentions), (1, 1));
}

#[test]
fn only_the_author_edits_and_a_deleted_message_stays_as_a_tombstone() {
    let s = store();
    let (me, jory) = (person("me"), agent("jory"));
    let c = channel(&s, "dev", &me, vec![jory.clone()]);
    let id = say(&s, &c, &jory, "draft", 10);
    assert!(matches!(s.chat_edit(&id, &me, "mine now", 11), Err(ChatError::Forbidden(_))));
    let edited = s.chat_edit(&id, &jory, "final", 12).unwrap();
    assert_eq!((edited.body.as_str(), edited.edited), ("final", Some(12)));
    let withfile = s
        .chat_post(&c, &jory, &NewMessage { body: "file".into(), attachments: vec![ChatAttachmentRef { hash: "abc".into(), name: "shot.png".into() }], ..Default::default() }, 13)
        .unwrap()
        .0;
    assert_eq!(withfile.attachments.len(), 1);
    // The channel's owner deletes another's message; the tombstone has no text, no attachments, no reactions.
    s.chat_react(&withfile.id, &me, "👍", true, 14).unwrap();
    let gone = s.chat_delete(&withfile.id, &me, 15).unwrap();
    assert!(gone.deleted && gone.body.is_empty() && gone.attachments.is_empty() && gone.reactions.is_empty());
    assert!(matches!(s.chat_edit(&withfile.id, &jory, "back", 16), Err(ChatError::Forbidden(_))));
    // A plain member cannot delete another's message.
    assert!(matches!(s.chat_delete(&id, &person("x"), 17), Err(ChatError::NotMember)));
    let mine = say(&s, &c, &me, "mine", 18);
    assert!(matches!(s.chat_delete(&mine, &jory, 19), Err(ChatError::Forbidden(_))));
}

#[test]
fn reactions_are_one_per_person_per_emoji_and_can_be_taken_back() {
    let s = store();
    let (me, jory) = (person("me"), agent("jory"));
    let c = channel(&s, "dev", &me, vec![jory.clone()]);
    let id = say(&s, &c, &me, "ship it", 10);
    s.chat_react(&id, &jory, "🚀", true, 11).unwrap();
    s.chat_react(&id, &jory, "🚀", true, 12).unwrap();
    let m = s.chat_react(&id, &me, "🚀", true, 13).unwrap();
    assert_eq!(m.reactions.len(), 1);
    assert_eq!(m.reactions[0].by, vec!["agent:jory".to_string(), "person:me".to_string()]);
    let m = s.chat_react(&id, &jory, "🚀", false, 14).unwrap();
    assert_eq!(m.reactions[0].by, vec!["person:me".to_string()]);
    let m = s.chat_react(&id, &me, "🚀", false, 15).unwrap();
    assert!(m.reactions.is_empty());
    assert!(s.chat_react(&id, &me, "", true, 16).is_err());
    assert!(s.chat_react(&id, &me, "a very long reaction text", true, 16).is_err());
}

#[test]
fn who_may_add_a_member() {
    let s = store();
    let (me, jory, p2) = (person("me"), agent("jory"), person("p2"));
    let c = channel(&s, "dev", &me, vec![jory.clone(), p2.clone()]);
    // Only the channel's owner adds; an agent adds nobody.
    assert!(matches!(s.chat_add_member(&c, &p2, &person("p3"), 5), Err(ChatError::Forbidden(_))));
    assert!(matches!(s.chat_add_member(&c, &jory, &person("p3"), 5), Err(ChatError::Forbidden(_))));
    assert_eq!(s.chat_add_member(&c, &me, &agent("fenn"), 6).unwrap().members.len(), 4);
    // Adding someone already in is not an error and not a second row.
    assert_eq!(s.chat_add_member(&c, &me, &p2, 7).unwrap().members.len(), 4);
    // In a group any member (a person) may add; an agent may not.
    let group = NewConversation { kind: ChatConversationKind::Group, name: None, topic: None, members: vec![p2.clone(), jory.clone()] };
    let g = s.chat_conversation_create(&group, &me, 8).unwrap().id;
    assert_eq!(s.chat_add_member(&g, &p2, &person("p4"), 9).unwrap().members.len(), 4);
    assert!(matches!(s.chat_add_member(&g, &jory, &person("p5"), 9), Err(ChatError::Forbidden(_))));
    // Not a direct message.
    let dm = s.chat_conversation_create(&NewConversation { kind: ChatConversationKind::Dm, name: None, topic: None, members: vec![jory] }, &me, 10).unwrap().id;
    assert!(matches!(s.chat_add_member(&dm, &me, &person("p6"), 11), Err(ChatError::Forbidden(_))));
}

#[test]
fn a_conversation_holds_at_most_the_member_cap() {
    let s = store();
    let me = person("me");
    let c = channel(&s, "big", &me, vec![]);
    for i in 1..MAX_MEMBERS {
        s.chat_add_member(&c, &me, &person(&format!("p{i}")), 10).unwrap();
    }
    assert!(matches!(s.chat_add_member(&c, &me, &person("one-too-many"), 11), Err(ChatError::Invalid(_))));
}

#[test]
fn leaving_and_removing() {
    let s = store();
    let (me, jory, p2) = (person("me"), agent("jory"), person("p2"));
    let c = channel(&s, "dev", &me, vec![jory.clone(), p2.clone()]);
    // A member removes only themselves.
    assert!(matches!(s.chat_remove_member(&c, &p2, "agent:jory"), Err(ChatError::Forbidden(_))));
    assert_eq!(s.chat_remove_member(&c, &p2, "person:p2").unwrap(), None);
    assert_eq!(s.chat_remove_member(&c, &me, "person:p2").unwrap_err(), ChatError::NotFound("that member".into()));
    // The owner removes another.
    let after = s.chat_remove_member(&c, &me, "agent:jory").unwrap().unwrap();
    assert_eq!(after.members.len(), 1);
    // The owner leaving with nobody left ends the conversation.
    assert_eq!(s.chat_remove_member(&c, &me, "person:me").unwrap(), None);
    assert!(matches!(s.chat_conversation_for(&c, &me), Err(ChatError::NotFound(_))));
    assert!(s.chat_remove_member("x", &me, "bad").is_err());
}

#[test]
fn an_owner_who_leaves_hands_the_channel_to_the_member_who_joined_first() {
    let s = store();
    let (me, a, b) = (person("me"), person("a"), person("b"));
    let c = channel(&s, "dev", &me, vec![]);
    s.chat_add_member(&c, &me, &a, 2_000).unwrap();
    s.chat_add_member(&c, &me, &b, 3_000).unwrap();
    assert_eq!(s.chat_remove_member(&c, &me, "person:me").unwrap(), None);
    let now = s.chat_conversation_for(&c, &a).unwrap();
    let owners: Vec<_> = now.members.iter().filter(|m| m.role == ChatRole::Owner).map(|m| m.principal.key()).collect();
    assert_eq!(owners, vec!["person:a".to_string()]);
    // A direct message cannot be left.
    let dm = s.chat_conversation_create(&NewConversation { kind: ChatConversationKind::Dm, name: None, topic: None, members: vec![a] }, &b, 4_000).unwrap().id;
    assert!(matches!(s.chat_remove_member(&dm, &b, "person:b"), Err(ChatError::Forbidden(_))));
}

#[test]
fn muting_is_each_members_own() {
    let s = store();
    let (me, jory) = (person("me"), agent("jory"));
    let c = channel(&s, "dev", &me, vec![jory.clone()]);
    assert!(s.chat_mute(&c, &me, true).unwrap().muted);
    assert!(!s.chat_conversation_for(&c, &jory).unwrap().muted);
    assert!(!s.chat_mute(&c, &me, false).unwrap().muted);
}

#[test]
fn a_system_conversation_is_made_once_and_anyone_posts_in_it() {
    let s = store();
    let (me, jory) = (person("me"), agent("jory"));
    let a = s.chat_system_ensure("repo:agentmuxai/agentmux", "agentmuxai/agentmux", 7, 10).unwrap();
    let b = s.chat_system_ensure("repo:agentmuxai/agentmux", "ignored", 7, 20).unwrap();
    assert_eq!(a, b);
    say(&s, &a, &jory, "heads up", 30);
    let listed = s.chat_conversations(&me).unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!((listed[0].kind, listed[0].retention_days, listed[0].system_ref.as_deref()), (ChatConversationKind::System, 7, Some("repo:agentmuxai/agentmux")));
    assert_eq!(s.chat_read(&a, &me, None, None, None).unwrap().messages.len(), 1);
    assert!(matches!(s.chat_add_member(&a, &me, &jory, 40), Err(ChatError::Forbidden(_))));
}

#[test]
fn conversations_are_listed_by_latest_activity() {
    let s = store();
    let me = person("me");
    let old = channel(&s, "old", &me, vec![]);
    let new = channel(&s, "new", &me, vec![]);
    say(&s, &old, &me, "late word", 5_000);
    let names: Vec<_> = s.chat_conversations(&me).unwrap().into_iter().map(|c| c.name).collect();
    assert_eq!(names, vec!["old".to_string(), "new".to_string()]);
    let _ = new;
}

#[test]
fn writing_marks_the_conversation_read_and_a_new_member_starts_with_nothing_unread() {
    let s = store();
    let (me, jory, late) = (person("me"), agent("jory"), person("late"));
    let c = channel(&s, "dev", &me, vec![jory.clone()]);
    say(&s, &c, &jory, "one", 10);
    say(&s, &c, &jory, "two", 11);
    assert_eq!(s.chat_unread(&c, &me).unwrap().unread, 2);
    say(&s, &c, &me, "answer", 12);
    assert_eq!(s.chat_unread(&c, &me).unwrap().unread, 0, "answering reads what came before");
    s.chat_add_member(&c, &me, &late, 20).unwrap();
    assert_eq!(s.chat_unread(&c, &late).unwrap().unread, 0, "the history before the join is not unread");
    say(&s, &c, &jory, "three", 21);
    assert_eq!(s.chat_unread(&c, &late).unwrap().unread, 1);
}

#[test]
fn an_agent_never_inherits_a_channel() {
    let s = store();
    let (me, jory, p2) = (person("me"), agent("jory"), person("p2"));
    // The owner leaves a channel of an agent and a person: the person takes it.
    let c = channel(&s, "dev", &me, vec![jory.clone(), p2.clone()]);
    s.chat_remove_member(&c, &me, "person:me").unwrap();
    let after = s.chat_conversation_for(&c, &p2).unwrap();
    let owners: Vec<_> = after.members.iter().filter(|m| m.role == ChatRole::Owner).map(|m| m.principal.key()).collect();
    assert_eq!(owners, vec!["person:p2".to_string()]);
    // The owner leaves a channel with only agents left: it ends, rather than an agent owning it.
    let lone = channel(&s, "agents", &me, vec![jory.clone(), agent("fenn")]);
    assert_eq!(s.chat_remove_member(&lone, &me, "person:me").unwrap(), None);
    assert!(matches!(s.chat_conversation_for(&lone, &jory), Err(ChatError::NotFound(_))));
}

#[test]
fn ids_names_and_mentions_are_checked_before_they_are_stored() {
    let s = store();
    let me = person("me");
    let c = channel(&s, "dev", &me, vec![]);
    let post = |new: NewMessage| s.chat_post(&c, &me, &new, 5);
    let body = || "hi".to_string();
    // A client id and the mentions are capped; a mention that is not a clean key is dropped.
    assert!(post(NewMessage { body: body(), client_id: Some("x".repeat(65)), ..Default::default() }).is_err());
    let mentions: Vec<String> = (0..80).map(|i| format!("person:p{i}")).chain(["person:a,b".to_string(), "person:p1".to_string()]).collect();
    let stored = post(NewMessage { body: body(), mentions, ..Default::default() }).unwrap().0;
    assert_eq!(stored.mentions.len(), 50);
    assert!(stored.mentions.iter().all(|m| !m.contains("a,b")));
    // Attachments: the hash is the shape of a stored file's name, the file name is a name and not a path.
    let bad = |hash: &str| post(NewMessage { body: body(), attachments: vec![ChatAttachmentRef { hash: hash.into(), name: "x".into() }], ..Default::default() });
    assert!(bad("../etc/passwd").is_err() && bad("").is_err());
    let ok = post(NewMessage {
        body: body(),
        attachments: vec![ChatAttachmentRef { hash: "9f86d081".into(), name: "dir/sub\\shot.png".into() }],
        ..Default::default()
    })
    .unwrap()
    .0;
    assert_eq!(ok.attachments[0].name, "dir sub shot.png");
    // A member id that would break the key columns is refused.
    for id in ["a,b", "a:b", "a b", ""] {
        let new = NewConversation { kind: ChatConversationKind::Group, name: None, topic: None, members: vec![person(id), person("ok")] };
        assert!(s.chat_conversation_create(&new, &me, 6).is_err(), "{id:?}");
        assert!(s.chat_add_member(&c, &me, &person(id), 6).is_err(), "{id:?}");
    }
}

#[test]
fn a_mention_is_matched_exactly_and_not_as_a_pattern() {
    let s = store();
    let (me, other) = (person("me"), person("m_"));
    let c = channel(&s, "dev", &me, vec![other.clone(), person("MY")]);
    // `m_` is a LIKE pattern for "m" and any character: it must not count for `me`, nor `MY` for `my`.
    let note = NewMessage { body: "for the other one".into(), mentions: vec!["person:m_".into()], ..Default::default() };
    s.chat_post(&c, &person("MY"), &note, 5).unwrap();
    assert_eq!(s.chat_unread(&c, &me).unwrap().mentions, 0);
    assert_eq!(s.chat_unread(&c, &other).unwrap().mentions, 1);
}

fn drone(id: &str) -> ChatPrincipal {
    ChatPrincipal { kind: ChatPrincipalKind::Drone, id: id.to_string(), name: format!("Drone {id}") }
}

#[test]
fn only_a_person_adds_a_drone_and_a_drone_posts_as_a_member() {
    let s = store();
    let (me, jory, nightly) = (person("me"), agent("jory"), drone("d1"));
    let c = channel(&s, "ops", &me, vec![jory.clone()]);
    assert!(matches!(s.chat_add_member(&c, &jory, &nightly, 5), Err(ChatError::Forbidden(_))), "an agent adds nobody");
    assert!(matches!(s.chat_add_member(&c, &nightly, &person("p2"), 5), Err(ChatError::NotMember)));
    let joined = s.chat_add_member(&c, &me, &nightly, 6).unwrap();
    assert!(joined.members.iter().any(|m| m.principal.key() == "drone:d1"));
    // A drone is not a person: it adds nobody, and posts only once it is a member.
    assert!(matches!(s.chat_add_member(&c, &nightly, &person("p2"), 7), Err(ChatError::Forbidden(_))));
    let post = NewMessage { body: "Run r1 finished.".into(), via: Some("drone:r1".into()), ..Default::default() };
    let (stored, _) = s.chat_post(&c, &nightly, &post, 8).unwrap();
    assert_eq!((stored.author.kind, stored.via.as_deref()), (ChatPrincipalKind::Drone, Some("drone:r1")));
    let stranger = NewMessage { body: "hi".into(), ..Default::default() };
    assert_eq!(s.chat_post(&c, &drone("other"), &stranger, 9).unwrap_err(), ChatError::NotMember);
    assert_eq!(s.chat_member_conversations(&nightly).unwrap(), vec![c.clone()]);
    assert!(s.chat_member_conversations(&drone("other")).unwrap().is_empty());
}

#[test]
fn an_agent_or_a_drone_starts_a_conversation_only_with_people() {
    let s = store();
    let jory = agent("jory");
    let with = |members: Vec<ChatPrincipal>| NewConversation { kind: ChatConversationKind::Group, name: None, topic: None, members };
    assert!(s.chat_conversation_create(&with(vec![person("a"), person("b")]), &jory, 5).is_ok());
    for bad in [agent("fenn"), drone("d1")] {
        assert!(matches!(s.chat_conversation_create(&with(vec![person("a"), bad]), &jory, 6), Err(ChatError::Forbidden(_))));
    }
}

fn found(s: &Store, c: &str, who: &ChatPrincipal, query: &str) -> Vec<String> {
    s.chat_search(c, who, query, None, None).unwrap().messages.into_iter().map(|m| m.body).collect()
}

#[test]
fn a_search_finds_the_words_newest_first_and_the_last_word_as_a_prefix() {
    let s = store();
    let me = person("me");
    let c = channel(&s, "dev", &me, vec![]);
    let other = channel(&s, "ops", &me, vec![]);
    say(&s, &c, &me, "The build failed on Windows", 10);
    say(&s, &c, &me, "lunch?", 11);
    say(&s, &c, &me, "build is green again", 12);
    say(&s, &other, &me, "build in another conversation", 13);
    assert_eq!(found(&s, &c, &me, "build"), vec!["build is green again", "The build failed on Windows"]);
    assert_eq!(found(&s, &c, &me, "BUILD fail"), vec!["The build failed on Windows"], "every word, any case, the last as a prefix");
    assert_eq!(found(&s, &c, &me, "gree"), vec!["build is green again"], "the last word is a prefix");
    assert!(found(&s, &c, &me, "reen").is_empty(), "a word is matched from its start, not from the middle");
    assert!(found(&s, &c, &me, "nothing here").is_empty());
    assert!(found(&s, &c, &me, "   ").is_empty());
}

#[test]
fn what_a_caller_types_is_text_never_search_syntax() {
    let s = store();
    let me = person("me");
    let c = channel(&s, "dev", &me, vec![]);
    say(&s, &c, &me, "plan A or plan B", 10);
    say(&s, &c, &me, "body: notes", 11);
    for query in ["a OR zzz", "body:notes", "\"unterminated", "NEAR(a b)", "*", "-a", "a)", "(", "\"\""] {
        assert!(s.chat_search(&c, &me, query, None, None).is_ok(), "{query:?} must not be an error");
    }
    assert!(found(&s, &c, &me, "a OR zzz").is_empty(), "OR is a word to look for, not an operator");
    assert_eq!(found(&s, &c, &me, "body: notes"), vec!["body: notes"]);
    assert!(matches!(s.chat_search(&c, &me, &"x".repeat(500), None, None), Err(ChatError::Invalid(_))));
}

#[test]
fn a_search_pages_with_before_and_says_when_there_is_more() {
    let s = store();
    let me = person("me");
    let c = channel(&s, "dev", &me, vec![]);
    let ids: Vec<String> = (0..5).map(|i| say(&s, &c, &me, &format!("note {i}"), 10 + i)).collect();
    let first = s.chat_search(&c, &me, "note", None, Some(2)).unwrap();
    assert_eq!((first.messages.iter().map(|m| m.body.as_str()).collect::<Vec<_>>(), first.has_more), (vec!["note 4", "note 3"], true));
    let second = s.chat_search(&c, &me, "note", Some(&ids[3]), Some(2)).unwrap();
    assert_eq!((second.messages.iter().map(|m| m.body.as_str()).collect::<Vec<_>>(), second.has_more), (vec!["note 2", "note 1"], true));
    let last = s.chat_search(&c, &me, "note", Some(&ids[1]), Some(2)).unwrap();
    assert_eq!((last.messages.len(), last.has_more), (1, false));
    assert!(s.chat_search(&c, &me, "note", Some("missing"), None).is_err());
}

#[test]
fn an_edit_moves_the_index_and_a_delete_takes_the_message_out_of_it() {
    let s = store();
    let me = person("me");
    let c = channel(&s, "dev", &me, vec![]);
    let id = say(&s, &c, &me, "the rotation schedule is due", 10);
    assert_eq!(found(&s, &c, &me, "rotation").len(), 1);
    s.chat_edit(&id, &me, "the roster change is due", 11).unwrap();
    assert!(found(&s, &c, &me, "rotation").is_empty(), "the old words are gone");
    assert_eq!(found(&s, &c, &me, "roster change"), vec!["the roster change is due"]);
    s.chat_delete(&id, &me, 12).unwrap();
    assert!(found(&s, &c, &me, "roster change").is_empty(), "a deleted message is not found");
}

#[test]
fn a_member_searches_only_from_the_time_they_joined_and_only_conversations_they_are_in() {
    let s = store();
    let (me, late, outsider) = (person("me"), person("late"), person("out"));
    let c = channel(&s, "dev", &me, vec![]);
    say(&s, &c, &me, "early plan before", 1_100);
    s.chat_add_member(&c, &me, &late, 2_000).unwrap();
    say(&s, &c, &me, "plan after", 2_100);
    assert_eq!(found(&s, &c, &late, "plan"), vec!["plan after"], "a late joiner never finds older history");
    assert_eq!(found(&s, &c, &me, "plan").len(), 2);
    assert_eq!(s.chat_search(&c, &outsider, "plan", None, None).unwrap_err(), ChatError::NotMember);
    assert!(matches!(s.chat_search("nope", &me, "plan", None, None), Err(ChatError::NotFound(_))));
}

#[test]
fn messages_stored_before_the_index_existed_are_indexed_when_the_tables_are_made() {
    let s = store();
    let me = person("me");
    let c = channel(&s, "dev", &me, vec![]);
    say(&s, &c, &me, "an older message", 10);
    {
        let conn = s.conn().lock().unwrap();
        conn.execute_batch("DROP TRIGGER chat_search_insert; DROP TRIGGER chat_search_delete; DROP TRIGGER chat_search_update; DROP TABLE chat_search;").unwrap();
    }
    say(&s, &c, &me, "written while there was no index", 11);
    {
        let conn = s.conn().lock().unwrap();
        super::chat::apply_schema(&conn).unwrap();
    }
    assert_eq!(found(&s, &c, &me, "message"), vec!["an older message"]);
    assert_eq!(found(&s, &c, &me, "index"), vec!["written while there was no index"]);
}

#[test]
fn a_message_may_be_only_files_and_stores_what_the_attachment_store_said() {
    use crate::backend::chat::{ChatAttachment, ChatAttachmentKind};
    let s = store();
    let me = person("me");
    let c = channel(&s, "files", &me, vec![]);
    let hash = "a".repeat(64);
    let refs = vec![ChatAttachmentRef { hash: hash.clone(), name: "shot.png".into() }];
    let details = vec![ChatAttachment { hash: hash.clone(), name: "shot.png".into(), mime: "image/png".into(), size: 4096, kind: ChatAttachmentKind::Image }];
    let only_files = NewMessage { body: "   ".into(), attachments: refs.clone(), details, ..Default::default() };
    let (m, inserted) = s.chat_post(&c, &me, &only_files, 20).unwrap();
    assert!(inserted && m.body.is_empty(), "no text is needed when files go with it");
    assert_eq!((m.attachments[0].mime.as_str(), m.attachments[0].size, m.attachments[0].kind), ("image/png", 4096, ChatAttachmentKind::Image));
    let again = s.chat_message(&m.id, &me).unwrap();
    assert_eq!(again.attachments, m.attachments, "read back as stored");
    // Nothing at all is still refused, and so is text that is not allowed even when files go with it.
    assert!(s.chat_post(&c, &me, &NewMessage { body: " ".into(), ..Default::default() }, 21).is_err());
    let loud = NewMessage { body: "x".repeat(100_000), attachments: refs, ..Default::default() };
    assert!(s.chat_post(&c, &me, &loud, 22).is_err(), "an over-long text is refused with or without files");
}

fn agent_row(s: &Store, id: &str) {
    let mut def = super::agents::test_agent_def(id, id, "claude", "host", 1, "");
    s.agent_def_insert(&mut def).unwrap();
}

#[test]
fn an_agent_made_again_under_a_deleted_agents_name_is_in_none_of_its_conversations() {
    let s = store();
    let me = person("me");
    agent_row(&s, "bo");
    let room = channel(&s, "plans", &me, vec![agent("bo"), agent("cy")]);
    let direct = NewConversation { kind: ChatConversationKind::Dm, name: None, topic: None, members: vec![agent("bo")] };
    let dm = s.chat_conversation_create(&direct, &me, 1_000).unwrap().id;
    say(&s, &dm, &me, "for bo only", 2_000);

    assert!(s.agent_def_delete("bo").unwrap());
    agent_row(&s, "bo");

    assert!(s.chat_member_conversations(&agent("bo")).unwrap().is_empty());
    assert!(s.chat_read(&dm, &agent("bo"), None, None, None).is_err(), "nor the old history");
    assert!(s.chat_member_conversations(&agent("cy")).unwrap().contains(&room), "the others stay");
    assert!(s.chat_member_conversations(&me).unwrap().contains(&dm), "and the person keeps what was said");
}

#[test]
fn memberships_left_by_an_agent_deleted_earlier_are_ended_and_a_newer_agents_are_not() {
    let s = store();
    let me = person("me");
    let old = channel(&s, "old", &me, vec![agent("bo")]);
    let later = channel(&s, "later", &me, vec![agent("bo")]);
    {
        let conn = s.conn().lock().unwrap();
        conn.execute("INSERT INTO db_agent_key_tombstones (name, deleted_uid, deleted_at) VALUES ('bo', 'gone', 5)", []).unwrap();
        conn.execute("UPDATE chat_member SET joined = 9000000 WHERE conversation = ?1 AND id = 'bo'", [&later]).unwrap();
        assert_eq!(super::chat_departed::end_deleted_agents_memberships(&conn, None).unwrap(), 1);
    }
    let mine = s.chat_member_conversations(&agent("bo")).unwrap();
    assert_eq!(mine, [later], "joined after the deletion: a newer agent's");
    assert!(!mine.contains(&old));
}

#[test]
fn a_tombstone_of_a_living_agents_old_name_ends_nothing() {
    let s = store();
    let me = person("me");
    agent_row(&s, "uid-live");
    let room = channel(&s, "plans", &me, vec![agent("old-name")]);
    let conn = s.conn().lock().unwrap();
    conn.execute("INSERT INTO db_agent_key_tombstones (name, deleted_uid, deleted_at) VALUES ('old-name', 'uid-live', 9999999999)", []).unwrap();

    assert_eq!(super::chat_departed::end_deleted_agents_memberships(&conn, None).unwrap(), 0);
    let left: i64 = conn.query_row("SELECT COUNT(*) FROM chat_member WHERE conversation = ?1 AND id = 'old-name'", [&room], |r| r.get(0)).unwrap();
    assert_eq!(left, 1, "the agent is alive, under its new id");
}

#[test]
fn a_post_under_the_id_of_ones_own_message_answers_that_message() {
    let s = store();
    let me = person("me");
    let other = person("other");
    let c = channel(&s, "dev", &me, vec![other.clone()]);
    let mine = say(&s, &c, &me, "one", 10);
    let again = NewMessage { body: "one".into(), client_id: Some(mine.clone()), ..Default::default() };
    let (found, fresh) = s.chat_post(&c, &me, &again, 11).unwrap();
    assert_eq!((found.id.as_str(), fresh), (mine.as_str(), false));
    // Another member's id names nothing of mine: it is an ordinary client id, and a new message.
    let (theirs, fresh) = s.chat_post(&c, &other, &again, 12).unwrap();
    assert!(fresh);
    assert_ne!(theirs.id, mine);
}

#[test]
fn reading_the_last_shown_message_reads_one_that_arrived_after_it_and_sorts_above() {
    let s = store();
    let me = person("me");
    let other = person("other");
    let c = channel(&s, "dev", &me, vec![other.clone()]);
    let post = |who: &ChatPrincipal, id: &str, at: i64| s.chat_post(&c, who, &NewMessage { body: id.into(), id: Some(id.into()), ..Default::default() }, at).unwrap();
    post(&me, "01B", 10);
    // Theirs arrives after mine, with an id from a clock that is behind.
    post(&other, "01A", 11);
    assert_eq!(s.chat_unread(&c, &me).unwrap().unread, 1);
    assert_eq!(s.chat_mark_read(&c, &me, "01B").unwrap().unread, 0);
}
