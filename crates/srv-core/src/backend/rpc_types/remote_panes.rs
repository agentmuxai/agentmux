// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Wire types for remote panes on the viewing computer (`remotepane.*`, `backend::remote_panes`;
//! docs/specs/SPEC_REMOTE_PANES_WATCH_AND_DRIVE_AN_AGENT_ON_ANOTHER_COMPUTER_2026_11_20.md, phase 2).

use serde::{Deserialize, Serialize};

/// A computer this one paired with to watch its agents.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct RemoteComputerInfo {
    pub id: String,
    pub hostname: String,
    /// `address:port`.
    pub address: String,
    #[ts(type = "number")]
    pub paired_ms: i64,
}

/// `remotepane.computers`, and the answer to `remotepane.forget`.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct RemoteComputersResult {
    pub computers: Vec<RemoteComputerInfo>,
}

/// `remotepane.pair`: the other computer's pairing link.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct RemotePanePairReq {
    pub link: String,
}

/// `remotepane.forget`: a `RemoteComputerInfo::id`.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct RemotePaneForgetReq {
    pub id: String,
}

/// `remotepane.ask`: ask a computer of mine, by its install id, to offer its agents to this one again.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct RemotePaneAskReq {
    pub install_id: String,
}

/// How `remotepane.ask` came out.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct RemotePaneAskResult {
    /// `connected`, `not_ticked`, `too_old`, `blocked` or `unreached`.
    pub outcome: String,
    /// The pairing to open with, when `connected`; else empty.
    pub computer: String,
    /// The port that computer offered, when `unreached` and known; else 0.
    pub port: u16,
}

/// `remotepane.open`: the pane `block_id` shows `agent` of the paired computer `computer`.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct RemotePaneOpenReq {
    pub block_id: String,
    pub computer: String,
    pub agent: String,
}

/// Lines of the host's transcript, by their line number there.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct RemotePaneLines {
    pub gen: String,
    /// The line number of the first of `lines`.
    #[ts(type = "number")]
    pub from_line: u64,
    pub lines: Vec<String>,
    /// The line number after the newest line held.
    #[ts(type = "number")]
    pub next_line: u64,
    /// The line number of the oldest line held: older ones are read again from the host (`remotepane.older`).
    #[ts(type = "number")]
    pub held_from: u64,
}

/// How a remote pane's feed stands.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct RemotePaneConnection {
    /// `connecting`, `live`, `reconnecting` or `ended`.
    pub state: String,
    /// Why it is reconnecting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub why: Option<String>,
    /// Why it ended (`unpaired`, `forgotten`, `computers_off`, `hidden`, `outdated`, …), and what to tell the person.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub message: Option<String>,
}

/// `remotepane.open`: the event name the pane's changes come under, the lines held now (the newest, at most
/// `RemotePaneOpenReq`'s page), and what the feed last said about the agent.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct RemotePaneOpenResult {
    /// `remotepane:<computer>:<agent>`: a `RemotePaneChange` per change.
    pub event: String,
    pub lines: RemotePaneLines,
    pub provider: String,
    #[ts(type = "Record<string, unknown> | null")]
    pub identity: serde_json::Value,
    #[ts(type = "Record<string, unknown> | null")]
    pub status: serde_json::Value,
    #[ts(type = "Record<string, unknown> | null")]
    pub pending: serde_json::Value,
    pub connection: RemotePaneConnection,
    /// Whether the host lets this computer send (drive): `allowed` or `off`, empty until the host has answered. The
    /// host decides each send again, so this only says what to offer.
    #[serde(default)]
    pub send: String,
}

/// `remotepane.range`: up to `limit` held lines from line `offset` on.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct RemotePaneRangeReq {
    pub computer: String,
    pub agent: String,
    #[ts(type = "number")]
    pub offset: u64,
    pub limit: u32,
}

/// `remotepane.older`: read the page before the oldest line held from the host, into what is held.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct RemotePaneOlderReq {
    pub computer: String,
    pub agent: String,
}

/// `remotepane.send`: the person at this window's message to the remote agent, sent as them and signed with this
/// computer's key. The host decides whether this computer may drive; `message_id` makes a retry arrive once.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct RemotePaneSendReq {
    pub computer: String,
    pub agent: String,
    pub message: String,
    pub message_id: String,
}

/// What the host said of a message it took: `delivered` or `queued` (or `accepted` from a host that says neither).
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct RemotePaneSendResult {
    pub status: String,
}

/// `remotepane.close`: the pane `block_id` no longer shows its remote agent.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct RemotePaneCloseReq {
    pub block_id: String,
}

/// One change of a remote pane (`remotepane:<computer>:<agent>`). `kind` says which fields are set:
/// `snapshot` (`from_line`, `next_line`: the held lines were replaced), `append` (`line`, `count`), `older`
/// (`from_line`: older lines were read back), `reset` (`reason`), `status` and `pending` (`data`), `connection`, `send` (`send`: what the host's hello said of this computer sending).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct RemotePaneChange {
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "number")]
    pub from_line: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "number")]
    pub next_line: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "number")]
    pub line: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub count: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "Record<string, unknown>")]
    pub data: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub connection: Option<RemotePaneConnection>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub send: Option<String>,
}
