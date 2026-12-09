// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! The repository channels in Chat (docs/specs/SPEC_CHAT_COLLABORATIVE_PANE_2026_12_07.md 3.1, 3.2): each repository that has
//! posts is listed as a system conversation `#owner/repo`, and its messages are the channel's own posts (`PostToChannel`,
//! `coord_channel_handlers`), read from the same table: nothing is copied, so the 7 days and the 500 posts it keeps are
//! what Chat shows, and it stays on this computer.
//!
//! A person's post from Chat is a post to the channel (the same credential guard, the same cleaning), and an agent's post
//! to the channel shows in Chat. An agent does not post to it through `chat.post`: its way in is `Message post`.

use crate::backend::chat::{
    local_person, ChatConversation, ChatConversationKind, ChatError, ChatMessage, ChatMessageState, ChatPrincipal, ChatPrincipalKind, ChatReadResult, CommandChatReadData,
};
use crate::backend::reactive::sanitize::{post_refusal_help, post_refusal_reason};
use crate::backend::storage::coord_posts::{CoordPost, RETENTION_MS};
use crate::server::AppState;
use agentmux_common::time::now_ms;

/// What a repository's conversation is named after in `system_ref`.
const REPO_PREFIX: &str = "repo:";
/// Marks a post made from the Chat pane (as the signed-in person) among the channel's posts, which an agent's never carries.
const FROM_CHAT: &str = "chat:person";
/// How many days a repository's channel keeps its posts.
const KEEP_DAYS: i64 = 7;
/// A page of the channel, as `chat.read` takes it.
const DEFAULT_PAGE: usize = 50;
const MAX_PAGE: usize = 200;

/// The repository a system conversation stands for; None for any other conversation.
pub(crate) fn repo_of(conversation: &ChatConversation) -> Option<&str> {
    if conversation.kind != ChatConversationKind::System {
        return None;
    }
    conversation.system_ref.as_deref()?.strip_prefix(REPO_PREFIX)
}

/// Make the conversation of every repository that has posts (before the list is read), and return nothing: a failing store is not the list's trouble.
pub(crate) fn ensure_repo_channels(state: &AppState) {
    let now = now_ms();
    for repo in state.work_store.coord_repos_posted(now).unwrap_or_default() {
        let _ = state.mstore.chat_system_ensure(&format!("{REPO_PREFIX}{repo}"), &format!("#{repo}"), KEEP_DAYS, now);
    }
}

/// An agent just posted to its repository's channel: the conversation is made if it is the channel's first post, and the windows are told which
/// message to read (`chat.message` finds a channel's post by the id they are given).
pub(crate) fn repo_posted(state: &AppState, post: &CoordPost) {
    if let Ok(id) = state.mstore.chat_system_ensure(&format!("{REPO_PREFIX}{}", post.repo), &format!("#{}", post.repo), KEEP_DAYS, now_ms()) {
        crate::server::chat_handlers::ChatHandle::new(state).changed(&local_person(), &id, Some(&view_id(post)), true);
    }
}

/// The id a post has in Chat: its time first (so the pane, which orders by id, keeps the channel's order) and the channel's own id after it.
fn view_id(post: &CoordPost) -> String {
    format!("{:013}-{}", post.created_at.max(0), post.id)
}

/// The channel's own id inside an id Chat was given, when it is one.
fn post_id_of(view: &str) -> Option<&str> {
    let (at, id) = view.split_once('-')?;
    (at.len() == 13 && at.bytes().all(|b| b.is_ascii_digit()) && !id.is_empty()).then_some(id)
}

/// A channel's post by the id Chat gave it: the message, in the repository's conversation. None for an id that is no post of a channel.
pub(crate) fn message(state: &AppState, view: &str) -> Option<ChatMessage> {
    let now = now_ms();
    let post = state.work_store.coord_post_by_id(post_id_of(view)?, now).ok().flatten().filter(|p| p.kind == "post")?;
    let conversation = state.mstore.chat_system_ensure(&format!("{REPO_PREFIX}{}", post.repo), &format!("#{}", post.repo), KEEP_DAYS, now).ok()?;
    Some(message_of(&conversation, &post))
}

/// Whether `message_id` is a post of a repository's channel: a post is not edited, deleted or reacted to.
pub(crate) fn is_channel_post(state: &AppState, message_id: &str) -> bool {
    post_id_of(message_id).is_some_and(|id| state.work_store.coord_post_by_id(id, now_ms()).ok().flatten().is_some_and(|p| p.kind == "post"))
}

/// A post as a Chat message: the person's own from the pane is theirs; any other is an agent's (named as it signed), and says what it is about.
fn message_of(conversation: &str, post: &CoordPost) -> ChatMessage {
    let author = if post.author_uid == FROM_CHAT {
        local_person()
    } else {
        let id = crate::backend::reactive::sanitize::route_name(&post.author).unwrap_or_default().to_ascii_lowercase();
        ChatPrincipal { kind: ChatPrincipalKind::Agent, id: if id.is_empty() { "agent".to_string() } else { id }, name: post.author.clone() }
    };
    ChatMessage {
        id: view_id(post),
        conversation: conversation.to_string(),
        author,
        body: about(post),
        reply_to: None,
        created: post.created_at,
        edited: None,
        deleted: false,
        state: ChatMessageState::Delivered,
        reactions: Vec::new(),
        attachments: Vec::new(),
        mentions: Vec::new(),
        via: None,
    }
}

/// The post's words, led by what it is about when it says (a path, a branch, a PR, a topic).
fn about(post: &CoordPost) -> String {
    let mut parts: Vec<String> = Vec::new();
    parts.extend(post.path.iter().filter(|p| !p.is_empty()).cloned());
    parts.extend(post.branch.iter().cloned());
    parts.extend(post.pr.map(|n| format!("PR #{n}")));
    parts.extend(post.topic.iter().cloned());
    if parts.is_empty() {
        post.body.clone()
    } else {
        format!("*{}*\n\n{}", parts.join(" · "), post.body)
    }
}

/// A page of the channel for `chat.read`: its posts (not claims or releases), oldest first like any conversation, around the cursor the caller gives.
pub(crate) fn read(state: &AppState, conversation: &str, repo: &str, cmd: &CommandChatReadData) -> Result<ChatReadResult, ChatError> {
    let now = now_ms();
    let mut posts = state.work_store.coord_posts_in(repo, now - RETENTION_MS, now).map_err(|e| ChatError::Store(e.to_string()))?;
    posts.retain(|p| p.kind == "post");
    posts.reverse();
    Ok(page_of(conversation, &posts, cmd))
}

fn page_of(conversation: &str, posts: &[CoordPost], cmd: &CommandChatReadData) -> ChatReadResult {
    let limit = cmd.limit.map_or(DEFAULT_PAGE, |l| l as usize).clamp(1, MAX_PAGE);
    let position = |id: &str| posts.iter().position(|p| view_id(p) == id);
    let (start, end) = match (cmd.before.as_deref().and_then(position), cmd.after.as_deref().and_then(position)) {
        (Some(before), _) => (before.saturating_sub(limit), before),
        (None, Some(after)) => (after + 1, (after + 1 + limit).min(posts.len())),
        _ => (posts.len().saturating_sub(limit), posts.len()),
    };
    ChatReadResult {
        messages: posts[start..end].iter().map(|p| message_of(conversation, p)).collect(),
        has_older: start > 0,
        has_newer: end < posts.len(),
    }
}

/// The person posts to a repository's channel from the pane: as `PostToChannel` posts, with its cleaning and its guard against credentials and
/// destructive words. Only a person: an agent posts with `Message post`.
pub(crate) fn post(state: &AppState, me: &ChatPrincipal, conversation: &str, repo: &str, body: &str, client_id: Option<&str>) -> Result<ChatMessage, ChatError> {
    if me.kind != ChatPrincipalKind::Person {
        return Err(ChatError::Forbidden("an agent posts to a repository's channel with Message post".to_string()));
    }
    let text = crate::server::coord_channel_handlers::clean_text(body).ok_or_else(|| ChatError::Invalid("nothing to post".to_string()))?;
    if let Some(word) = post_refusal_reason(&text) {
        return Err(ChatError::Invalid(format!(
            "not posted: it has \"{word}\", which reads as being about credentials or a destructive action, and a shared channel must not hold that. Reword that part.{}",
            post_refusal_help(&word)
        )));
    }
    let now = now_ms();
    // The pane's own id for the message makes a retry the same post, not a second one in a channel others read.
    let id = client_id.map_or_else(|| uuid::Uuid::new_v4().to_string(), |c| format!("chat-{c}"));
    if let Some(existing) = state.work_store.coord_post_by_id(&id, now).map_err(|e| ChatError::Store(e.to_string()))?.filter(|p| p.author_uid == FROM_CHAT && p.repo == repo) {
        return Ok(message_of(conversation, &existing));
    }
    let stored = CoordPost {
        id,
        repo: repo.to_string(),
        kind: "post".into(),
        author: if me.name.is_empty() { "You".to_string() } else { me.name.clone() },
        author_uid: FROM_CHAT.to_string(),
        author_channel: crate::backend::work_facts::cross_channel::own_channel(),
        identified: true,
        body: text,
        created_at: now,
        expires_at: now + RETENTION_MS,
        ..Default::default()
    };
    state.work_store.coord_post_put(&stored, now).map_err(|e| ChatError::Store(e.to_string()))?;
    Ok(message_of(conversation, &stored))
}

#[cfg(test)]
#[path = "chat_system_tests.rs"]
mod tests;
