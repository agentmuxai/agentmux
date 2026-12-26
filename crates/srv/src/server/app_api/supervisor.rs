// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `supervisor.set-mode`: the Swarm's Supervisor control, for one row or a
//! fleet selection, and `supervisor.initiatives` and `supervisor.save-initiative`:
//! the person's view of an agent's initiatives from its card. WS-RPC only, like `fleet.broadcast`: it is the user's
//! control in Swarm, and no MCP tool sets it, so an agent can't put itself (or
//! another agent) in Drive. docs/specs/SPEC_SWARM_SUPERVISOR_2026_10_16.md §3.1.

use std::sync::Arc;

use crate::backend::obj::{self, Block};
use crate::backend::rpc::engine::WshRpcEngine;
use crate::backend::rpc_types::*;
use crate::backend::storage::store::Store;
use crate::backend::supervisor::control::{Rank, SetBy};
use crate::backend::supervisor::initiative::{self, Change, SupervisorInitiatives};

use super::AppState;

pub fn register(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let store = state.mstore.clone();
    engine.register_typed(COMMAND_SUPERVISOR_INITIATIVES, move |cmd: CommandSupervisorInitiativesData, _ctx| {
        let store = store.clone();
        async move { agent_of_pane(&store, &cmd.block_id).map(|agent| initiative::view(&store, &agent, agentmux_common::time::now_ms_u64())) }
    });
    let store = state.mstore.clone();
    engine.register_typed(COMMAND_SUPERVISOR_SAVE_INITIATIVE, move |cmd: CommandSupervisorSaveInitiativeData, ctx| {
        let store = store.clone();
        async move {
            // It is recorded as the person's, so it must be the person's.
            ctx.operator_only("only the person sets an initiative from the app; an agent uses the Supervisor tool")?;
            save_initiative(&store, cmd)
        }
    });
    engine.register_typed(COMMAND_SUPERVISOR_SET_MODE, move |cmd: CommandSupervisorSetModeData, ctx| async move {
        // Whoever asks is recorded; the mode itself is the Swarm's to set, and
        // refused for Steady/Drive while the Supervisor is switched off.
        let caller = if ctx.agent_id.is_empty() { "the app".to_string() } else { format!("agent {}", ctx.agent_id) };
        tracing::info!(
            caller = %caller,
            mode = cmd.mode.as_str(),
            targets = cmd.targets.len(),
            "supervisor.set-mode"
        );
        Ok(set_mode(cmd).await)
    });
}

fn agent_of_pane(store: &Store, block_id: &str) -> Result<String, String> {
    let block = store.get::<Block>(block_id).ok().flatten().ok_or_else(|| "that pane is gone".to_string())?;
    let agent_id = obj::meta_get_string(&block.meta, "agentId", "");
    if agent_id.is_empty() {
        return Err("there is no agent in that pane".to_string());
    }
    Ok(agent_id)
}

fn save_initiative(store: &Store, cmd: CommandSupervisorSaveInitiativeData) -> Result<SupervisorInitiatives, String> {
    let agent_id = agent_of_pane(store, &cmd.block_id)?;
    let person = SetBy { rank: Rank::Person, by: String::new(), at_ms: agentmux_common::time::now_ms_u64() };
    let change = Change { name: cmd.name, aim: cmd.aim, signs: cmd.signs, until_ms: cmd.until_ms, state: cmd.state };
    match cmd.id {
        Some(id) => initiative::change(store, &agent_id, &id, &person, change)?,
        None => initiative::add(store, &agent_id, person, change)?,
    };
    if let Some(supervisor) = crate::backend::supervisor::watcher::instance() {
        supervisor.show_aims(&cmd.block_id, &agent_id);
    }
    Ok(initiative::view(store, &agent_id, agentmux_common::time::now_ms_u64()))
}

async fn set_mode(cmd: CommandSupervisorSetModeData) -> FleetActionResult {
    let mut result = FleetActionResult::default();
    let Some(supervisor) = crate::backend::supervisor::watcher::instance() else {
        result.failed = cmd
            .targets
            .into_iter()
            .map(|id| FleetActionFailure { id, error: "the Supervisor is not running".to_string() })
            .collect();
        return result;
    };
    for block_id in cmd.targets {
        match supervisor.set_mode(&block_id, cmd.mode).await {
            Ok(()) => result.succeeded.push(block_id),
            Err(error) => result.failed.push(FleetActionFailure { id: block_id, error }),
        }
    }
    result
}
