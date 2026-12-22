// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! The agent bridge of Chat, srv's half (docs/specs/SPEC_CHAT_COLLABORATIVE_PANE_2026_12_07.md 3.5, 4.3): what
//! `backend::chat::bridge` decides (who a stored post wakes) is delivered here, by jekt as everything between agents and
//! people is, and by nothing else.
//!
//! - The one message that is not a jekt: the signed-in local person's own direct message to one agent, made by the window's
//!   `chat.post` ([`Sender::LocalPerson`], which an agent's connection is refused). It is delivered as that person's turn
//!   with the chat mark (`MessageOrigin::chat_user`), the way their message typed in the agent's own pane is, and the mark
//!   says it came from Chat, so it never authorises what only the agent's own pane does (an upgrade, a quit, an
//!   `ESCALATE=required` message). An agent that is not running, or cannot take a turn now, gets it as a jekt (below), which
//!   is held for it.
//! - Every other wake is a jekt whose marker says `VIA=chat CHAT=<conversation>`: at most `info`, no `ESCALATE`, from the
//!   person (`?person:local`, which is no agent id, so no reply to it is offered) and answered in the conversation
//!   (`InjectionRequest::chat`, set here and nowhere a request body can reach). A burst of them for one agent and
//!   conversation is one message with the last few (`Digests`).
//! - It goes to this computer's agents only. A chat jekt is never forwarded to another instance, the LAN or the relay: the
//!   forwarded copy would be unproven there (delivery to an agent on another computer is the tiers' work, PR 10).
//!
//! An agent's post wakes nobody (`who_is_woken`), so nothing here is reachable from an agent's `Chat post` or `Message send`.

use std::sync::{LazyLock, Mutex};

use crate::backend::chat::bridge::{self, Arrival, DigestLine, Digests, Flush, Sender, Wake};
use crate::backend::chat::{local_person, ChatConversation, ChatMessage};
use crate::backend::message_origin::MessageOrigin;
use crate::backend::reactive::sanitize::{quote_in_jekt, sanitize_message};
use crate::backend::reactive::{ChatVia, InjectionRequest, CHAT_SENDER};
use crate::backend::rpc_types::AttachmentRef;

use agentmux_common::jekt_files::bind_msgid;
use agentmux_common::time::now_ms;

use super::AppState;

static DIGESTS: LazyLock<Mutex<Digests>> = LazyLock::new(Default::default);

/// A stored post: wake the agents it addresses. Returns who it woke (for the caller and the tests); the deliveries run on
/// their own, so a post never waits for an agent.
pub(crate) fn posted(state: &AppState, sender: Sender, message: &ChatMessage) -> Vec<Wake> {
    // An agent's post wakes nobody: no need to read the conversation to find that out.
    if !matches!(sender, Sender::LocalPerson) {
        return Vec::new();
    }
    let Ok(conversation) = state.mstore.chat_conversation_for(&message.conversation, &local_person()) else { return Vec::new() };
    let wakes = bridge::who_is_woken(&sender, &conversation, message);
    if wakes.is_empty() {
        return wakes;
    }
    DIGESTS.lock().unwrap_or_else(|e| e.into_inner()).tidy(now_ms());
    let Ok(runtime) = tokio::runtime::Handle::try_current() else { return wakes };
    for wake in wakes.iter().cloned() {
        runtime.spawn(deliver(state.clone(), conversation.clone(), message.clone(), wake));
    }
    wakes
}

async fn deliver(state: AppState, conversation: ChatConversation, message: ChatMessage, wake: Wake) {
    if wake.as_user && deliver_as_the_persons_turn(&state, &conversation, &message, &wake.agent).await {
        return;
    }
    let line = DigestLine { author: message.author.name.clone(), message_id: message.id.clone(), body: message.body.clone(), files: bridge::files_of(&message) };
    let arrival = DIGESTS.lock().unwrap_or_else(|e| e.into_inner()).arrive(&wake.agent, &conversation.id, line, now_ms());
    match arrival {
        Arrival::Now(burst) => send_jekt(&state, &conversation, &wake.agent, &burst).await,
        Arrival::Queued { flush_at_ms, first: true } => flush_later(state, conversation, wake.agent, flush_at_ms).await,
        Arrival::Queued { first: false, .. } => {}
    }
}

/// Wait for the end of the window, then send what waited.
async fn flush_later(state: AppState, conversation: ChatConversation, agent: String, mut at_ms: i64) {
    loop {
        let wait = (at_ms - now_ms()).max(0) as u64;
        tokio::time::sleep(std::time::Duration::from_millis(wait)).await;
        let flushed = DIGESTS.lock().unwrap_or_else(|e| e.into_inner()).flush(&agent, &conversation.id, now_ms());
        match flushed {
            Flush::Ready(burst) => return send_jekt(&state, &conversation, &agent, &burst).await,
            Flush::NotYet(at) => at_ms = at,
            Flush::Nothing => return,
        }
    }
}

/// The running agent a member named `name` stands for, when it is one of this instance's own: exactly one agent defined
/// here answers to the name, and exactly one running pane carries that agent's uid. A member that is not defined here (an
/// agent of another computer with the same name) gets no turn of the person's, only a jekt.
fn registered(state: &AppState, name: &str) -> Option<crate::backend::reactive::AgentRegistration> {
    let defs: Vec<String> = state.mstore.agent_defs_for_target(name).ok()?.into_iter().map(|d| d.id).collect();
    the_one_local(state.reactive_handler.list_agents(), &defs)
}

/// The one registration of the one local definition.
fn the_one_local(registrations: Vec<crate::backend::reactive::AgentRegistration>, local_ids: &[String]) -> Option<crate::backend::reactive::AgentRegistration> {
    let [uid] = local_ids else { return None };
    let mut of_it = registrations.into_iter().filter(|r| r.uid.as_deref() == Some(uid.as_str()));
    match (of_it.next(), of_it.next()) {
        (Some(one), None) => Some(one),
        _ => None,
    }
}

/// The person's direct message as their own turn, with the chat mark: `true` when the agent took it.
async fn deliver_as_the_persons_turn(state: &AppState, conversation: &ChatConversation, message: &ChatMessage, agent: &str) -> bool {
    let Some(reg) = registered(state, agent) else { return false };
    let deps = crate::server::agent_handlers::AgentTurnDeps::from_state(state);
    // Their words as every delivered body is made: control characters dropped, marker-like lines quoted.
    let text = crate::backend::reactive::device_turn_message(&message.body);
    match super::app_api::fleet::deliver_turn_with_files(&deps, reg.block_id, text, persons_origin(conversation), turn_files(message)).await {
        Ok(()) => true,
        Err(why) => {
            tracing::info!(agent = %agent, conversation = %conversation.id, "chat: the agent can't take the person's message as a turn now ({why}); sending it as a jekt");
            false
        }
    }
}

/// The files of the person's message, for the turn it starts. A name goes in the list srv writes under their words, so a
/// marker in it is quoted like one in the words.
fn turn_files(message: &ChatMessage) -> Vec<AttachmentRef> {
    message.attachments.iter().map(|a| AttachmentRef { id: a.hash.clone(), name: quote_in_jekt(&sanitize_message(&a.name)) }).collect()
}

/// The origin of the person's own direct message: the only one with the chat mark. Only this module builds it, and only
/// for [`Sender::LocalPerson`] (`who_is_woken`).
fn persons_origin(conversation: &ChatConversation) -> MessageOrigin {
    MessageOrigin::chat_user(&conversation.id)
}

/// The jekt for `burst`: from the person's key, saying which conversation, with nothing a body could set.
fn jekt_request(conversation: &ChatConversation, agent: &str, burst: &bridge::Burst) -> InjectionRequest {
    let label = bridge::conversation_label(conversation, agent);
    // Files go as they do with any jekt on this computer: by hash, under a message id that binds the list.
    let files = Some(bridge::burst_files(burst).0).filter(|f| !f.is_empty());
    InjectionRequest {
        request_id: files.as_deref().map(|f| bind_msgid(&format!("chat-{}", uuid::Uuid::new_v4()), f)),
        files,
        target_agent: agent.to_string(),
        message: bridge::digest_text(&label, &conversation.id, burst),
        source_agent: Some(CHAT_SENDER.to_string()),
        chat: Some(ChatVia { conversation: conversation.id.clone() }),
        ..Default::default()
    }
}

async fn send_jekt(state: &AppState, conversation: &ChatConversation, agent: &str, burst: &bridge::Burst) {
    let req = jekt_request(conversation, agent, burst);
    let answer = super::reactive::deliver(state, super::ReactiveAuthVia::FullAuthKey, "", req).await;
    if answer.get("success").and_then(serde_json::Value::as_bool) != Some(true) {
        tracing::info!(agent = %agent, conversation = %conversation.id, answer = %answer, "chat: the message was not delivered to the agent");
    }
}

#[cfg(test)]
#[path = "tests/chat_bridge_tests.rs"]
mod tests;
