// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! Chat: conversations and messages kept by this AgentMux, for people and agents
//! (docs/specs/SPEC_CHAT_COLLABORATIVE_PANE_2026_12_07.md). This module is the model and its rules; the tables are
//! `backend/storage/chat.rs`, the RPC handlers `crates/srv/src/server/chat_handlers.rs`.
//!
//! What this keeps is words people and agents wrote to each other. Nothing here delivers anything to an agent: whatever
//! wakes an agent goes through jekt (spec 4.3), added by the agent bridge.

pub mod attachments;
pub mod bridge;
pub mod cloud;
pub mod presence;
pub mod rules;
pub mod types;
pub mod wire;

pub use attachments::resolve as resolve_attachments;
pub use presence::{
    presence_of_agent, ChatPresenceEntry, ChatPresenceEvent, ChatPresenceResult, ChatPresenceState, ChatTypingEntry, CommandChatPresenceData,
    CommandChatSetPresenceData, CommandChatTypingData, PresenceTracker,
};
pub use rules::{clean_body, local_person, new_message_id, valid_hash, valid_principal_id, ChatError, MAX_ATTACHMENTS, MAX_BODY_BYTES, MAX_MEMBERS};
pub use types::*;
