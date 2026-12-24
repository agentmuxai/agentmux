// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! The types of Chat (docs/specs/SPEC_CHAT_COLLABORATIVE_PANE_2026_12_07.md): what the store keeps, what the RPC
//! commands take and answer, and the one event. Exported to `frontend/types/rpc/` for the pane.

use serde::{Deserialize, Serialize};

/// Who a principal is: a person, an agent, or a drone (a saved automation that posts its runs' status into the channels it
/// belongs to; its id is the drone's id).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(rename_all = "lowercase")]
pub enum ChatPrincipalKind {
    Person,
    Agent,
    Drone,
}

impl ChatPrincipalKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Person => "person",
            Self::Agent => "agent",
            Self::Drone => "drone",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "person" => Some(Self::Person),
            "agent" => Some(Self::Agent),
            "drone" => Some(Self::Drone),
            _ => None,
        }
    }
}

/// A member of conversations: a person or an agent. `id` is the person's id (the local person is `local`), or the
/// agent's id (its route name, lower case).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct ChatPrincipal {
    pub kind: ChatPrincipalKind,
    pub id: String,
    /// The name shown; the store keeps the last one it saw.
    #[serde(default)]
    pub name: String,
}

impl ChatPrincipal {
    /// `person:local`, `agent:jory`: how a principal is named in a list of members, mentions and reactions.
    pub fn key(&self) -> String {
        format!("{}:{}", self.kind.as_str(), self.id)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(rename_all = "lowercase")]
pub enum ChatConversationKind {
    /// Named, with an owner; members join by invitation.
    Channel,
    /// Exactly two principals.
    Dm,
    /// Three or more principals.
    Group,
    /// Made by AgentMux itself (a repository's channel, the System feed): members are not listed.
    System,
}

impl ChatConversationKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Channel => "channel",
            Self::Dm => "dm",
            Self::Group => "group",
            Self::System => "system",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "channel" => Some(Self::Channel),
            "dm" => Some(Self::Dm),
            "group" => Some(Self::Group),
            "system" => Some(Self::System),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(rename_all = "lowercase")]
pub enum ChatRole {
    Owner,
    Member,
}

/// Where a message is: the jekt delivery words. A message on this computer is `delivered` the moment it is stored; the
/// other three are for conversations whose home is elsewhere (the tiers, PR 10).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(rename_all = "lowercase")]
pub enum ChatMessageState {
    Sending,
    Delivered,
    Held,
    Failed,
}

impl ChatMessageState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Sending => "sending",
            Self::Delivered => "delivered",
            Self::Held => "held",
            Self::Failed => "failed",
        }
    }
    pub fn parse(s: &str) -> Self {
        match s {
            "sending" => Self::Sending,
            "held" => Self::Held,
            "failed" => Self::Failed,
            _ => Self::Delivered,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct ChatMember {
    pub principal: ChatPrincipal,
    pub role: ChatRole,
    /// When the member joined, ms since the epoch. A member sees history from this time on.
    #[ts(type = "number")]
    pub joined: i64,
}

/// One reaction on a message: the emoji and who put it there (principal keys, `person:local`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct ChatReaction {
    pub emoji: String,
    pub by: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(rename_all = "lowercase")]
pub enum ChatAttachmentKind {
    Image,
    File,
}

/// A file or image on a message: the hash of a file in the attachment store (as the files of a jekt are named), kept by
/// reference. The store checks the shape of the hash and cleans the name; that the file exists, its type and size (`mime`
/// and `size` are empty until the attachment code fills them) and the rules for showing it are the attachment code's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct ChatAttachment {
    pub hash: String,
    pub name: String,
    #[serde(default)]
    pub mime: String,
    #[serde(default)]
    #[ts(type = "number")]
    pub size: i64,
    pub kind: ChatAttachmentKind,
}

/// An attachment as a post names it: the hash and the name; the rest is read from the attachment store.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct ChatAttachmentRef {
    pub hash: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct ChatMessage {
    /// A ULID: time ordered, and the key a post is idempotent under.
    pub id: String,
    pub conversation: String,
    pub author: ChatPrincipal,
    /// Empty for a deleted message.
    pub body: String,
    /// The id of the message this one answers.
    #[serde(default)]
    pub reply_to: Option<String>,
    #[ts(type = "number")]
    pub created: i64,
    #[serde(default)]
    #[ts(type = "number | null")]
    pub edited: Option<i64>,
    /// A tombstone: the body and attachments are gone.
    #[serde(default)]
    pub deleted: bool,
    pub state: ChatMessageState,
    #[serde(default)]
    pub reactions: Vec<ChatReaction>,
    #[serde(default)]
    pub attachments: Vec<ChatAttachment>,
    /// The principals (keys) this message mentions.
    #[serde(default)]
    pub mentions: Vec<String>,
    /// What brought it in when it was not typed in the pane: `chat` for a message that came through jekt, a drone's id
    /// for a drone's post. None for a person's or agent's own.
    #[serde(default)]
    pub via: Option<String>,
    /// The reader has blocked the author: the pane folds the message. Set per reader when it is read, never stored; the
    /// author is not told, and the message stays in the conversation for everyone else.
    #[serde(default)]
    pub collapsed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct ChatConversation {
    pub id: String,
    pub kind: ChatConversationKind,
    /// Empty for a direct message or an unnamed group: the pane names it by its members.
    pub name: String,
    pub topic: String,
    /// Messages after the last one this person read, not their own, not deleted.
    #[ts(type = "number")]
    pub unread: i64,
    /// Those of them that mention this person.
    #[ts(type = "number")]
    pub mentions: i64,
    pub muted: bool,
    /// When the newest message was made; the conversation's creation when it has none.
    #[ts(type = "number")]
    pub last_message_at: i64,
    /// 0: keep. A repository's channel keeps 7 days.
    #[ts(type = "number")]
    pub retention_days: i64,
    /// What a system conversation stands for (`repo:owner/name`, `feed:system`).
    #[serde(default)]
    pub system_ref: Option<String>,
    pub members: Vec<ChatMember>,
}

// ---- RPC data ----

/// `chat.list`: the conversations of the local person, newest activity first.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandChatListData {}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct ChatListResult {
    /// Who the signed-in person is here: the principal every call is made as, and whose counts the list carries.
    pub me: ChatPrincipal,
    pub conversations: Vec<ChatConversation>,
}

/// `chat.people`: the people of other machines this machine is paired with, for the member picker.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandChatPeopleData {}

/// A person of another machine who can be put in a conversation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct ChatPerson {
    /// The principal to add (`person:acct_…`), with the name the pairing gave.
    pub principal: ChatPrincipal,
    /// Whether the machine is on the network now, so what is said is delivered at once.
    pub reachable: bool,
    /// Whether what is said can be sealed to that person's machine: only a pairing made with a code can. When it cannot, adding them is refused.
    pub can_chat: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct ChatPeopleResult {
    pub people: Vec<ChatPerson>,
}

/// `chat.create`: a channel (named), a direct message (one other member) or a group (two or more others). The caller is
/// always a member, and the owner of a channel.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandChatCreateData {
    pub kind: ChatConversationKind,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub topic: Option<String>,
    /// The others (not the caller).
    #[serde(default)]
    pub members: Vec<ChatPrincipal>,
}

/// `chat.read`: a page of messages, oldest first. With neither cursor, the newest `limit`; `before` is the page of
/// older messages ending just before that message id; `after` the page of those that arrived after it, in the order they arrived.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandChatReadData {
    pub conversation: String,
    #[serde(default)]
    pub before: Option<String>,
    #[serde(default)]
    pub after: Option<String>,
    /// Default 50, at most 200.
    #[serde(default)]
    #[ts(type = "number | null")]
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct ChatReadResult {
    pub messages: Vec<ChatMessage>,
    /// There are messages older than the first of these (from the member's join time on).
    pub has_older: bool,
    /// There are newer than the last.
    pub has_newer: bool,
}

/// `chat.post`: a message from the caller. `client_id` makes the post idempotent: the same id from the same author in
/// the same conversation answers the message already stored, so a retry never doubles it.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandChatPostData {
    pub conversation: String,
    pub body: String,
    #[serde(default)]
    pub reply_to: Option<String>,
    #[serde(default)]
    pub client_id: Option<String>,
    /// Principal keys the body mentions (`agent:jory`, `person:local`); the composer's completion fills it.
    #[serde(default)]
    pub mentions: Vec<String>,
    #[serde(default)]
    pub attachments: Vec<ChatAttachmentRef>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandChatMarkReadData {
    pub conversation: String,
    /// Everything up to and including this message is read.
    pub up_to: String,
}

/// The counts after a change of what is read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct ChatUnread {
    pub conversation: String,
    #[ts(type = "number")]
    pub unread: i64,
    #[ts(type = "number")]
    pub mentions: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandChatEditData {
    pub message_id: String,
    pub body: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandChatDeleteData {
    pub message_id: String,
}

/// `chat.react`: put the caller's reaction on a message (`on`), or take it off.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandChatReactData {
    pub message_id: String,
    pub emoji: String,
    pub on: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandChatMuteData {
    pub conversation: String,
    pub muted: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandChatAddMemberData {
    pub conversation: String,
    pub member: ChatPrincipal,
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandChatRemoveMemberData {
    pub conversation: String,
    /// A principal key (`agent:jory`). The caller's own key leaves the conversation.
    pub principal: String,
}

/// `chat.block` and `chat.unblock`: the signed-in person stops (or resumes) seeing a principal's messages folded in.
/// Only a person has a block list, and a block is the blocker's own: nobody else is told, and membership does not change.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandChatBlockData {
    /// A principal key (`person:ana`, `agent:jory`).
    pub principal: String,
}

/// `chat.blocks`: who the signed-in person has blocked.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandChatBlocksData {}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct ChatBlocksResult {
    pub blocked: Vec<ChatPrincipal>,
}

/// `chat.message`: one message, by id, for a member of its conversation.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandChatMessageData {
    pub message_id: String,
}

/// `chat.search`: the messages of one conversation that hold every word of `query`, newest first, from the caller's join
/// time on (as `chat.read`). `before` is the page after the one that ended with that message id.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandChatSearchData {
    pub conversation: String,
    pub query: String,
    #[serde(default)]
    pub before: Option<String>,
    /// Default 20, at most 50.
    #[serde(default)]
    #[ts(type = "number | null")]
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct ChatSearchResult {
    pub messages: Vec<ChatMessage>,
    /// There are more matches older than the last of these.
    pub has_more: bool,
}

/// The one event (`chat:changed`): something changed in a conversation. The pane never polls.
///
/// It carries no text, author or attachment: a broker event reaches every subscriber, and who may read a message is the
/// store's rule (a member of its conversation, through the window's own `chat.read` and `chat.message`). The pane reads
/// the message it names.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct ChatChangedEvent {
    pub conversation: String,
    /// The message that was posted, edited, deleted or reacted to: read it with `chat.message`.
    #[serde(default)]
    pub message_id: Option<String>,
    /// The conversation itself changed (created, renamed, members, mute, removed): list it again.
    #[serde(default)]
    pub conversation_changed: bool,
    /// The local person's counts in this conversation now.
    #[ts(type = "number")]
    pub unread: i64,
    #[ts(type = "number")]
    pub mentions: i64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_changed_event_names_a_message_and_carries_none_of_its_content() {
        let event = ChatChangedEvent { conversation: "c1".into(), message_id: Some("m1".into()), conversation_changed: false, unread: 2, mentions: 1 };
        let json = serde_json::to_value(&event).unwrap();
        let mut keys: Vec<_> = json.as_object().unwrap().keys().cloned().collect();
        keys.sort();
        assert_eq!(keys, vec!["conversation", "conversation_changed", "mentions", "message_id", "unread"]);
    }
}
