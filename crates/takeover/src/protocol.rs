// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! One JSON object a line, over the guard's stdin and stdout.

use serde::{Deserialize, Serialize};

use crate::rules::EndReason;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum ToGuard {
    Start {
        /// The agent's name, for the indicator.
        agent: String,
        /// `dwExtraInfo` of the agent's own input.
        mark: u32,
        /// `dwExtraInfo` of the guard's self-check events; never told to the agent.
        probe: u32,
        minutes: u64,
        /// Processes whose exit ends the takeover.
        watch: Vec<u32>,
    },
    Ping,
    /// Prove the hooks still see input, before an agent's action.
    Check { seq: u64 },
    End { reason: EndReason },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum FromGuard {
    /// The overlays and hooks are up and the countdown is running.
    Started,
    /// Input is blocked: the agent may act.
    Active,
    Pong,
    Checked { seq: u64 },
    /// Esc was pressed: the agent must stop now.
    Ending { reason: EndReason },
    /// Input is given back. The only message when control never started.
    Ended { reason: EndReason },
}

/// `message` as one line (no newline).
pub fn line(message: &impl Serialize) -> String {
    serde_json::to_string(message).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_reads_back_from_its_line() {
        let start = ToGuard::Start { agent: "Nova".into(), mark: 7, probe: 8, minutes: 10, watch: vec![4] };
        assert_eq!(serde_json::from_str::<ToGuard>(&line(&start)).unwrap(), start);
        let ended = FromGuard::Ended { reason: EndReason::Esc };
        assert_eq!(line(&ended), r#"{"t":"ended","reason":"esc"}"#);
        assert!(!line(&start).contains('\n'));
    }
}
