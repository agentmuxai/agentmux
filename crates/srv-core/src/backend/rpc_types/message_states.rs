// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `agentmessagestates`: what became of messages a pane sent (`blockcontroller::message_states`).

use serde::{Deserialize, Serialize};

/// Data for AgentMessageStatesCommand: messages of one pane, by the `message_id` each was sent with (`agentinput`).
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandAgentMessageStatesData {
    pub blockid: String,
    pub message_ids: Vec<String>,
}

/// Where a message a pane sent is now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(tag = "kind", rename_all = "lowercase")]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub enum MessageState {
    /// In srv's queue behind the agent's running process, with `ahead` messages in front of it.
    Waiting {
        #[ts(type = "number")]
        ahead: usize,
    },
    /// Taken from the queue; the agent has not been given it yet.
    Starting,
    /// The agent has it.
    Accepted,
    /// srv took it from its queue and put it back in a message box or the agent's draft. The agent has not got it.
    Returned,
    /// As `Returned`, for a pane its agent has left: it went to the pane the agent is in now, and not back to this one.
    Moved,
    /// This srv knows nothing of it. It may have restarted since, so the message may or may not have gone.
    Unknown,
}

/// What AgentMessageStatesCommand answers: one state for each id that was asked about, in that order.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct AgentMessageStatesResult {
    pub states: Vec<MessageState>,
}
