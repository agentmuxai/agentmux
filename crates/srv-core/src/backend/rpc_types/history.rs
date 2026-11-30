// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Wire types for the history total in the status bar and its panel
//! (`history.usage`, `backend::history_usage`).

use serde::{Deserialize, Serialize};

/// `history.usage`'s request.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct HistoryUsageReq {
    /// Measure again now, instead of answering from the last measurement.
    #[serde(default)]
    pub refresh: bool,
}

/// One place agent history is kept.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct HistoryUsageStore {
    /// `pane-history` (the only store in the total), or one listed outside it:
    /// `provider-files`, `channel-copies`, `archives` or `audit`.
    pub key: String,
    pub label: String,
    #[ts(type = "number")]
    pub bytes: u64,
    #[ts(type = "number")]
    pub files: u64,
}

/// One part of the total: what kind of conversation the bytes are.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct HistoryUsageKind {
    /// `messages`, `jekts`, `thinking`, `tool_calls`, `tool_results` or `other`.
    pub key: String,
    /// About this many stored bytes: the kind's share of the history, applied to the stored
    /// total (kinds compress differently, so it is proportional, not exact). The kinds add up to
    /// `total_bytes`.
    #[ts(type = "number")]
    pub bytes: u64,
}

/// Something a person can act on, shown beside the total. One at a time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct HistoryUsageProblem {
    /// `compression_waiting` (a running build cannot read compressed history yet; `detail` names
    /// it), `store_unreadable` (the store's size could not be read) or `breakdown_unreadable`.
    pub key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub detail: Option<String>,
}

/// An agent and the size of its pane history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct HistoryUsageAgent {
    pub definition_id: String,
    pub name: String,
    #[ts(type = "number")]
    pub bytes: u64,
}

/// How compressed the shared pane-history store is (`transcript::framer`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct HistoryCompression {
    /// `agent:transcriptframes` is on (the default; `false` turns it off).
    pub enabled: bool,
    /// Compressed frames in the store.
    #[ts(type = "number")]
    pub frames: u64,
    /// The transcript bytes those frames hold.
    #[ts(type = "number")]
    pub logical_bytes: u64,
    /// What the frames take on disk.
    #[ts(type = "number")]
    pub stored_bytes: u64,
    /// Why compression waits, when it does: a running build that can't read it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub waiting: Option<String>,
    /// Space inside the store's file that holds nothing (SQLite's free pages),
    /// which a reclaim gives back to the disk.
    #[serde(default)]
    #[ts(type = "number")]
    pub free_bytes: u64,
    /// The store's file size, without its WAL.
    #[serde(default)]
    #[ts(type = "number")]
    pub file_bytes: u64,
    /// The store gives freed pages back by itself (`auto_vacuum=INCREMENTAL`,
    /// after a reclaim).
    #[serde(default)]
    pub incremental: bool,
    /// Compression has caught up (off, or its last pass framed little), so a
    /// reclaim now won't need doing again.
    #[serde(default)]
    pub steady: bool,
    #[serde(default)]
    pub reclaim: HistoryReclaim,
}

/// Giving the shared store's free space back (`history.reclaim`;
/// SPEC_HISTORY_STORE_RECLAIM_SPACE_2026_10_23).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct HistoryReclaim {
    /// Asked for: it runs at the next start of AgentMux.
    #[serde(default)]
    pub pending: bool,
    /// Why the last start didn't run it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub waiting_for: Option<String>,
    /// The last attempt's error, or why the request was dropped.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub last_error: Option<String>,
    /// When the last reclaim finished, in Unix milliseconds; 0 if never.
    #[serde(default)]
    #[ts(type = "number")]
    pub last_done_ms: u64,
    #[serde(default)]
    #[ts(type = "number")]
    pub last_before_bytes: u64,
    #[serde(default)]
    #[ts(type = "number")]
    pub last_after_bytes: u64,
}

/// `history.reclaim`'s request: `request` (at the next start) or `cancel`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct HistoryReclaimReq {
    pub action: String,
}

/// What `history.usage` answers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct HistoryUsage {
    /// The compacted conversation history only: the `pane-history` store's data in
    /// use. No other store's `bytes` is in it.
    #[ts(type = "number")]
    pub total_bytes: u64,
    pub stores: Vec<HistoryUsageStore>,
    /// What the total is made of, in the order the panel lists it. Empty when the store is not
    /// open or its size cannot be read.
    #[serde(default)]
    pub kinds: Vec<HistoryUsageKind>,
    /// The one thing a person could act on, if there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub problem: Option<HistoryUsageProblem>,
    /// The agents with the most pane history, largest first.
    pub agents: Vec<HistoryUsageAgent>,
    /// When this was measured, in Unix milliseconds.
    #[ts(type = "number")]
    pub computed_at_ms: u64,
    /// The shared pane-history store's compression; absent when that store isn't open.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub compression: Option<HistoryCompression>,
    /// Free space inside the shared pane-history store's file. Not in `total_bytes`
    /// or in any store's `bytes`: the store reuses it, and a reclaim gives it back.
    #[serde(default)]
    #[ts(type = "number")]
    pub reclaimable_bytes: u64,
}

/// `history.agents`'s request: the History pane lists every agent
/// with history (`backend::history_registry`).
#[derive(Debug, Clone, Default, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct HistoryAgentsReq {}

/// An agent and the history the global transcript store keeps for it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct HistoryAgent {
    pub definition_id: String,
    /// Empty when the agent was deleted.
    pub name: String,
    pub provider: String,
    /// The agent it was forked from, by definition id; empty when it isn't a fork.
    pub fork_of: String,
    pub fork_of_name: String,
    /// The agent no longer exists; its history is kept.
    pub deleted: bool,
    /// Its current conversation's transcript.
    #[ts(type = "number")]
    pub current_bytes: u64,
    /// Conversations archived by "New conversation".
    pub archives: u32,
    #[ts(type = "number")]
    pub archive_bytes: u64,
    /// When its history last changed, in Unix milliseconds.
    #[ts(type = "number")]
    pub last_active_ms: u64,
}

/// What `history.agents` answers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct HistoryAgents {
    /// Most recently active first.
    pub agents: Vec<HistoryAgent>,
}

/// `history.agent_sessions`'s request.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct HistoryAgentSessionsReq {
    pub definition_id: String,
}

/// A session in an agent's record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct HistorySession {
    pub session_id: String,
    /// The working directory it reported; empty when unknown.
    pub cwd: String,
    /// Receive times of its first and last lines, in Unix milliseconds; 0 = unknown.
    #[ts(type = "number")]
    pub first_ms: u64,
    #[ts(type = "number")]
    pub last_ms: u64,
    /// Transcript bytes it holds.
    #[ts(type = "number")]
    pub bytes: u64,
    /// All of it is in archived conversations.
    pub archived: bool,
    /// The zone holding its last lines, and the byte where they end: where
    /// the Agent History view's "Jump to" loads up to (`history.locate`).
    pub zone: String,
    #[ts(type = "number")]
    pub end_byte: u64,
}

/// What `history.agent_sessions` answers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct HistoryAgentSessions {
    /// Most recent first.
    pub sessions: Vec<HistorySession>,
    /// What couldn't be read, if anything.
    pub problems: Vec<String>,
}

/// `history.locate`'s request: the line the Agent History view loads up to,
/// for a time (`at_ms`) or a byte (`at_byte`, from a session's `end_byte`) in
/// the block's transcript, or in its agent's archived conversation `archive_zone`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct HistoryLocateReq {
    pub block_id: String,
    #[serde(default)]
    #[ts(optional)]
    pub archive_zone: Option<String>,
    #[serde(default)]
    #[ts(optional, type = "number")]
    pub at_ms: Option<u64>,
    #[serde(default)]
    #[ts(optional, type = "number")]
    pub at_byte: Option<u64>,
}

/// What `history.locate` answers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct HistoryLocation {
    /// Lines before the point: a reader showing up to it reads lines `[.., line)`.
    #[ts(type = "number")]
    pub line: u64,
    /// Lines in the transcript.
    #[ts(type = "number")]
    pub total: u64,
}
