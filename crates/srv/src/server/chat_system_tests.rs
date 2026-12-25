// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! A repository's channel as a Chat conversation (`chat_system.rs`): listed when it has posts, read from the channel's own table, posted to
//! by a person under the channel's guard.

use super::*;
use crate::backend::chat::ChatConversationKind;

fn post_of(id: &str, author: &str, at: i64, body: &str) -> CoordPost {
    CoordPost { id: id.into(), repo: "o/r".into(), kind: "post".into(), author: author.into(), body: body.into(), created_at: at, expires_at: at + RETENTION_MS, ..Default::default() }
}

fn read_cmd(before: Option<&str>, after: Option<&str>, limit: Option<u32>) -> CommandChatReadData {
    CommandChatReadData { conversation: "C".into(), before: before.map(String::from), after: after.map(String::from), limit }
}

fn five() -> Vec<CoordPost> {
    (1..=5).map(|n| post_of(&format!("p{n}"), "Camper", n, &format!("note {n}"))).collect()
}

fn ids(page: &ChatReadResult) -> Vec<&str> {
    page.messages.iter().map(|m| m.id.as_str()).collect()
}

#[test]
fn a_page_of_the_channel_is_oldest_first_and_follows_the_cursor_the_caller_gives() {
    let posts = five();
    let v = |n: usize| view_id(&posts[n - 1]);
    let newest = page_of("C", &posts, &read_cmd(None, None, Some(2)));
    assert_eq!((ids(&newest), newest.has_older, newest.has_newer), (vec![v(4).as_str(), v(5).as_str()], true, false));
    let older = page_of("C", &posts, &read_cmd(Some(&v(4)), None, Some(2)));
    assert_eq!((ids(&older), older.has_older, older.has_newer), (vec![v(2).as_str(), v(3).as_str()], true, true));
    let newer = page_of("C", &posts, &read_cmd(None, Some(&v(2)), Some(2)));
    assert_eq!((ids(&newer), newer.has_older, newer.has_newer), (vec![v(3).as_str(), v(4).as_str()], true, true));
    let all = page_of("C", &posts, &read_cmd(None, None, None));
    assert_eq!((ids(&all).len(), all.has_older, all.has_newer), (5, false, false));
    // A cursor that is not one of the posts (it expired) reads as no cursor: the newest page.
    assert_eq!(ids(&page_of("C", &posts, &read_cmd(Some("gone"), None, Some(1)))), vec![v(5).as_str()]);
    // The pane orders by id: the ids of a channel's posts sort in the order they were made, whatever the channel's own ids are.
    let mut sorted: Vec<String> = posts.iter().rev().map(view_id).collect();
    sorted.sort();
    assert_eq!(sorted, posts.iter().map(view_id).collect::<Vec<_>>());
    assert!(page_of("C", &[], &read_cmd(None, None, None)).messages.is_empty());
}

#[test]
fn a_post_is_an_agents_unless_it_was_made_from_the_pane_and_says_what_it_is_about() {
    let mut agent = post_of("a", "Camper", 1, "ready");
    agent.path = Some("crates/x.rs".into());
    agent.pr = Some(12);
    let message = message_of("C", &agent);
    assert_eq!((message.author.kind, message.author.id.as_str()), (ChatPrincipalKind::Agent, "camper"));
    assert!(message.body.starts_with("*crates/x.rs · PR #12*") && message.body.ends_with("ready"), "{}", message.body);
    let mut mine = post_of("b", "Me", 2, "thanks");
    mine.author_uid = FROM_CHAT.into();
    assert_eq!(message_of("C", &mine).author.key(), local_person().key());
    assert_eq!(message_of("C", &mine).body, "thanks", "nothing to say it is about: just the words");
}

#[tokio::test]
async fn the_repository_channel_is_listed_read_and_posted_to_from_chat_and_an_agents_post_shows_there() {
    let state = crate::server::tests::test_state();
    let repo = format!("o/{}", uuid::Uuid::new_v4().simple());
    let now = now_ms();
    let agents_post = CoordPost { repo: repo.clone(), ..post_of("a1", "Camper", now, "the build is green") };
    state.work_store.coord_post_put(&agents_post, now).unwrap();
    // Listed once it has a post, as a system conversation named after the repository.
    ensure_repo_channels(&state);
    let listed = state.mstore.chat_conversations(&local_person()).unwrap();
    let want = format!("repo:{repo}");
    let channel = listed.iter().find(|c| c.system_ref.as_deref() == Some(want.as_str())).expect("the channel is listed").clone();
    assert_eq!((channel.kind, channel.name.as_str(), channel.retention_days), (ChatConversationKind::System, format!("#{repo}").as_str(), 7));
    assert_eq!(repo_of(&channel), Some(repo.as_str()));
    // Read from the channel's own table.
    let page = read_system(&state, &channel, &read_cmd(None, None, None)).unwrap().unwrap();
    assert_eq!(page.messages.iter().map(|m| m.body.as_str()).collect::<Vec<_>>(), vec!["the build is green"]);
    // The person posts: it is a post to the channel, which an agent's `ReadChannel` sees.
    let me = ChatPrincipal { name: "Asaf".into(), ..local_person() };
    let sent = post(&state, &me, &channel.id, &repo, "  heads up:   merging now  ", Some("c1")).unwrap();
    // The same post sent again (the pane did not get the answer) is the one post.
    assert_eq!(post(&state, &me, &channel.id, &repo, "  heads up:   merging now  ", Some("c1")).unwrap().id, sent.id);
    // The id Chat names it by finds it, and finds an agent's post too; nothing else.
    assert_eq!(message(&state, &sent.id).unwrap().body, "heads up: merging now");
    assert!(message(&state, &page.messages[0].id).is_some() && message(&state, "01HZ-NOT-A-POST").is_none());
    assert!(is_channel_post(&state, &sent.id) && !is_channel_post(&state, "01HZXXXXXXXXXXXXXXXXXXXXXX"));
    assert_eq!((sent.body.as_str(), sent.author.key()), ("heads up: merging now", local_person().key()));
    let stored = state.work_store.coord_posts_in(&repo, now - 1_000, now_ms() + 1_000).unwrap();
    assert_eq!(stored.len(), 2, "sent twice, posted once");
    assert!(stored.iter().any(|p| p.author_uid == FROM_CHAT && p.body == "heads up: merging now"));
    assert_eq!(read_system(&state, &channel, &read_cmd(None, None, None)).unwrap().unwrap().messages.len(), 2);
}

#[tokio::test]
async fn a_post_from_chat_is_held_to_the_channels_guard_and_only_a_person_makes_it() {
    let state = crate::server::tests::test_state();
    let repo = format!("o/{}", uuid::Uuid::new_v4().simple());
    let me = local_person();
    assert!(matches!(post(&state, &me, "C", &repo, "my password is hunter2", None), Err(ChatError::Invalid(why)) if why.contains("password")));
    assert!(matches!(post(&state, &me, "C", &repo, "   \n  ", None), Err(ChatError::Invalid(_))));
    let agent = ChatPrincipal { kind: ChatPrincipalKind::Agent, id: "camper".into(), name: "Camper".into() };
    assert!(matches!(post(&state, &agent, "C", &repo, "hello", None), Err(ChatError::Forbidden(why)) if why.contains("Message post")));
    assert!(state.work_store.coord_posts_in(&repo, 0, now_ms() + 1_000).unwrap().is_empty(), "nothing was posted");
}

#[tokio::test]
async fn a_post_from_chat_that_the_channel_would_cut_is_refused_whole() {
    let state = crate::server::tests::test_state();
    let repo = format!("o/{}", uuid::Uuid::new_v4().simple());
    let me = local_person();
    let lines = (1..=20).map(|n| format!("line {n}")).collect::<Vec<_>>().join("\n");
    for body in [lines, "x".repeat(1001)] {
        assert!(matches!(post(&state, &me, "C", &repo, &body, Some("long")), Err(ChatError::Invalid(why)) if why.contains("12 lines and 1000 characters")));
    }
    // Nothing was kept under that id, so the shorter retry is a post of its own.
    assert_eq!(post(&state, &me, "C", &repo, "shorter now", Some("long")).unwrap().body, "shorter now");
}

#[tokio::test]
async fn the_system_feed_shows_the_bulletins_for_the_whole_fleet_and_never_one_for_named_agents() {
    let state = crate::server::tests::test_state();
    let now = now_ms();
    let bulletin = |id: &str, targets: Vec<String>, body: &str| Bulletin {
        id: id.into(),
        key: id.into(), // its own key: one under the same key and author would replace the other
        author: "AgentY".into(),
        body: body.into(),
        targets,
        created_at: now,
        expires_at: now + 60_000,
        ..Default::default()
    };
    let fleet = format!("fleet-{}", uuid::Uuid::new_v4().simple());
    let named = format!("named-{}", uuid::Uuid::new_v4().simple());
    state.work_store.bulletin_put(&bulletin(&fleet, vec![], "no builds on this machine"), now).unwrap();
    state.work_store.bulletin_put(&bulletin(&named, vec!["camper".into()], "for Camper only"), now).unwrap();
    ensure_repo_channels(&state);
    let feed = state.mstore.chat_conversations(&local_person()).unwrap().into_iter().find(is_feed).expect("the feed is listed once a fleet bulletin is live");
    assert_eq!(feed.name, "System");
    let page = read_system(&state, &feed, &read_cmd(None, None, None)).unwrap().unwrap();
    let bodies: Vec<&str> = page.messages.iter().map(|m| m.body.as_str()).collect();
    assert!(bodies.iter().any(|b| b.ends_with("no builds on this machine")), "{bodies:?}");
    assert!(!bodies.iter().any(|b| b.contains("for Camper only")), "a bulletin for named agents is theirs");
    let shown = page.messages.iter().find(|m| m.body.ends_with("no builds on this machine")).unwrap();
    assert_eq!((shown.author.kind, shown.author.id.as_str()), (ChatPrincipalKind::Agent, "agenty"));
    // Chat finds it by its id, as it does a channel's post, and neither is changed through Chat.
    assert_eq!(message(&state, &shown.id).unwrap().id, shown.id);
    assert!(is_channel_post(&state, &shown.id));
    assert!(message(&state, &format!("{:013}-{named}", now)).is_none(), "nor by the id of one for named agents");
}

#[tokio::test]
async fn the_system_feed_is_hidden_once_no_bulletin_for_the_whole_fleet_is_live() {
    let state = crate::server::tests::test_state();
    let now = now_ms();
    let key = format!("mode-{}", uuid::Uuid::new_v4().simple());
    let bulletin = |id: &str, targets: Vec<String>| Bulletin { id: id.into(), key: key.clone(), author: "AgentY".into(), body: "b".into(), targets, created_at: now, expires_at: now + 60_000, ..Default::default() };
    let id = format!("fleet-{}", uuid::Uuid::new_v4().simple());
    state.work_store.bulletin_put(&bulletin(&id, vec![]), now).unwrap();
    ensure_repo_channels(&state);
    let mut listed = state.mstore.chat_conversations(&local_person()).unwrap();
    hide_idle_feed(&state, &mut listed);
    assert!(listed.iter().any(is_feed), "shown while a fleet bulletin is live");
    // A bulletin for named agents under the same key replaces it: the feed is stored but nothing is left to show.
    state.work_store.bulletin_put(&bulletin(&format!("named-{}", uuid::Uuid::new_v4().simple()), vec!["camper".into()]), now).unwrap();
    let mut listed = state.mstore.chat_conversations(&local_person()).unwrap();
    assert!(listed.iter().any(is_feed), "the conversation is still stored");
    hide_idle_feed(&state, &mut listed);
    assert!(!listed.iter().any(is_feed), "hidden with no fleet bulletin live");
}
