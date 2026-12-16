// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The person's answer to an agent that needs them (docs/specs/SPEC_SENSITIVE_JEKT_TURN_GATE_2026_11_26.md §5): allow one call that
//! was refused, don't allow it, or clear the mark. It is accepted only from the proven AgentMux window (`operator_only`), and it is not
//! in `action_access`'s open or own-pane lists, so the dispatch guard refuses an agent's token and the instance key before it gets here.
//! The panel's buttons are drawn where an agent's UI tool can neither read nor press them.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::backend::rpc::engine::WshRpcEngine;
use crate::backend::turn_gate_panel::{self, Answer};

/// The person's answer to an agent's panel.
pub const COMMAND_TURN_GATE_ANSWER: &str = "turn.gate.answer";

/// Data for `turn.gate.answer`: the agent's pane, the answer, and for allow and deny the call (its `id` in `turn:gate`).
#[derive(Debug, Clone, Serialize, Deserialize, Default, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandTurnGateAnswerData {
    pub block_id: String,
    #[ts(type = r#""allow" | "deny" | "clear""#)]
    pub answer: String,
    #[serde(default)]
    pub call_id: String,
}

/// How the answer came out: `too_late` when there was nothing left to answer.
#[derive(Debug, Clone, Serialize, Deserialize, Default, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct TurnGateAnswerResult {
    #[ts(type = r#""answered" | "too_late""#)]
    pub outcome: String,
}

/// `turn.gate.answer`, accepted only from the proven AgentMux window (`operator_only`), never from an agent: the answer is the person's.
pub fn register(engine: &Arc<WshRpcEngine>) {
    engine.register_typed(COMMAND_TURN_GATE_ANSWER, move |cmd: CommandTurnGateAnswerData, ctx| async move {
        ctx.operator_only("only the person answers an agent that needs them")?;
        let answer = Answer::parse(&cmd.answer).ok_or_else(|| "the answer is allow, deny or clear".to_string())?;
        Ok(TurnGateAnswerResult { outcome: turn_gate_panel::answer(&cmd.block_id, answer, &cmd.call_id, agentmux_common::time::now_ms_u64()).to_string() })
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::rpc::action_access;

    #[test]
    fn the_answer_is_the_windows_alone_and_an_agent_is_never_let_through() {
        assert!(!action_access::is_open_for(COMMAND_TURN_GATE_ANSWER, &serde_json::Value::Null), "not open to an agent's token or the instance key");
        assert!(!action_access::is_own_pane(COMMAND_TURN_GATE_ANSWER), "not even for an agent's own pane");
    }
}
