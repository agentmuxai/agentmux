// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! The seam between the store and the agent bridge (docs/specs/SPEC_CHAT_COLLABORATIVE_PANE_2026_12_07.md 4.3). Every
//! stored post calls [`on_posted`] once, from the one place posts are made (`server::chat_handlers::ChatHandle::post`, which
//! the agent route calls too). It does nothing in PR 1: the agent bridge (jekt delivery to the agents a message addresses,
//! the trust markers, mention and loop rules) fills it in, and may change its parameters.

use super::types::{ChatMessage, ChatPrincipal};

/// A message was stored by `author`: who the route proved, never a field of the request.
pub fn on_posted(_message: &ChatMessage, _author: &ChatPrincipal) {}
