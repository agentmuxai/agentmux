// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! The RPC commands of Chat (docs/specs/SPEC_CHAT_COLLABORATIVE_PANE_2026_12_07.md): the AgentMux window's own calls on
//! the conversation store (`backend/storage/chat.rs`), and the one event (`chat:changed`) that tells every window
//! something changed, so the pane never polls.
//!
//! Window only. A person's call is made as the local person; an agent reaches Chat through its own tool (a later PR),
//! which goes through the same store rules. An agent's connection is refused here, whoever it claims to be.

use std::sync::Arc;

use crate::backend::chat::{
    local_person, ChatConversation, ChatChangedEvent, ChatError, ChatListResult, ChatMessage, ChatPrincipal, ChatReadResult, ChatUnread,
    CommandChatAddMemberData, CommandChatCreateData, CommandChatDeleteData, CommandChatEditData, CommandChatListData, CommandChatMarkReadData, CommandChatMessageData,
    CommandChatMuteData, CommandChatPostData, CommandChatReactData, CommandChatReadData, CommandChatRemoveMemberData,
};
use crate::backend::mps::Broker;
use crate::backend::mps_events::ChatChanged;
use crate::backend::rpc::engine::WshRpcEngine;
use crate::backend::rpc_types::{
    COMMAND_CHAT_ADDMEMBER, COMMAND_CHAT_CREATE, COMMAND_CHAT_DELETE, COMMAND_CHAT_EDIT, COMMAND_CHAT_LIST, COMMAND_CHAT_MARKREAD,
    COMMAND_CHAT_MESSAGE, COMMAND_CHAT_MUTE, COMMAND_CHAT_POST, COMMAND_CHAT_READ, COMMAND_CHAT_REACT, COMMAND_CHAT_REMOVEMEMBER,
};
use crate::backend::storage::chat::{NewConversation, NewMessage};
use crate::backend::storage::store::Store;

use super::AppState;

use agentmux_common::time::now_ms;

/// What a handler works on: the store, the broker, and who is calling (the local person).
#[derive(Clone)]
pub(crate) struct ChatHandle {
    store: Arc<Store>,
    broker: Arc<Broker>,
}

impl ChatHandle {
    pub(crate) fn new(state: &AppState) -> Self {
        Self { store: state.mstore.clone(), broker: state.broker.clone() }
    }

    /// Tell the windows about a change in `conversation`, with `me`'s counts as they are now.
    pub(crate) fn changed(&self, me: &ChatPrincipal, conversation: &str, message_id: Option<&str>, conversation_changed: bool) {
        let counts = self.store.chat_unread(conversation, me).unwrap_or(ChatUnread { conversation: conversation.to_string(), unread: 0, mentions: 0 });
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
        Ok(ChatListResult { me: me.clone(), conversations: self.store.chat_conversations(me)? })
    }

    pub(crate) fn create(&self, me: &ChatPrincipal, cmd: CommandChatCreateData) -> Result<ChatConversation, ChatError> {
        let new = NewConversation { kind: cmd.kind, name: cmd.name, topic: cmd.topic, members: cmd.members };
        let conversation = self.store.chat_conversation_create(&new, me, now_ms())?;
        self.changed(me, &conversation.id, None, true);
        Ok(conversation)
    }

    pub(crate) fn read(&self, me: &ChatPrincipal, cmd: CommandChatReadData) -> Result<ChatReadResult, ChatError> {
        let page = self.store.chat_read(&cmd.conversation, me, cmd.before.as_deref(), cmd.after.as_deref(), cmd.limit)?;
        Ok(ChatReadResult { messages: page.messages, has_older: page.has_older, has_newer: page.has_newer })
    }

    /// One message, for a member of its conversation: what the pane reads after `chat:changed` names it.
    pub(crate) fn message(&self, me: &ChatPrincipal, cmd: CommandChatMessageData) -> Result<ChatMessage, ChatError> {
        self.store.chat_message(&cmd.message_id, me)
    }

    pub(crate) fn post(&self, me: &ChatPrincipal, cmd: CommandChatPostData) -> Result<ChatMessage, ChatError> {
        self.post_new(me, cmd).map(|(message, _)| message)
    }

    /// `post`, and whether the message is new: the same `client_id` again answers the stored one (false).
    pub(crate) fn post_new(&self, me: &ChatPrincipal, cmd: CommandChatPostData) -> Result<(ChatMessage, bool), ChatError> {
        let new = NewMessage {
            body: cmd.body,
            reply_to: cmd.reply_to,
            client_id: cmd.client_id,
            mentions: cmd.mentions,
            attachments: cmd.attachments,
            via: None,
        };
        let (message, inserted) = self.store.chat_post(&cmd.conversation, me, &new, now_ms())?;
        if inserted {
            crate::backend::chat::bridge::on_posted(&message, me);
            self.changed(me, &cmd.conversation, Some(&message.id), false);
        }
        Ok((message, inserted))
    }

    pub(crate) fn mark_read(&self, me: &ChatPrincipal, cmd: CommandChatMarkReadData) -> Result<ChatUnread, ChatError> {
        let unread = self.store.chat_mark_read(&cmd.conversation, me, &cmd.up_to)?;
        self.changed(me, &cmd.conversation, None, false);
        Ok(unread)
    }

    pub(crate) fn edit(&self, me: &ChatPrincipal, cmd: CommandChatEditData) -> Result<ChatMessage, ChatError> {
        let message = self.store.chat_edit(&cmd.message_id, me, &cmd.body, now_ms())?;
        self.changed(me, &message.conversation, Some(&message.id), false);
        Ok(message)
    }

    pub(crate) fn delete(&self, me: &ChatPrincipal, cmd: CommandChatDeleteData) -> Result<ChatMessage, ChatError> {
        let message = self.store.chat_delete(&cmd.message_id, me, now_ms())?;
        self.changed(me, &message.conversation, Some(&message.id), false);
        Ok(message)
    }

    pub(crate) fn react(&self, me: &ChatPrincipal, cmd: CommandChatReactData) -> Result<ChatMessage, ChatError> {
        let message = self.store.chat_react(&cmd.message_id, me, &cmd.emoji, cmd.on, now_ms())?;
        self.changed(me, &message.conversation, Some(&message.id), false);
        Ok(message)
    }

    pub(crate) fn mute(&self, me: &ChatPrincipal, cmd: CommandChatMuteData) -> Result<ChatConversation, ChatError> {
        let conversation = self.store.chat_mute(&cmd.conversation, me, cmd.muted)?;
        self.changed(me, &cmd.conversation, None, true);
        Ok(conversation)
    }

    pub(crate) fn add_member(&self, me: &ChatPrincipal, cmd: CommandChatAddMemberData) -> Result<ChatConversation, ChatError> {
        let conversation = self.store.chat_add_member(&cmd.conversation, me, &cmd.member, now_ms())?;
        self.changed(me, &cmd.conversation, None, true);
        Ok(conversation)
    }

    /// The conversation as the caller now sees it; none when the caller left (or it ended).
    pub(crate) fn remove_member(&self, me: &ChatPrincipal, cmd: CommandChatRemoveMemberData) -> Result<Option<ChatConversation>, ChatError> {
        let conversation = self.store.chat_remove_member(&cmd.conversation, me, &cmd.principal)?;
        self.changed(me, &cmd.conversation, None, true);
        Ok(conversation)
    }
}

/// The window's own call: refuses a registered agent (whatever it claims) and a connection the host did not prove.
fn person(ctx: &crate::backend::rpc_types::RpcContext) -> Result<ChatPrincipal, String> {
    super::agent_handlers::window_only(ctx)?;
    Ok(local_person())
}

fn shown(e: ChatError) -> String {
    e.to_string()
}

pub(crate) fn register_chat_handlers(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let handle = ChatHandle::new(state);
    let h = handle.clone();
    engine.register_typed(COMMAND_CHAT_LIST, move |_cmd: CommandChatListData, ctx| {
        let h = h.clone();
        async move { h.list(&person(&ctx)?).map_err(shown) }
    });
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
    let st = state.clone();
    engine.register_typed(COMMAND_CHAT_POST, move |cmd: CommandChatPostData, ctx| {
        let (h, st) = (h.clone(), st.clone());
        async move {
            let me = person(&ctx)?;
            // The person's own `@drone run <name>` (spec 3.6): refused before anything is stored when it can't run, started once
            // after the post is stored (a retry of the same post starts nothing).
            let drone = super::chat_drones::before_post(&st, &cmd.conversation, &cmd.body)?;
            let (message, inserted) = h.post_new(&me, cmd).map_err(shown)?;
            if let (Some(drone), true) = (drone, inserted) {
                super::chat_drones::start_run(&st, &drone, &message.conversation, &message.id).await;
            }
            Ok(message)
        }
    });
    let h = handle.clone();
    engine.register_typed(COMMAND_CHAT_MARKREAD, move |cmd: CommandChatMarkReadData, ctx| {
        let h = h.clone();
        async move { h.mark_read(&person(&ctx)?, cmd).map_err(shown) }
    });
    let h = handle.clone();
    engine.register_typed(COMMAND_CHAT_EDIT, move |cmd: CommandChatEditData, ctx| {
        let h = h.clone();
        async move { h.edit(&person(&ctx)?, cmd).map_err(shown) }
    });
    let h = handle.clone();
    engine.register_typed(COMMAND_CHAT_DELETE, move |cmd: CommandChatDeleteData, ctx| {
        let h = h.clone();
        async move { h.delete(&person(&ctx)?, cmd).map_err(shown) }
    });
    let h = handle.clone();
    engine.register_typed(COMMAND_CHAT_REACT, move |cmd: CommandChatReactData, ctx| {
        let h = h.clone();
        async move { h.react(&person(&ctx)?, cmd).map_err(shown) }
    });
    let h = handle.clone();
    engine.register_typed(COMMAND_CHAT_MUTE, move |cmd: CommandChatMuteData, ctx| {
        let h = h.clone();
        async move { h.mute(&person(&ctx)?, cmd).map_err(shown) }
    });
    let h = handle.clone();
    let st = state.clone();
    engine.register_typed(COMMAND_CHAT_ADDMEMBER, move |mut cmd: CommandChatAddMemberData, ctx| {
        let (h, st) = (h.clone(), st.clone());
        async move {
            let me = person(&ctx)?;
            // A drone must exist, and is known by its own name.
            cmd.member = super::chat_drones::checked_member(&st, cmd.member)?;
            h.add_member(&me, cmd).map_err(shown)
        }
    });
    let h = handle;
    engine.register_typed(COMMAND_CHAT_REMOVEMEMBER, move |cmd: CommandChatRemoveMemberData, ctx| {
        let h = h.clone();
        async move { h.remove_member(&person(&ctx)?, cmd).map_err(shown) }
    });
}
