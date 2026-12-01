// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Remote panes on the viewing computer (`remotepane.*`; `backend::remote_panes`,
//! docs/specs/SPEC_REMOTE_PANES_WATCH_AND_DRIVE_AN_AGENT_ON_ANOTHER_COMPUTER_2026_11_20.md phase 2): the computers
//! this one paired with to watch their agents, and the window's panes showing one.
//!
//! The window's, not an agent API: an agent connection is refused (pairing is a person's act, §5.1; an agent opening a
//! view comes through `Agents open`, D4). A pane's changes are published as `remotepane:<computer>:<agent>`.

use super::*;
use crate::backend::mps_events::RemotePaneChanged;
use crate::backend::remote_panes::{host, pane::Panes, wire};

/// The newest lines a pane is given when it opens; older ones it reads with `remotepane.range`.
const OPEN_TAIL: usize = 2000;
/// The most lines one `remotepane.range` gives.
const MAX_RANGE: u32 = 5000;

fn the_windows(ctx: &RpcContext) -> Result<(), String> {
    ctx.operator_only("remote panes are the AgentMux window's, not an agent API")
}

/// The app's panes, publishing their changes on `broker`.
pub(crate) fn panes(broker: Arc<crate::backend::mps::Broker>) -> &'static Panes {
    let publish: crate::backend::remote_panes::pane::OnChange = Arc::new(move |computer: &str, agent: &str, change| {
        broker.publish_event_for::<RemotePaneChanged>(&wire::event_id(computer, agent), &wire::change(change), vec![], 0);
    });
    Panes::install_global(Panes::new(crate::backend::tower::peers::Peers::global()).with_on_change(publish))
}

fn computers(panes: &Panes) -> RemoteComputersResult {
    RemoteComputersResult { computers: panes.peers().computers().iter().map(wire::computer).collect() }
}

pub fn register(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let panes = panes(state.broker.clone());
    engine.register_typed(COMMAND_REMOTE_PANE_COMPUTERS, move |_req: Option<NoArgsReq>, ctx| async move {
        the_windows(&ctx)?;
        Ok(computers(panes))
    });
    let hostname = state.hostname.clone();
    engine.register_typed(COMMAND_REMOTE_PANE_PAIR, move |req: RemotePanePairReq, ctx| {
        let hostname = hostname.clone();
        async move {
            the_windows(&ctx)?;
            let peer = host::pair(panes.peers(), &req.link, &hostname).await?;
            Ok(wire::computer(&peer))
        }
    });
    engine.register_typed(COMMAND_REMOTE_PANE_FORGET, move |req: RemotePaneForgetReq, ctx| async move {
        the_windows(&ctx)?;
        // The keychain deletes may wait on the OS: off the async workers.
        let id = req.id.clone();
        tokio::task::spawn_blocking(move || panes.peers().forget(&id)).await.map_err(|e| e.to_string())??;
        // Its open panes end now, not at their feed's next reconnect.
        panes.end_computer(&req.id);
        Ok(computers(panes))
    });
    engine.register_typed(COMMAND_REMOTE_PANE_OPEN, move |req: RemotePaneOpenReq, ctx| async move {
        the_windows(&ctx)?;
        open(panes, &req)
    });
    register_reads(engine, panes);
}

fn register_reads(engine: &Arc<WshRpcEngine>, panes: &'static Panes) {
    engine.register_typed(COMMAND_REMOTE_PANE_RANGE, move |req: RemotePaneRangeReq, ctx| async move {
        the_windows(&ctx)?;
        let pane = panes.get(&req.computer, &req.agent).ok_or("That remote agent isn't open here.")?;
        Ok(wire::lines(&pane, req.offset, req.limit.min(MAX_RANGE) as usize))
    });
    engine.register_typed(COMMAND_REMOTE_PANE_OLDER, move |req: RemotePaneOlderReq, ctx| async move {
        the_windows(&ctx)?;
        let pane = panes.get(&req.computer, &req.agent).ok_or("That remote agent isn't open here.")?;
        pane.read_older(panes.peers()).await?;
        let from = pane.ring.lock().from_line();
        Ok(wire::lines(&pane, from, 0))
    });
    engine.register_typed(COMMAND_REMOTE_PANE_CLOSE, move |req: RemotePaneCloseReq, ctx| async move {
        the_windows(&ctx)?;
        panes.close_for(&req.block_id);
        Ok(())
    });
}

/// `remotepane.open`: the pane `block_id` shows the agent; what is held of it now.
pub(crate) fn open(panes: &Panes, req: &RemotePaneOpenReq) -> Result<RemotePaneOpenResult, String> {
    let pane = panes.open_for(&req.block_id, &req.computer, &req.agent)?;
    Ok(wire::opened(&pane, OPEN_TAIL))
}
