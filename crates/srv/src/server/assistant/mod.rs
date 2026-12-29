// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Connected assistants: the person's AgentMux answering the tool calls an assistant (a vendor's cloud agent) makes
//! through the Cloud connector (SPEC_CONNECT_AN_ASSISTANT_REMOTE_MCP_2026_12_15.md).
//!
//! - [`entry`] is a connection as this computer knows it (from AgentMux Cloud's list), its scopes and its board.
//! - [`gate`] decides and does one call: the entry's scopes and board are checked here again whatever Cloud checked, and
//!   only the Kanban's read actions exist in this step.
//! - [`pull`] is the loop: it lists the connections, makes each one's board, pulls the waiting calls with the person's own
//!   sign-in, runs them through the gate and posts the answers.
//!
//! Nothing here listens on the network and nothing an assistant sends is trusted: a call's tool, action and arguments are
//! checked as if no one had checked them.

pub(crate) mod dream_ask;
pub(crate) mod dream_exchange;
pub(crate) mod dream_inflight;
pub(crate) mod dream_pass;
mod dreams;
pub(crate) mod entry;
mod gate;
mod leader;
mod mail;
mod manage;
mod memory_read;
mod outbound_scan;
mod public_mark;
mod pull;
mod released;
pub(crate) mod roster;
#[cfg(test)]
mod answer_tests;
pub(crate) use write::{answered, holds_task};
mod write;
#[cfg(test)]
mod tests;

pub(crate) use mail::reply_to_assistant;
pub(crate) use manage::{act, ask_scopes, list, register, set_leader, set_scopes, Who};
pub(crate) use pull::start;
pub(crate) use roster::discovery_rows;
