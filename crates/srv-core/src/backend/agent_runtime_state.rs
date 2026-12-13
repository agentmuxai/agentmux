// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! One agent's runtime state as a viewer sees it (`server/agent_runtime.rs` builds the rows),
//! kept below the server so `mps_events` can name the `agentruntime:changed:` payload.

use serde::{Deserialize, Serialize};

use super::rpc_types::HandoverSummary;
use super::runtime_adapter::RuntimeKind;
use super::storage::store::Store;

/// The state of one agent as a viewer sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(rename_all = "snake_case")]
pub enum AgentRuntimeState {
    /// No process: never started, ended, or its pane closed.
    Stopped,
    /// A process is coming up and has not reported a state yet.
    Starting,
    Idle,
    Working,
    /// A question waits for the user in a running turn, or the agent is between turns and a Browser request
    /// of its is still open (`detail` is `browser_request`).
    WaitingOnUser,
    /// Out of quota; `resets_at` when the provider said when it lifts.
    Limited,
    SignedOut,
    /// Its process ended with an error.
    Error,
}

/// Whether the agent should be running (spec rule 5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(rename_all = "snake_case")]
pub enum AgentDesiredState {
    Running,
    Stopped,
}

/// One agent's runtime state, with what a row needs to show it before it has a pane. The payload of
/// `agentruntime:changed:<agent id>` and a row of `agentruntime.list`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct AgentRuntime {
    /// The agent's UID, the id of `agentidentities:changed:<agent id>`.
    pub agent_id: String,
    pub state: AgentRuntimeState,
    /// Why, for a state that has a reason: `usage_limit`, `needs_login`, `starts_on_first_message` or
    /// `browser_request`; for `error`, the class of its last failure (`rate_limited`, `network`...).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub detail: Option<String>,
    /// When a limit lifts (unix ms), when it is known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "number")]
    pub resets_at: Option<u64>,
    /// The block the agent runs in, shown in a pane or parked; absent for an agent that has never had one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub block_id: Option<String>,
    /// The pane where the person answers, when that is not the agent's own: the Browser pane its open
    /// request waits in (`detail` is `browser_request`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub waiting_in: Option<String>,
    pub desired: AgentDesiredState,
    pub name: String,
    pub provider: String,
    pub icon: String,
    /// The colour its pane shows, once it has had one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub color: Option<String>,
    /// Why a start would be refused now, for an agent that is stopped and wanted running (a message waits
    /// for it, or its block says running): a limit it is over, as `agent_lifecycle::start_blocked` words it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub blocked: Option<String>,
    /// Where it runs: from its pane's `agentMode` when it has a block, else from its definition's
    /// `agent_type`, so a stopped agent says it too. Anything unknown is `host`.
    #[serde(default)]
    pub runtime: RuntimeKind,
    /// Messages AgentMux holds for this agent (jekt held and not yet read): what the pane's one
    /// "agent can't run" panel counts beside its own held messages, so a leader sees a no-pane worker's
    /// waiting messages before it has a pane. Counts only, never a body or a sender; absent when none
    /// are held (`SPEC_AGENT_UNAVAILABLE_PANEL_2026_12_12.md` §10).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "number")]
    pub held_for_you: Option<u32>,
    /// The model it runs, as its harness names it, when anything says (live facts spec §4.1).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub model_id: Option<String>,
    /// The short form of `model_id` (`Sonnet 5.5`), or the route's own label.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub model_label: Option<String>,
    /// Where the model is known from: `effective` (the CLI reported it), `observed`, `route`,
    /// `requested` or `unknown`. A `requested` or `unknown` one is shown muted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub model_source: Option<String>,
    /// The effort level it runs at, when it is known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub effort: Option<String>,
    /// The short name of the model it switches to at the end of the turn, when a model change waits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub pending_switch: Option<String>,
    /// The short name of the model its definition asks for, when that is not the one it runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub definition_model_label: Option<String>,
    /// When it went quiet (unix ms), while it owes work and has done nothing for the quiet time: the Swarm shows
    /// "quiet 22 min" from it (SPEC_LEADER_TOLD_WHEN_AN_AGENT_GOES_QUIET_2026_11_21.md §6). From the last quiet sweep.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "number")]
    pub quiet_since_ms: Option<u64>,
    /// Where the agent went, when it was handed over or moved to another computer: its pane in the window shows that
    /// it moved, with the way back. Absent for an agent that is here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub handover: Option<HandoverSummary>,
}

/// Where the agent went, when it carries a hand-over mark. A mark that cannot be read is no mark here: the row still lists, and the
/// launch gate is what keeps the agent stopped.
pub fn handover_summary(mstore: &Store, definition_id: &str) -> Option<HandoverSummary> {
    let mark = mstore.agent_handover_get(definition_id).ok().flatten()?;
    Some(HandoverSummary { state: mark.state, to: mark.to, at_ms: mark.at_ms })
}
