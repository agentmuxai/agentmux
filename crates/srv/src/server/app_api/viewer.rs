// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The desktop's side of pairing a device with the viewer listener
//! (`backend::viewer`, agentmux-mobile's
//! SPEC_AGENT_STATUS_AND_LIVE_PANE_FEED_2026_10_07 §13.2): the QR, the
//! paired-devices list with Revoke, and an agent's "hide from paired
//! devices" flag. Reached over the full-key WebSocket only, like every RPC.

use super::*;

pub fn register(engine: &Arc<WshRpcEngine>, state: &AppState) {
    register_pair_start(engine, state);
    register_devices(engine, state);
    register_revoke(engine, state);
    register_agent_hidden(engine, state);
    register_can_send(engine, state);
    register_watching(engine, state);
    register_stop_watching(engine, state);
}

/// What the strip calls a browser paired through AgentMux Away, and its kind.
pub(crate) const AWAY_DEVICE_NAME: &str = "Browser (AgentMux Away)";
pub(crate) const AWAY_DEVICE_KIND: &str = "away";

/// The pairing id inside an Away browser's device id, if it is one.
fn away_pairing_of(device_id: &str) -> Option<&str> {
    device_id.strip_prefix(crate::backend::viewer::away::AWAY_DEVICE_PREFIX)
}

/// Who watches which agent now, each device named as it paired (for the "being viewed" strip and the status bar's
/// chip). A device no longer paired is left out: its feeds are closing. A send counts, as "driving", only while the
/// device may still send: once it may not, the person here is no longer told that it can.
pub(crate) fn watching_impl(state: &AppState) -> Result<ViewerWatchingResult, String> {
    let devices: std::collections::HashMap<String, _> = state
        .mstore
        .viewer_device_list()
        .map_err(|e| format!("viewer.watching: {e}"))?
        .into_iter()
        .map(|d| (d.device_id.clone(), d))
        .collect();
    let watching = state
        .viewer
        .watching()
        .into_iter()
        .filter_map(|w| {
            // A browser paired through AgentMux Away is not a paired device: it is named for what it is, while its pairing is one
            // this computer made.
            let (device_name, device_kind) = match devices.get(&w.device_id) {
                Some(device) => (device.device_name.clone(), device.kind.as_str().to_string()),
                None if away_pairing_of(&w.device_id).is_some_and(|id| state.mstore.away_offer_known(id).unwrap_or(false)) => {
                    (AWAY_DEVICE_NAME.to_string(), AWAY_DEVICE_KIND.to_string())
                }
                None => return None,
            };
            let may_send = devices.get(&w.device_id).map_or(true, |d| d.can_send && crate::server::http_viewer_computers::list_lets_it_drive(state, &d.device_id));
            Some(ViewerWatchInfo {
                device_name,
                device_kind,
                device_id: w.device_id,
                block_id: state.reactive_handler.get_agent(&w.agent).map(|a| a.block_id),
                agent: w.agent,
                since_ms: w.since_ms,
                last_sent_ms: w.last_sent_ms.filter(|_| may_send),
            })
        })
        .collect();
    Ok(ViewerWatchingResult { watching, now_ms: agentmux_common::time::now_ms() })
}

fn register_watching(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let state = state.clone();
    engine.register_typed(COMMAND_VIEWER_WATCHING, move |_req: Option<NoArgsReq>, _ctx| {
        let state = state.clone();
        async move { watching_impl(&state) }
    });
}

/// "Stop viewing": end the device's open feeds now, and refuse its next ones (`stopped_by_host`) until the person
/// lets it watch again (`resume`). Its pairing and grants stay. Only a paired device can be stopped (the hold is
/// cleared on revoke, so one for an unknown id would never be).
pub(crate) fn stop_watching_impl(state: &AppState, device_id: &str, resume: bool) -> Result<ViewerStopWatchingResult, String> {
    if !resume {
        let devices = state.mstore.viewer_device_list().map_err(|e| format!("viewer.stop-watching: {e}"))?;
        let away = away_pairing_of(device_id).is_some_and(|id| state.mstore.away_offer_known(id).unwrap_or(false));
        if !away && !devices.iter().any(|d| d.device_id == device_id) {
            return Err(format!("viewer.stop-watching: no paired device {device_id}"));
        }
    }
    let feeds_closed = if resume {
        state.viewer.allow_viewing(device_id);
        0
    } else {
        state.viewer.stop_viewing(device_id)
    };
    tracing::info!(%device_id, resume, feeds_closed, "viewer: the person stopped or allowed a device's viewing");
    state.broker.publish_event::<crate::backend::mps_events::ViewerDevicesChanged>(&(), vec![], 0);
    Ok(ViewerStopWatchingResult { feeds_closed })
}

/// Allowing a stopped device again undoes the person's own stop, so it is theirs alone. A stop only limits.
const ALLOWING_IS_THE_PERSONS: &str = "only the person at this computer can let a stopped device watch again";

fn register_stop_watching(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let state = state.clone();
    engine.register_typed(COMMAND_VIEWER_STOP_WATCHING, move |cmd: CommandViewerStopWatchingData, ctx| {
        let state = state.clone();
        async move {
            let resume = cmd.resume.unwrap_or(false);
            if resume {
                ctx.operator_only(ALLOWING_IS_THE_PERSONS)?;
            }
            stop_watching_impl(&state, &cmd.device_id, resume)
        }
    });
}

/// Why there is no QR to show: the viewer listener is not up.
pub(crate) const NOT_LISTENING: &str =
    "The viewer isn't listening on this network. Turn on LAN discovery to pair a mobile device.";

/// The `agentmux://pair` URL for a fresh code (cancelling the last one).
pub(crate) fn pair_start_impl(state: &AppState) -> Result<ViewerPairStartResult, String> {
    let (Some(port), Some(host)) = (state.viewer.advertised_port(), state.viewer.pair_host()) else {
        return Err(NOT_LISTENING.to_string());
    };
    let fingerprint = state.viewer.tls()?.fingerprint.clone();
    let (code, ttl) = state.viewer.pairing.start();
    let query = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("v", "1")
        .append_pair("host", &host.to_string())
        .append_pair("port", &port.to_string())
        .append_pair("fp", &fingerprint)
        .append_pair("code", &code)
        .append_pair("hostname", &state.hostname)
        .append_pair("channel", &crate::backend::reactive::registry::local_channel_id())
        .finish();
    Ok(ViewerPairStartResult {
        url: format!("agentmux://pair?{query}"),
        expires_ms: agentmux_common::time::now_ms() + ttl.as_millis() as i64,
    })
}

fn register_pair_start(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let state = state.clone();
    engine.register_typed(COMMAND_VIEWER_PAIR_START, move |_req: Option<NoArgsReq>, _ctx| {
        let state = state.clone();
        async move { pair_start_impl(&state) }
    });
}

fn register_devices(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let (mstore, viewer) = (state.mstore.clone(), state.viewer.clone());
    engine.register_typed(COMMAND_VIEWER_DEVICES, move |_req: Option<NoArgsReq>, _ctx| {
        let (mstore, viewer) = (mstore.clone(), viewer.clone());
        async move {
            let devices = mstore
                .viewer_device_list()
                .map_err(|e| format!("viewer.devices: {e}"))?
                .into_iter()
                .map(|d| ViewerDeviceInfo {
                    viewing_stopped: viewer.viewing_stopped(&d.device_id),
                    device_id: d.device_id,
                    device_name: d.device_name,
                    created_ms: d.created_ms,
                    last_seen_ms: d.last_seen_ms,
                    can_send: d.can_send,
                    has_key: !d.device_key.is_empty(),
                    device_kind: d.kind.as_str().to_string(),
                })
                .collect();
            Ok(ViewerDevicesResult { devices })
        }
    });
}

/// Revoke a device: its token stops working on the next request, and every
/// feed it has open is closed now.
pub(crate) fn revoke_impl(state: &AppState, device_id: &str) -> Result<ViewerRevokeResult, String> {
    let revoked = state.mstore.viewer_device_delete(device_id).map_err(|e| format!("viewer.revoke: {e}"))?;
    if revoked {
        if let Some(wan) = crate::server::lan_computers::identity(state) {
            if let Err(e) = wan.lan_grant_device_forget(device_id) {
                tracing::warn!(error = %e, "viewer: could not drop a revoked computer's mark");
            }
        }
        state.broker.publish_event::<crate::backend::mps_events::ViewerDevicesChanged>(&(), vec![], 0);
    }
    let feeds_closed = state.viewer.close_device_feeds(device_id);
    state.viewer.forget_device(device_id);
    if revoked {
        tracing::info!(%device_id, feeds_closed, "viewer: device revoked");
    }
    Ok(ViewerRevokeResult { revoked, feeds_closed })
}

/// The person's Remove. For a computer let in by its list its ticks go too, or the next offer would connect it again;
/// the answer then names it, so it can be told.
pub(crate) fn remove_impl(state: &AppState, device_id: &str) -> Result<(ViewerRevokeResult, Option<String>), String> {
    let listed = crate::server::http_viewer_computers::listed_computer(state, device_id)
        .map_err(|()| "viewer.revoke: the computer's list could not be read".to_string())?;
    // A pairing by link that the list took over keeps its row, older than the list's own: removing it takes that row only.
    let listed = listed.filter(|install_id| !has_newer_device(state, install_id, device_id));
    let result = revoke_impl(state, device_id)?;
    if let Some(install_id) = &listed {
        crate::server::lan_computers::change(state, install_id, false, false, "operator", "removed from the device list")?;
    }
    Ok((result, listed))
}

/// Whether the computer `install_id` has a device paired after `device_id`.
fn has_newer_device(state: &AppState, install_id: &str, device_id: &str) -> bool {
    let Some(wan) = crate::server::lan_computers::identity(state) else { return false };
    let made = |id: &str| state.mstore.viewer_device_get(id).ok().flatten().map(|d| d.created_ms);
    let Some(this) = made(device_id) else { return false };
    wan.lan_grant_devices(install_id).unwrap_or_default().iter().any(|other| made(other).is_some_and(|at| at > this))
}

fn register_revoke(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let state = state.clone();
    engine.register_typed(COMMAND_VIEWER_REVOKE, move |cmd: CommandViewerRevokeData, _ctx| {
        let state = state.clone();
        async move { remove_and_tell(&state, &cmd.device_id) }
    });
}

/// [`remove_impl`], then tell a listed computer, in the background, that it may not watch now.
pub(crate) fn remove_and_tell(state: &AppState, device_id: &str) -> Result<ViewerRevokeResult, String> {
    let (result, listed) = remove_impl(state, device_id)?;
    if let Some(install_id) = listed {
        let state = state.clone();
        tokio::spawn(async move {
            if let Err(e) = crate::server::lan_viewer_offer::send(&state, &install_id).await {
                tracing::info!(error = %e, "viewer: the removed computer was not told");
            }
        });
    }
    Ok(result)
}

fn register_agent_hidden(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let state = state.clone();
    engine.register_typed(COMMAND_VIEWER_AGENT_HIDDEN, move |cmd: CommandViewerAgentHiddenData, _ctx| {
        let (mstore, broker) = (state.mstore.clone(), state.broker.clone());
        async move {
            if let Some(hidden) = cmd.hidden {
                let found = mstore
                    .agent_hide_from_devices_set(&cmd.agent_id, hidden)
                    .map_err(|e| format!("viewer.agent-hidden: {e}"))?;
                if !found {
                    return Err(format!("viewer.agent-hidden: no agent {}", cmd.agent_id));
                }
                broker.publish_event::<crate::backend::mps_events::AgentHiddenChanged>(&(), vec![], 0);
            }
            let hidden = mstore
                .agent_hide_from_devices_get(&cmd.agent_id)
                .map_err(|e| format!("viewer.agent-hidden: {e}"))?;
            Ok(ViewerAgentHiddenResult { hidden })
        }
    });
}

/// Turn a device's send grant on or off. On needs a key on file: a device
/// that paired without one can't sign, so it must pair again first.
pub(crate) fn can_send_impl(state: &AppState, device_id: &str, can_send: bool) -> Result<ViewerCanSendResult, String> {
    let device = state
        .mstore
        .viewer_device_get(device_id)
        .map_err(|e| format!("viewer.can-send: {e}"))?
        .ok_or_else(|| format!("viewer.can-send: no paired device {device_id}"))?;
    // For a computer let in by its list, this and Drive in its row are one value.
    let listed = crate::server::http_viewer_computers::listed_computer(state, device_id)
        .map_err(|()| "viewer.can-send: the computer's list could not be read".to_string())?;
    if let Some(install_id) = listed {
        // Watch stays as it is: this turns Drive on or off and ticks nothing else.
        let watch = crate::server::lan_computers::identity(state)
            .and_then(|wan| wan.lan_grant_get(&install_id).ok())
            .is_some_and(|grant| grant.watch);
        let grant = crate::server::lan_computers::change(state, &install_id, watch, can_send, "operator", "set from the device list")?;
        return Ok(ViewerCanSendResult { can_send: grant.drive });
    }
    if can_send && device.device_key.is_empty() {
        return Err(format!(
            "{} paired before devices had keys. Pair it again to let it send.",
            device.device_name
        ));
    }
    state
        .mstore
        .viewer_device_set_can_send(device_id, can_send)
        .map_err(|e| format!("viewer.can-send: {e}"))?;
    state.broker.publish_event::<crate::backend::mps_events::ViewerDevicesChanged>(&(), vec![], 0);
    tracing::info!(%device_id, can_send, "viewer: send grant changed");
    Ok(ViewerCanSendResult { can_send })
}

fn register_can_send(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let state = state.clone();
    engine.register_typed(COMMAND_VIEWER_CAN_SEND, move |cmd: CommandViewerCanSendData, _ctx| {
        let state = state.clone();
        async move { can_send_impl(&state, &cmd.device_id, cmd.can_send) }
    });
}
