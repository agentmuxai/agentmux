// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! The RPC commands of Chat (docs/specs/SPEC_CHAT_COLLABORATIVE_PANE_2026_12_07.md): the AgentMux window's own calls on
//! the conversation store (`backend/storage/chat.rs`), and the one event (`chat:changed`) that tells every window
//! something changed, so the pane never polls.
//!
//! Window only. A person's call is made as the local person; an agent reaches Chat through its own tool
//! (`chat_agent.rs`, `POST /api/v1/chat/:action`), which goes through the same store rules. An agent's connection is
//! refused here, whoever it claims to be, so `chat.post` is the one place a message is made as the person: the only
//! source of the person's chat mark (`chat_bridge.rs`).

use std::collections::HashMap;
use std::sync::Arc;

use crate::backend::chat::bridge::Sender;
use crate::backend::agent_runtime_state::AgentRuntimeState;
use crate::backend::chat::{
    local_person, presence_of_agent, resolve_attachments, ChatBlocksResult, ChatAttachment, ChatAttachmentRef, MAX_ATTACHMENTS, ChatChangedEvent, ChatConversation, ChatConversationKind, ChatError, ChatListResult, ChatMessage, ChatMessageState,
    ChatPresenceEvent, ChatPresenceResult, ChatPresenceState, ChatPrincipal, ChatPrincipalKind, ChatReadResult, ChatSearchResult, ChatUnread,
    CommandChatAddMemberData, CommandChatBlockData, CommandChatBlocksData, CommandChatCreateData, CommandChatDeleteData, CommandChatEditData, CommandChatListData, CommandChatMarkReadData,
    CommandChatMessageData, CommandChatPresenceData, CommandChatSetPresenceData, CommandChatTypingData, PresenceTracker,
    CommandChatMuteData, CommandChatPeopleData, CommandChatPostData, CommandChatReactData, CommandChatReadData, CommandChatRemoveMemberData, CommandChatSearchData,
};
use crate::backend::mps::Broker;
use crate::backend::mps_events::{ChatChanged, ChatPresence};
use crate::backend::rpc::engine::WshRpcEngine;
use crate::backend::rpc_types::{
    COMMAND_CHAT_ADDMEMBER, COMMAND_CHAT_BLOCK, COMMAND_CHAT_BLOCKS, COMMAND_CHAT_CREATE, COMMAND_CHAT_DELETE, COMMAND_CHAT_EDIT, COMMAND_CHAT_LIST, COMMAND_CHAT_MARKREAD,
    COMMAND_CHAT_MESSAGE, COMMAND_CHAT_MUTE, COMMAND_CHAT_PEOPLE, COMMAND_CHAT_POST, COMMAND_CHAT_PRESENCE, COMMAND_CHAT_READ, COMMAND_CHAT_REACT,
    COMMAND_CHAT_REMOVEMEMBER, COMMAND_CHAT_SEARCH, COMMAND_CHAT_SETPRESENCE, COMMAND_CHAT_TYPING, COMMAND_CHAT_UNBLOCK,
};
use crate::backend::storage::chat::{NewConversation, NewMessage};
use crate::backend::storage::store::Store;

use super::AppState;

use agentmux_common::time::now_ms;

/// The one tracker of this srv. Handlers are registered once per window's connection, so a tracker made there would be
/// one per window: each would hold its own state and publish its own changes, and the windows would flip each other.
fn shared_presence() -> Arc<PresenceTracker> {
    static TRACKER: std::sync::OnceLock<Arc<PresenceTracker>> = std::sync::OnceLock::new();
    TRACKER.get_or_init(|| Arc::new(PresenceTracker::new())).clone()
}

/// What a handler works on: the store, the broker, and who is calling (the local person).
#[derive(Clone)]
pub(crate) struct ChatHandle {
    store: Arc<Store>,
    broker: Arc<Broker>,
    state: AppState,
    presence: Arc<PresenceTracker>,
}

impl ChatHandle {
    pub(crate) fn new(state: &AppState) -> Self {
        Self { store: state.mstore.clone(), broker: state.broker.clone(), state: state.clone(), presence: shared_presence() }
    }

    /// Tell the windows about a change in `conversation`, with the local person's counts as they are now (whoever made the
    /// change: the windows show the person's). The event names the message; the pane reads it with `chat.message`.
    pub(crate) fn changed(&self, _by: &ChatPrincipal, conversation: &str, message_id: Option<&str>, conversation_changed: bool) {
        let counts = self.store.chat_unread(conversation, &local_person()).unwrap_or(ChatUnread { conversation: conversation.to_string(), unread: 0, mentions: 0 });
        let event = ChatChangedEvent {
            conversation: conversation.to_string(),
            message_id: message_id.map(str::to_string),
            conversation_changed,
            unread: counts.unread,
            mentions: counts.mentions,
        };
        self.broker.publish_event::<ChatChanged>(&event, vec![], 0);
    }

    pub(crate) fn list(&self, me: &ChatPrincipal) -> Result<ChatListResult, ChatError> {
        super::chat_system::ensure_repo_channels(&self.state);
        let mut conversations = self.store.chat_conversations(me)?;
        super::chat_system::hide_idle_feed(&self.state, &mut conversations);
        Ok(ChatListResult { me: me.clone(), conversations })
    }

    pub(crate) fn create(&self, me: &ChatPrincipal, cmd: CommandChatCreateData) -> Result<ChatConversation, ChatError> {
        super::chat_lan::members_reachable(&self.state, &cmd.members)?;
        let new = NewConversation { kind: cmd.kind, name: cmd.name, topic: cmd.topic, members: cmd.members };
        let conversation = self.store.chat_conversation_create(&new, me, now_ms())?;
        self.changed(me, &conversation.id, None, true);
        super::chat_lan::conversation_changed(&self.state, &conversation.id, Vec::new());
        Ok(conversation)
    }

    pub(crate) fn read(&self, me: &ChatPrincipal, cmd: CommandChatReadData) -> Result<ChatReadResult, ChatError> {
        // A repository's channel is read from the channel's own table.
        let conversation = self.store.chat_conversation_for(&cmd.conversation, me)?;
        if let Some(page) = super::chat_system::read_system(&self.state, &conversation, &cmd) {
            let mut page = page?;
            self.store.chat_fold(me, &mut page.messages)?;
            return Ok(page);
        }
        let page = self.store.chat_read(&cmd.conversation, me, cmd.before.as_deref(), cmd.after.as_deref(), cmd.limit)?;
        Ok(ChatReadResult { messages: page.messages, has_older: page.has_older, has_newer: page.has_newer })
    }

    /// The messages of a conversation that hold every word of a search, newest first.
    pub(crate) fn search(&self, me: &ChatPrincipal, cmd: CommandChatSearchData) -> Result<ChatSearchResult, ChatError> {
        let page = self.store.chat_search(&cmd.conversation, me, &cmd.query, cmd.before.as_deref(), cmd.limit)?;
        Ok(ChatSearchResult { messages: page.messages, has_more: page.has_more })
    }

    /// One message, for a member of its conversation: what the pane reads after `chat:changed` names it.
    pub(crate) fn message(&self, me: &ChatPrincipal, cmd: CommandChatMessageData) -> Result<ChatMessage, ChatError> {
        match self.store.chat_message(&cmd.message_id, me) {
            // A post of a repository's channel is read from the channel's table.
            Err(ChatError::NotFound(_)) => {
                let mut message = super::chat_system::message(&self.state, &cmd.message_id).ok_or_else(|| ChatError::NotFound("that message".to_string()))?;
                self.store.chat_fold(me, std::slice::from_mut(&mut message))?;
                Ok(message)
            }
            found => found,
        }
    }

    /// Store `cmd` as `me`'s message and wake the agents it addresses. `sender` is what the route proved (the window's
    /// proof, or an agent's token): the bridge decides from it and not from the message.
    pub(crate) fn post(&self, me: &ChatPrincipal, sender: Sender, cmd: CommandChatPostData, attachments: CheckedAttachments) -> Result<ChatMessage, ChatError> {
        self.post_new(me, sender, cmd, attachments).map(|(message, _)| message)
    }

    /// `post`, and whether the message is new: the same `client_id` again answers the stored one (false).
    /// `attachments` are the post's files as `chat::attachments::resolve` checked them against the attachment store.
    pub(crate) fn post_new(
        &self,
        me: &ChatPrincipal,
        sender: Sender,
        cmd: CommandChatPostData,
        attachments: CheckedAttachments,
    ) -> Result<(ChatMessage, bool), ChatError> {
        let conversation = self.store.chat_conversation_for(&cmd.conversation, me)?;
        if conversation.kind == ChatConversationKind::System {
            // A repository's channel takes a person's post as the channel's own; the System feed is read-only.
            let Some(repo) = super::chat_system::repo_of(&conversation) else {
                return Err(ChatError::Forbidden("the System feed is read-only".to_string()));
            };
            if !cmd.attachments.is_empty() || cmd.reply_to.is_some() {
                return Err(ChatError::Forbidden("a repository's channel takes words only".to_string()));
            }
            let message = super::chat_system::post(&self.state, me, &conversation.id, repo, &cmd.body, cmd.client_id.as_deref())?;
            self.changed(me, &conversation.id, Some(&message.id), false);
            return Ok((message, true));
        }
        let new = NewMessage {
            body: cmd.body,
            reply_to: cmd.reply_to,
            client_id: cmd.client_id,
            mentions: cmd.mentions,
            attachments: attachments.0,
            details: attachments.1,
            via: None,
            id: None,
            created: None,
            // A conversation another machine started waits for that machine to take the message; only a person's words go there for now.
            sending: self.waits_for_peer(&cmd.conversation)?,
        };
        if !new.attachments.is_empty() && self.store.chat_is_shared(&cmd.conversation).unwrap_or(false) {
            // The files go to the other machines as they are asked for (sealed), under the LAN's limits; an agent's words are not sent there at all yet.
            if me.kind != ChatPrincipalKind::Person {
                return Err(ChatError::Forbidden("an agent's files are not sent to other machines yet".to_string()));
            }
            let manifest: Vec<agentmux_common::jekt_files::JektFile> =
                new.details.iter().map(|d| agentmux_common::jekt_files::JektFile { sha256: d.hash.clone(), name: d.name.clone(), size: u64::try_from(d.size).unwrap_or(0) }).collect();
            agentmux_common::jekt_files::validate_for_tier(&manifest, "lan").map_err(ChatError::Invalid)?;
        }
        if new.sending && me.kind != ChatPrincipalKind::Person {
            return Err(ChatError::Forbidden("an agent cannot yet post in a conversation another machine started".to_string()));
        }
        let (mut message, inserted) = self.store.chat_post(&cmd.conversation, me, &new, now_ms())?;
        // "Send again": the caller's own message that didn't reach the other machine waits again and is queued once more.
        if !inserted && message.state == ChatMessageState::Failed && !message.deleted {
            message = self.store.chat_message_state_set(&message.id, ChatMessageState::Sending)?;
            super::chat_lan::message_stored(&self.state, &message);
            self.changed(me, &message.conversation, Some(&message.id), false);
        }
        if inserted {
            if self.store.chat_is_shared(&message.conversation).unwrap_or(false) {
                super::chat_lan::message_stored(&self.state, &message);
            }
            if self.presence.stopped_typing(&message.conversation, me) {
                self.publish_presence(&message.conversation); // a message ends the typing hint
            }
            super::chat_bridge::posted(&self.state, sender, &message);
            self.changed(me, &cmd.conversation, Some(&message.id), false);
        }
        Ok((message, inserted))
    }

    /// A message here waits for another machine to take it: the conversation is another machine's, or it is a direct message with a person of another machine.
    fn waits_for_peer(&self, conversation: &str) -> Result<bool, ChatError> {
        if self.store.chat_home(conversation)?.is_some() {
            return Ok(true);
        }
        Ok(self.store.chat_is_shared(conversation)? && self.store.chat_conversation_any(conversation)?.kind == ChatConversationKind::Dm)
    }

    /// A message in a conversation another machine keeps is changed through that machine (`chat_lan::change`), not here: only the window goes there, so an
    /// agent, who is not in such a conversation, is told so.
    fn refuse_in_a_copy(&self, message_id: &str, me: &ChatPrincipal) -> Result<(), ChatError> {
        let message = self.store.chat_message(message_id, me)?;
        if self.store.chat_home(&message.conversation)?.is_some() {
            return Err(ChatError::Forbidden("a conversation another machine keeps is changed through that machine".to_string()));
        }
        Ok(())
    }

    pub(crate) fn mark_read(&self, me: &ChatPrincipal, cmd: CommandChatMarkReadData) -> Result<ChatUnread, ChatError> {
        // A repository's channel has no read cursor: nothing to move, nothing unread.
        let conversation = self.store.chat_conversation_for(&cmd.conversation, me)?;
        if conversation.kind == ChatConversationKind::System && conversation.system_ref.is_some() {
            return Ok(ChatUnread { conversation: conversation.id, unread: 0, mentions: 0 });
        }
        let before = self.store.chat_unread(&cmd.conversation, me)?;
        let unread = self.store.chat_mark_read(&cmd.conversation, me, &cmd.up_to)?;
        // Only a count that moved is told: a pane marks again on a change, so telling of none would loop.
        if unread != before {
            self.changed(me, &cmd.conversation, None, false);
        }
        Ok(unread)
    }

    pub(crate) fn edit(&self, me: &ChatPrincipal, cmd: CommandChatEditData) -> Result<ChatMessage, ChatError> {
        self.refuse_in_a_copy(&cmd.message_id, me)?;
        let message = self.store.chat_edit(&cmd.message_id, me, &cmd.body, now_ms())?;
        self.changed(me, &message.conversation, Some(&message.id), false);
        super::chat_lan::change_stored(&self.state, &message.conversation, me, &message.id, super::chat_lan::Change::Edit(message.body.clone()));
        Ok(message)
    }

    pub(crate) fn delete(&self, me: &ChatPrincipal, cmd: CommandChatDeleteData) -> Result<ChatMessage, ChatError> {
        self.refuse_in_a_copy(&cmd.message_id, me)?;
        let message = self.store.chat_delete(&cmd.message_id, me, now_ms())?;
        self.changed(me, &message.conversation, Some(&message.id), false);
        super::chat_lan::change_stored(&self.state, &message.conversation, me, &message.id, super::chat_lan::Change::Delete);
        Ok(message)
    }

    pub(crate) fn react(&self, me: &ChatPrincipal, cmd: CommandChatReactData) -> Result<ChatMessage, ChatError> {
        self.refuse_in_a_copy(&cmd.message_id, me)?;
        let message = self.store.chat_react(&cmd.message_id, me, &cmd.emoji, cmd.on, now_ms())?;
        self.changed(me, &message.conversation, Some(&message.id), false);
        super::chat_lan::change_stored(&self.state, &message.conversation, me, &message.id, super::chat_lan::Change::React { emoji: cmd.emoji, on: cmd.on });
        Ok(message)
    }

    pub(crate) fn mute(&self, me: &ChatPrincipal, cmd: CommandChatMuteData) -> Result<ChatConversation, ChatError> {
        let conversation = self.store.chat_mute(&cmd.conversation, me, cmd.muted)?;
        self.changed(me, &cmd.conversation, None, true);
        Ok(conversation)
    }

    pub(crate) fn add_member(&self, me: &ChatPrincipal, cmd: CommandChatAddMemberData) -> Result<ChatConversation, ChatError> {
        super::chat_lan::members_reachable(&self.state, std::slice::from_ref(&cmd.member))?;
        let conversation = self.store.chat_add_member(&cmd.conversation, me, &cmd.member, now_ms())?;
        self.changed(me, &cmd.conversation, None, true);
        super::chat_lan::conversation_changed(&self.state, &cmd.conversation, Vec::new());
        Ok(conversation)
    }

    /// The conversation as the caller now sees it; none when the caller left (or it ended).
    pub(crate) fn remove_member(&self, me: &ChatPrincipal, cmd: CommandChatRemoveMemberData) -> Result<Option<ChatConversation>, ChatError> {
        // The machines of the people in it now, before one is taken out: they are all told who is left (the one taken out learns it is out).
        let holders = super::chat_lan::holders_of(&self.state, &cmd.conversation);
        let conversation = self.store.chat_remove_member(&cmd.conversation, me, &cmd.principal)?;
        self.changed(me, &cmd.conversation, None, true);
        // Also when the local person left: the others are told who is in it now.
        super::chat_lan::conversation_changed(&self.state, &cmd.conversation, holders);
        Ok(conversation)
    }

    /// Who is here or typing changed in `conversation`. The event names the conversation only: a broker event reaches
    /// every subscriber, so a window that shows it asks `chat.presence`, which answers a member.
    fn publish_presence(&self, conversation: &str) {
        self.broker.publish_event::<ChatPresence>(&ChatPresenceEvent { conversation: conversation.to_string() }, vec![], 0);
    }

    /// The caller is typing in a conversation they are in: told to the windows, at most once a second, and not stored.
    pub(crate) fn typing(&self, me: &ChatPrincipal, cmd: CommandChatTypingData) -> Result<(), ChatError> {
        let now = now_ms();
        if !self.presence.typing_due(&cmd.conversation, me, now) {
            return Ok(());
        }
        self.store.chat_conversation_for(&cmd.conversation, me)?; // a member, or this fails
        self.publish_presence(&cmd.conversation);
        Ok(())
    }

    /// The window says the person is online or away; a change is told to every conversation they are in.
    pub(crate) fn set_presence(&self, me: &ChatPrincipal, cmd: CommandChatSetPresenceData) -> Result<(), ChatError> {
        let before = self.presence.set_person(me, cmd.state, now_ms()).map_err(ChatError::Invalid)?;
        if before != cmd.state {
            for c in self.store.chat_conversations(me)?.into_iter().filter(|c| c.kind != ChatConversationKind::System) {
                self.publish_presence(&c.id);
            }
        }
        Ok(())
    }

    /// Each member of a conversation the caller is in, how they read now, and who is typing. `agents` is the Swarm's
    /// view by chat id.
    pub(crate) fn presence(
        &self,
        me: &ChatPrincipal,
        conversation: &ChatConversation,
        agents: &HashMap<String, ChatPresenceState>,
    ) -> ChatPresenceResult {
        let now = now_ms();
        ChatPresenceResult {
            members: self.presence.entries(&conversation.members, me, agents, now),
            typing: self.presence.typing_now(&conversation.id, now),
        }
    }

    pub(crate) fn block(&self, me: &ChatPrincipal, cmd: CommandChatBlockData) -> Result<(), ChatError> {
        self.store.chat_block(me, &cmd.principal, now_ms())?;
        self.block_changed(me, &cmd.principal)
    }

    pub(crate) fn unblock(&self, me: &ChatPrincipal, cmd: CommandChatBlockData) -> Result<(), ChatError> {
        self.store.chat_unblock(me, &cmd.principal)?;
        self.block_changed(me, &cmd.principal)
    }

    /// A block changes the counts of the conversations the principal is in, so the person's windows list them again. The
    /// event goes to this machine's windows only and names no block.
    fn block_changed(&self, me: &ChatPrincipal, principal: &str) -> Result<(), ChatError> {
        for c in self.store.chat_conversations(me)?.into_iter().filter(|c| c.members.iter().any(|m| m.principal.key() == principal)) {
            self.changed(me, &c.id, None, true);
        }
        Ok(())
    }

    pub(crate) fn blocks(&self, me: &ChatPrincipal, _cmd: CommandChatBlocksData) -> Result<ChatBlocksResult, ChatError> {
        Ok(ChatBlocksResult { blocked: self.store.chat_blocks(me)? })
    }
}

/// The window's own call: refuses a registered agent (whatever it claims) and a connection the host did not prove.
fn person(ctx: &crate::backend::rpc_types::RpcContext) -> Result<ChatPrincipal, String> {
    super::agent_handlers::window_only(ctx)?;
    Ok(local_person())
}

/// A post's files as the store keeps them: what the message names, and what the store knows of each.
pub(crate) type CheckedAttachments = (Vec<ChatAttachmentRef>, Vec<ChatAttachment>);

/// The files of a post, as the attachment store knows them (`chat::attachments::resolve`). Each one is kept from the
/// store's sweep of files that were never sent (7 days) once a message holds it, as a file sent to an agent is.
async fn checked_attachments(state: &AppState, refs: &[ChatAttachmentRef]) -> Result<CheckedAttachments, ChatError> {
    if refs.is_empty() {
        return Ok((Vec::new(), Vec::new()));
    }
    if refs.len() > MAX_ATTACHMENTS * 2 {
        return Err(ChatError::Invalid(format!("a message has at most {MAX_ATTACHMENTS} attachments")));
    }
    let svc = crate::backend::attachments::init(state.broker.clone(), state.config_watcher.clone());
    let ids: Vec<String> = refs.iter().map(|r| r.hash.clone()).collect();
    let found = svc.info(&ids).await;
    let checked = resolve_attachments(refs, &found)?;
    for a in &checked.0 {
        svc.store().mark_sent(&a.hash);
    }
    Ok(checked)
}

/// An agent's chat id: its route name, lower case (the id the store keeps a member under).
fn agent_chat_id(name: &str) -> String {
    crate::backend::reactive::sanitize::route_name(name).unwrap_or_default().to_ascii_lowercase()
}

/// How the Swarm shows each agent, by chat id.
async fn agent_states(state: AppState) -> HashMap<String, ChatPresenceState> {
    let now = agentmux_common::time::now_ms_u64();
    tokio::task::spawn_blocking(move || {
        super::agent_runtime::list(&state, now).into_iter().map(|r| (agent_chat_id(&r.name), presence_of_agent(r.state))).collect()
    })
    .await
    .unwrap_or_default()
}

/// An agent's state changed (the Swarm's loop calls this): tell each conversation it is in. Blocking (reads the store).
pub(crate) fn agent_state_changed(state: &AppState, name: &str, runtime: AgentRuntimeState) {
    let who = ChatPrincipal { kind: ChatPrincipalKind::Agent, id: agent_chat_id(name), name: name.to_string() };
    if !shared_presence().agent_changed(&who.id, presence_of_agent(runtime)) {
        return; // it reads the same as what the windows were last told
    }
    let Ok(conversations) = state.mstore.chat_conversations(&who) else { return };
    for c in conversations.into_iter().filter(|c| c.kind != ChatConversationKind::System) {
        state.broker.publish_event::<ChatPresence>(&ChatPresenceEvent { conversation: c.id }, vec![], 0);
    }
}

fn shown(e: ChatError) -> String {
    e.to_string()
}

/// The commands that name a drone (as a member, or in a post's `@drone run`): each checks the drone against the drones that exist.
fn register_drone_aware(engine: &Arc<WshRpcEngine>, handle: &ChatHandle, state: &AppState) {
    let h = handle.clone();
    let st = state.clone();
    engine.register_typed(COMMAND_CHAT_CREATE, move |mut cmd: CommandChatCreateData, ctx| {
        let (h, st) = (h.clone(), st.clone());
        async move {
            let me = person(&ctx)?;
            // A drone among the members must exist, and is known by its own name.
            cmd.members = cmd.members.into_iter().map(|m| super::chat_drones::checked_member(&st, m)).collect::<Result<_, _>>()?;
            h.create(&me, cmd).map_err(shown)
        }
    });
    let h = handle.clone();
    let st = state.clone();
    engine.register_typed(COMMAND_CHAT_POST, move |cmd: CommandChatPostData, ctx| {
        let (h, st) = (h.clone(), st.clone());
        async move {
            let me = person(&ctx)?;
            // The person's own `@drone run <name>` (spec 3.6): refused before anything is stored when it can't run, started once
            // after the post is stored (a retry of the same post starts nothing).
            let drone = super::chat_drones::before_post(&st, &cmd.conversation, &cmd.body)?;
            let attachments = checked_attachments(&st, &cmd.attachments).await.map_err(shown)?;
            let (message, inserted) = h.post_new(&me, Sender::LocalPerson, cmd, attachments).map_err(shown)?;
            if let (Some(drone), true) = (drone, inserted) {
                super::chat_drones::start_run(&st, &drone, &message.conversation, &message.id).await;
            }
            Ok(message)
        }
    });
    let h = handle.clone();
    let st = state.clone();
    engine.register_typed(COMMAND_CHAT_ADDMEMBER, move |mut cmd: CommandChatAddMemberData, ctx| {
        let (h, st) = (h.clone(), st.clone());
        async move {
            let me = person(&ctx)?;
            // A drone must exist, and is known by its own name.
            cmd.member = super::chat_drones::checked_member(&st, cmd.member)?;
            // In a conversation another machine keeps, that machine decides: it is asked, and the copy follows.
            if let Some(home) = st.mstore.chat_home(&cmd.conversation).map_err(shown)? {
                let asked = super::chat_lan::members_in_copy(&st, &h, &home, &cmd.conversation, super::chat_lan::MemberChange::Add(cmd.member)).await.map_err(shown)?;
                return asked.ok_or_else(|| "that conversation is not there any more".to_string());
            }
            h.add_member(&me, cmd).map_err(shown)
        }
    });
}

/// Edit, delete and react: in a conversation another machine keeps, that machine is asked first (`chat_lan::change`).
fn register_message_changes(engine: &Arc<WshRpcEngine>, handle: &ChatHandle, state: &AppState) {
    let h = handle.clone();
    let st = state.clone();
    engine.register_typed(COMMAND_CHAT_EDIT, move |cmd: CommandChatEditData, ctx| {
        let (h, st) = (h.clone(), st.clone());
        async move {
            person(&ctx)?;
            super::chat_lan::change(&st, &h, &cmd.message_id, super::chat_lan::Change::Edit(cmd.body)).await.map_err(shown)
        }
    });
    let h = handle.clone();
    let st = state.clone();
    engine.register_typed(COMMAND_CHAT_DELETE, move |cmd: CommandChatDeleteData, ctx| {
        let (h, st) = (h.clone(), st.clone());
        async move {
            person(&ctx)?;
            super::chat_lan::change(&st, &h, &cmd.message_id, super::chat_lan::Change::Delete).await.map_err(shown)
        }
    });
    let h = handle.clone();
    let st = state.clone();
    engine.register_typed(COMMAND_CHAT_REACT, move |cmd: CommandChatReactData, ctx| {
        let (h, st) = (h.clone(), st.clone());
        async move {
            person(&ctx)?;
            super::chat_lan::change(&st, &h, &cmd.message_id, super::chat_lan::Change::React { emoji: cmd.emoji, on: cmd.on }).await.map_err(shown)
        }
    });
}

pub(crate) fn register_chat_handlers(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let handle = ChatHandle::new(state);
    register_drone_aware(engine, &handle, state);
    register_message_changes(engine, &handle, state);
    let h = handle.clone();
    engine.register_typed(COMMAND_CHAT_LIST, move |_cmd: CommandChatListData, ctx| {
        let h = h.clone();
        async move { h.list(&person(&ctx)?).map_err(shown) }
    });
    let h = handle.clone();
    engine.register_typed(COMMAND_CHAT_READ, move |cmd: CommandChatReadData, ctx| {
        let h = h.clone();
        async move { h.read(&person(&ctx)?, cmd).map_err(shown) }
    });
    let h = handle.clone();
    engine.register_typed(COMMAND_CHAT_MESSAGE, move |cmd: CommandChatMessageData, ctx| {
        let h = h.clone();
        async move { h.message(&person(&ctx)?, cmd).map_err(shown) }
    });
    let h = handle.clone();
    engine.register_typed(COMMAND_CHAT_PEOPLE, move |_cmd: CommandChatPeopleData, ctx| {
        let h = h.clone();
        async move {
            person(&ctx)?;
            Ok(super::chat_lan::people(&h.state))
        }
    });
    let h = handle.clone();
    engine.register_typed(COMMAND_CHAT_SEARCH, move |cmd: CommandChatSearchData, ctx| {
        let h = h.clone();
        async move { h.search(&person(&ctx)?, cmd).map_err(shown) }
    });
    let h = handle.clone();
    engine.register_typed(COMMAND_CHAT_MARKREAD, move |cmd: CommandChatMarkReadData, ctx| {
        let h = h.clone();
        async move { h.mark_read(&person(&ctx)?, cmd).map_err(shown) }
    });
    let h = handle.clone();
    engine.register_typed(COMMAND_CHAT_MUTE, move |cmd: CommandChatMuteData, ctx| {
        let h = h.clone();
        async move { h.mute(&person(&ctx)?, cmd).map_err(shown) }
    });
    let h = handle.clone();
    engine.register_typed(COMMAND_CHAT_TYPING, move |cmd: CommandChatTypingData, ctx| {
        let h = h.clone();
        async move { h.typing(&person(&ctx)?, cmd).map_err(shown) }
    });
    let h = handle.clone();
    engine.register_typed(COMMAND_CHAT_SETPRESENCE, move |cmd: CommandChatSetPresenceData, ctx| {
        let h = h.clone();
        async move { h.set_presence(&person(&ctx)?, cmd).map_err(shown) }
    });
    let h = handle.clone();
    let st = state.clone();
    engine.register_typed(COMMAND_CHAT_PRESENCE, move |cmd: CommandChatPresenceData, ctx| {
        let h = h.clone();
        let st = st.clone();
        async move {
            let me = person(&ctx)?;
            let conversation = h.store.chat_conversation_for(&cmd.conversation, &me).map_err(shown)?;
            let has_agent = conversation.members.iter().any(|m| m.principal.kind == ChatPrincipalKind::Agent);
            let agents = if has_agent { agent_states(st.clone()).await } else { HashMap::new() };
            let mut result = h.presence(&me, &conversation, &agents);
            super::chat_lan::remote_presence(&st, &mut result);
            Ok(result)
        }
    });
    let h = handle.clone();
    let st = state.clone();
    engine.register_typed(COMMAND_CHAT_REMOVEMEMBER, move |cmd: CommandChatRemoveMemberData, ctx| {
        let h = h.clone();
        let st = st.clone();
        async move {
            let me = person(&ctx)?;
            if let Some(home) = st.mstore.chat_home(&cmd.conversation).map_err(shown)? {
                return super::chat_lan::members_in_copy(&st, &h, &home, &cmd.conversation, super::chat_lan::MemberChange::Remove(cmd.principal)).await.map_err(shown);
            }
            h.remove_member(&me, cmd).map_err(shown)
        }
    });
    let h = handle.clone();
    engine.register_typed(COMMAND_CHAT_BLOCK, move |cmd: CommandChatBlockData, ctx| {
        let h = h.clone();
        async move { h.block(&person(&ctx)?, cmd).map_err(shown) }
    });
    let h = handle.clone();
    engine.register_typed(COMMAND_CHAT_UNBLOCK, move |cmd: CommandChatBlockData, ctx| {
        let h = h.clone();
        async move { h.unblock(&person(&ctx)?, cmd).map_err(shown) }
    });
    let h = handle;
    engine.register_typed(COMMAND_CHAT_BLOCKS, move |cmd: CommandChatBlocksData, ctx| {
        let h = h.clone();
        async move { h.blocks(&person(&ctx)?, cmd).map_err(shown) }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn every_window_connection_shares_one_presence_tracker() {
        let state = crate::server::tests::test_state();
        let (a, b) = (ChatHandle::new(&state), ChatHandle::new(&state));
        assert!(Arc::ptr_eq(&a.presence, &b.presence), "a tracker per connection would give each window its own state");
        let me = local_person();
        a.presence.set_person(&me, ChatPresenceState::Away, now_ms()).unwrap();
        assert_eq!(b.presence.person(&me, now_ms()), ChatPresenceState::Away, "one window's word is read by the other");
    }
}
