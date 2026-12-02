// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `lan:firewall:setup`: the AgentMux window's button that runs the Windows Firewall setup
//! (`docs/specs/SPEC_LAN_FIREWALL_SETUP_2026_10_01.md` 4.2).
//!
//! **Window-only.** Windows asks the person for administrator permission, and that prompt should follow the person's own
//! click, never an agent's call. Started only by this command: nothing starts it on its own, and a cancel is not retried.

use std::sync::Arc;

use crate::backend::lan::{firewall, firewall_setup};
use crate::backend::rpc::engine::WshRpcEngine;
use crate::backend::rpc_types::{CommandLanFirewallSetupData, LanFirewallSetupResult, RpcContext, COMMAND_LAN_FIREWALL_SETUP};

const WHY: &str = "only the person asks for the firewall setup, in the AgentMux window";

async fn setup(ctx: &RpcContext) -> Result<LanFirewallSetupResult, String> {
    ctx.operator_only(WHY)?;
    let result = tokio::task::spawn_blocking(firewall_setup::run_blocking).await.map_err(|e| format!("lan:firewall:setup: {e}"))?;
    tracing::info!(outcome = ?result.outcome, "LAN firewall setup asked for from the window");
    firewall::read_again_now();
    Ok(result)
}

pub fn register(engine: &Arc<WshRpcEngine>) {
    engine.register_typed(COMMAND_LAN_FIREWALL_SETUP, move |_cmd: CommandLanFirewallSetupData, ctx| async move { setup(&ctx).await });
}
