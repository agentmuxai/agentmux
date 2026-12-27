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
pub(crate) fn panes(state: &AppState) -> &'static Panes {
    let broker = state.broker.clone();
    let publish: crate::backend::remote_panes::pane::OnChange = Arc::new(move |computer: &str, agent: &str, change| {
        broker.publish_event_for::<RemotePaneChanged>(&wire::event_id(computer, agent), &wire::change(change), vec![], 0);
    });
    let state = state.clone();
    let lan = state.clone();
    let addresses: crate::backend::remote_panes::pane::AddressOf =
        Arc::new(move |install_id: &str| crate::server::lan_computers::addresses_of(&lan, install_id));
    let install_key: crate::backend::remote_panes::pane::InstallKey = Arc::new(move || -> Option<[u8; 32]> {
        let identity = crate::server::lan_computers::identity(&state)?;
        identity.instance_ensure(&state.hostname).ok().map(|instance| instance.private_key)
    });
    let panes = Panes::new(crate::backend::tower::peers::Peers::global()).with_on_change(publish).with_install_key(install_key).with_addresses(addresses);
    Panes::install_global(panes)
}

/// The blocks an event says are gone: a deleted pane, or every pane of a deleted tab or workspace.
fn blocks_gone(event: &agentmux_common::ipc::Event) -> Vec<String> {
    use agentmux_common::ipc::Event;
    match event {
        Event::BlockDeleted { block_id, .. } => vec![block_id.clone()],
        Event::TabDeleted { block_ids, .. } | Event::WorkspaceDeleted { block_ids, .. } => block_ids.clone(),
        _ => Vec::new(),
    }
}

/// Lets go of a remote pane's feed when its block is deleted, whether or not the window got to say so (a window closed
/// or reloaded under the pane never runs its cleanup).
pub(crate) fn spawn_block_closer(mut events: tokio::sync::broadcast::Receiver<agentmux_common::ipc::Event>) {
    tokio::spawn(async move {
        loop {
            match events.recv().await {
                Ok(event) => {
                    let gone = blocks_gone(&event);
                    if let (false, Some(panes)) = (gone.is_empty(), Panes::installed()) {
                        gone.iter().for_each(|block| panes.close_for(block));
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    });
}

fn computers(panes: &Panes) -> RemoteComputersResult {
    RemoteComputersResult { computers: panes.peers().computers().iter().map(wire::computer).collect() }
}

pub fn register(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let panes = panes(state);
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
    let asking = state.clone();
    engine.register_typed(COMMAND_REMOTE_PANE_ASK, move |req: RemotePaneAskReq, ctx| {
        let state = asking.clone();
        async move {
            the_windows(&ctx)?;
            use crate::server::lan_viewer_offer::{ask, Outcome};
            let (outcome, computer, port) = match ask(&state, panes.peers(), &req.install_id).await? {
                Outcome::Connected(id) => ("connected", id, 0),
                Outcome::NotTicked => ("not_ticked", String::new(), 0),
                Outcome::TooOld => ("too_old", String::new(), 0),
                Outcome::Blocked => ("blocked", String::new(), 0),
                Outcome::Unreached(port) => ("unreached", String::new(), port),
            };
            Ok(RemotePaneAskResult { outcome: outcome.to_string(), computer, port })
        }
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
    engine.register_typed(COMMAND_REMOTE_PANE_SEND, move |req: RemotePaneSendReq, ctx| async move {
        the_windows(&ctx)?;
        send(panes, &req).await
    });
    engine.register_typed(COMMAND_REMOTE_PANE_CLOSE, move |req: RemotePaneCloseReq, ctx| async move {
        the_windows(&ctx)?;
        panes.close_for(&req.block_id);
        Ok(())
    });
}

/// `remotepane.send`: the person's message to the remote agent, signed as this computer and named for the person at
/// this window (their claim, which the host records as such). The host decides whether this computer may drive.
pub(crate) async fn send(panes: &Panes, req: &RemotePaneSendReq) -> Result<RemotePaneSendResult, String> {
    if req.message.trim().is_empty() {
        return Err("There is nothing to send.".into());
    }
    if uuid::Uuid::parse_str(&req.message_id).is_err() {
        return Err("That message has no valid id: try sending it again.".into());
    }
    let host = host::Host::connect(panes.peers(), &req.computer).await?;
    let user = std::env::var("USERNAME").or_else(|_| std::env::var("USER")).ok().filter(|u| !u.is_empty());
    match host.send(&req.agent, &req.message, &req.message_id, user.as_deref()).await {
        Ok((_, body)) => Ok(RemotePaneSendResult { status: body["state"].as_str().unwrap_or("accepted").to_string() }),
        Err(refusal) => {
            // The view asks for the agent again, and waits without Drive while it is not there.
            if refusal.no_such_agent() {
                panes.agent_missing(&req.computer, &req.agent);
            }
            Err(host.send_refused(&refusal))
        }
    }
}

/// `remotepane.open`: the pane `block_id` shows the agent; what is held of it now.
pub(crate) fn open(panes: &Panes, req: &RemotePaneOpenReq) -> Result<RemotePaneOpenResult, String> {
    let pane = panes.open_for(&req.block_id, &req.computer, &req.agent)?;
    Ok(wire::opened(&pane, OPEN_TAIL))
}

#[cfg(test)]
mod block_closer_tests {
    use super::blocks_gone;
    use agentmux_common::ipc::Event;

    #[test]
    fn a_deleted_block_tab_or_workspace_names_the_blocks_that_went() {
        let block = Event::BlockDeleted { block_id: "b1".into(), tab_id: "t".into(), version: 1 };
        assert_eq!(blocks_gone(&block), vec!["b1".to_string()]);
        assert!(blocks_gone(&Event::TabDeleted { tab_id: "t".into(), workspace_id: "w".into(), block_ids: vec!["b1".into(), "b2".into()], version: 1 }).len() == 2);
    }
}
