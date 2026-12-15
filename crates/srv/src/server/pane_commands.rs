// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The window's own calls on agent panes: `agent.pane.unregister`, `agent.takeover` and `agent.move-here`, and on a move to
//! another computer: `agent.move-to-computer`, `agent.bring-back` and `agent.move-status` (the person's own path).
//! Over HTTP an agent can do both for its own panes with its token (`pane_binding`); the
//! window has no token, so it asks over its socket, and srv answers only a connection the
//! host has proven is the AgentMux window.

use std::sync::Arc;

use axum::body::to_bytes;
use axum::response::Response;
use serde_json::Value;

use crate::backend::rpc::engine::WshRpcEngine;
use crate::backend::rpc_types::{
    AgentMoveAnswer, AgentPaneUnregisterResult, AgentTakeoverResult, CommandAgentBringBackData, CommandAgentMoveHereData,
    CommandAgentMoveStatusData, CommandAgentMoveToComputerData, CommandAgentPaneUnregisterData, CommandAgentRetireData, CommandAgentTakeoverData,
    COMMAND_AGENT_BRING_BACK, COMMAND_AGENT_MOVE_HERE, COMMAND_AGENT_MOVE_STATUS, COMMAND_AGENT_MOVE_TO_COMPUTER, COMMAND_AGENT_RETIRE,
    COMMAND_AGENT_PANE_UNREGISTER, COMMAND_AGENT_TAKEOVER,
};

use super::agent_move_here::move_here;
use super::app_api::{agent_handover, agent_move, agent_retire};
use super::agent_takeover::{take_over, TakeoverRequest};
use super::reactive::{unregister_pane, UnregisterRequest};
use super::AppState;

/// What an HTTP handler answered, as the RPC's result: its body when it succeeded, its `error` when it did not.
async fn answer(response: Response) -> Result<Value, String> {
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.map_err(|e| e.to_string())?;
    let body: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    if status.is_success() {
        Ok(body)
    } else {
        Err(body["error"].as_str().map(str::to_string).unwrap_or_else(|| format!("HTTP {status}")))
    }
}

pub fn register(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let unregister_state = state.clone();
    engine.register_typed(COMMAND_AGENT_PANE_UNREGISTER, move |cmd: CommandAgentPaneUnregisterData, ctx| {
        let state = unregister_state.clone();
        async move {
            ctx.operator_only("only the operator's window unregisters a pane")?;
            let request = UnregisterRequest { agent_id: cmd.agent_id, block_id: cmd.block_id };
            let body = answer(unregister_pane(&state, request).await).await?;
            Ok(AgentPaneUnregisterResult { success: body["success"].as_bool().unwrap_or(false) })
        }
    });
    let takeover_state = state.clone();
    engine.register_typed(COMMAND_AGENT_TAKEOVER, move |cmd: CommandAgentTakeoverData, ctx| {
        let state = takeover_state.clone();
        async move {
            ctx.operator_only("only the operator's window takes an agent over")?;
            let body = answer(take_over(&state, None, TakeoverRequest { block_id: cmd.block_id }).await).await?;
            Ok(AgentTakeoverResult {
                released: body["released"].as_bool().unwrap_or(false),
                from_channel: body["from_channel"].as_str().map(str::to_string),
            })
        }
    });
    let move_state = state.clone();
    engine.register_typed(COMMAND_AGENT_MOVE_HERE, move |cmd: CommandAgentMoveHereData, ctx| {
        let state = move_state.clone();
        async move {
            ctx.operator_only("only the operator's window moves an agent between panes")?;
            move_here(&state, &cmd.block_id).await
        }
    });
    // A person's own move, through the same handlers an agent's request reaches, with no agent token: the handler acts through the
    // named agent's leader and refuses a request that names none.
    let to_state = state.clone();
    engine.register_typed(COMMAND_AGENT_MOVE_TO_COMPUTER, move |cmd: CommandAgentMoveToComputerData, ctx| {
        let state = to_state.clone();
        async move {
            ctx.operator_only("only the operator's window moves an agent to another computer")?;
            let req = serde_json::json!({ "agent": cmd.agent, "host": cmd.host, "dry_run": cmd.dry_run.unwrap_or(false), "resume": cmd.resume.unwrap_or(false) });
            let req = serde_json::from_value(req).map_err(|e| e.to_string())?;
            Ok(AgentMoveAnswer { answer: answer(agent_move::handle_agent_move(axum::extract::State(state), None, axum::Json(req)).await).await? })
        }
    });
    let back_state = state.clone();
    engine.register_typed(COMMAND_AGENT_BRING_BACK, move |cmd: CommandAgentBringBackData, ctx| {
        let state = back_state.clone();
        async move {
            ctx.operator_only("only the operator's window brings an agent back")?;
            let req = serde_json::from_value(serde_json::json!({ "agent": cmd.agent, "force": cmd.force.unwrap_or(false) })).map_err(|e| e.to_string())?;
            Ok(AgentMoveAnswer { answer: answer(agent_handover::handle_agent_bring_back(axum::extract::State(state), None, axum::Json(req)).await).await? })
        }
    });
    let retire_state = state.clone();
    engine.register_typed(COMMAND_AGENT_RETIRE, move |cmd: CommandAgentRetireData, ctx| {
        let state = retire_state.clone();
        async move {
            ctx.operator_only("only the operator's window keeps or restores a retired agent")?;
            if !matches!(cmd.step.as_str(), "retired" | "retire_keep" | "retire_restore") {
                return Err(format!("agent.retire: {:?} is not a step the window takes (retired, retire_keep, retire_restore)", cmd.step));
            }
            let req = serde_json::from_value(serde_json::json!({ "step": cmd.step, "agent": cmd.agent })).map_err(|e| e.to_string())?;
            Ok(AgentMoveAnswer { answer: answer(agent_retire::handle_agent_retire(axum::extract::State(state), None, axum::Json(req)).await).await? })
        }
    });
    let status_state = state.clone();
    engine.register_typed(COMMAND_AGENT_MOVE_STATUS, move |cmd: CommandAgentMoveStatusData, ctx| {
        let state = status_state.clone();
        async move {
            ctx.operator_only("only the operator's window asks where a move stands")?;
            let req = serde_json::from_value(serde_json::json!({ "agent": cmd.agent })).map_err(|e| e.to_string())?;
            Ok(AgentMoveAnswer { answer: answer(agent_handover::handle_agent_move_status(axum::extract::State(state), None, axum::Json(req)).await).await? })
        }
    });
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::backend::rpc::engine::WshRpcEngine;
    use crate::backend::rpc_types::{RpcContext, RpcMessage};
    use crate::server::tests::test_state;

    async fn call(ctx: RpcContext, command: &str, data: serde_json::Value) -> Result<serde_json::Value, String> {
        let state = test_state();
        let (engine, mut rx) = WshRpcEngine::new();
        super::register(&engine, &state);
        engine.set_rpc_context(ctx);
        engine.handle_message(RpcMessage { command: command.to_string(), reqid: "r".to_string(), data: Some(data), ..Default::default() });
        let resp = tokio::time::timeout(std::time::Duration::from_secs(10), rx.recv()).await.unwrap().unwrap();
        if resp.error.is_empty() {
            Ok(resp.data.unwrap_or_default())
        } else {
            Err(resp.error)
        }
    }

    /// Only the window the host proved unregisters a pane or takes an agent over; an agent's connection and an unproven one are refused.
    #[tokio::test]
    async fn only_the_operators_window_unregisters_or_takes_over() {
        let agent = RpcContext { agent_id: "pc-alpha".to_string(), ..Default::default() };
        for (command, data) in [
            ("agent.pane.unregister", json!({ "agent_id": "pc-x", "block_id": "pc-block" })),
            ("agent.takeover", json!({ "block_id": "pc-block" })),
            ("agent.move-here", json!({ "block_id": "pc-block" })),
            ("agent.move-to-computer", json!({ "agent": "pc-x", "host": "elsewhere" })),
            ("agent.bring-back", json!({ "agent": "pc-x" })),
            ("agent.move-status", json!({ "agent": "pc-x" })),
        ] {
            for ctx in [agent.clone(), RpcContext::default()] {
                let e = call(ctx, command, data.clone()).await.unwrap_err();
                assert!(e.starts_with("FORBIDDEN: only the operator's window"), "{command}: {e}");
            }
        }
        let done = call(RpcContext::operator_for_tests(), "agent.pane.unregister", json!({ "agent_id": "pc-x", "block_id": "pc-block" })).await.unwrap();
        assert_eq!(done["success"], true, "{done}");
        let e = call(RpcContext::operator_for_tests(), "agent.takeover", json!({ "block_id": "pc-no-such-block" })).await.unwrap_err();
        assert!(e.contains("block not found"), "{e}");
    }

    /// The window's own move calls reach the same handlers an agent's request does, with no agent token: they act for a person, so a
    /// request must name an agent that exists here (the refusal is the handler's, not the window's).
    #[tokio::test]
    async fn the_windows_move_calls_reach_the_handlers_as_a_person() {
        for (command, data) in [
            ("agent.move-to-computer", json!({ "agent": "no-such-agent", "host": "elsewhere" })),
            ("agent.bring-back", json!({ "agent": "no-such-agent" })),
            ("agent.move-status", json!({ "agent": "no-such-agent" })),
        ] {
            let e = call(RpcContext::operator_for_tests(), command, data).await.unwrap_err();
            assert!(e.contains("no agent 'no-such-agent' on this machine"), "{command}: {e}");
        }
    }
}
