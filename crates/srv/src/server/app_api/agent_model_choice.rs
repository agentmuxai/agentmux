// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `agent.modelChoice`: the person's answer to a first prompt held because the model the pane asked for is local and the
//! harness would run a hosted model instead (#49491). "Use hosted" sends the held prompt on the hosted model for this
//! run; "Stop" leaves it unsent and stops the agent, so no later message reaches the hosted model either. Both clear the
//! pane's choice.
//!
//! Only the window may call it: sending the person's prompt to a hosted model is their decision, not an agent's.

use std::sync::Arc;

use crate::backend::blockcontroller::acp::AcpController;
use crate::backend::rpc::engine::WshRpcEngine;
use crate::backend::rpc_types::{CommandAgentModelChoiceData, CommandAgentModelChoiceResult, ModelChoice, COMMAND_AGENT_MODEL_CHOICE};
use crate::server::AppState;

/// Answer a held choice on the pane's agent. Answers whether the prompt was sent.
pub(crate) fn answer(block_id: &str, choice: ModelChoice) -> Result<CommandAgentModelChoiceResult, String> {
    let controller = crate::backend::blockcontroller::get_controller(block_id).ok_or_else(|| "no agent runs in this pane".to_string())?;
    let acp = controller
        .as_any()
        .downcast_ref::<AcpController>()
        .ok_or_else(|| "this agent's harness has no local→hosted model choice".to_string())?;
    let sent = acp.resolve_model_choice(choice == ModelChoice::AcceptHosted)?;
    Ok(CommandAgentModelChoiceResult { sent })
}

pub fn register(engine: &Arc<WshRpcEngine>, _state: &AppState) {
    engine.register_typed(COMMAND_AGENT_MODEL_CHOICE, move |cmd: CommandAgentModelChoiceData, ctx| async move {
        ctx.operator_only("only a person chooses whether their prompt goes to a hosted model")?;
        answer(&cmd.block_id, cmd.choice)
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_for_a_pane_with_no_agent_is_refused() {
        assert_eq!(answer("no-such-block", ModelChoice::AcceptHosted).unwrap_err(), "no agent runs in this pane");
    }

    #[tokio::test]
    async fn an_answer_reaches_the_panes_controller_and_is_refused_when_no_choice_waits() {
        let block = uuid::Uuid::new_v4().to_string();
        let controller = Arc::new(AcpController::new("tab".into(), block.clone(), None, None, None, None));
        crate::backend::blockcontroller::register_controller(&block, controller);
        let why = answer(&block, ModelChoice::Stop).unwrap_err();
        assert!(why.contains("no model choice is waiting"), "{why}");
    }
}
