// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! An agent's `pin` and `unpin` of a pane (docs/specs/SPEC_PIN_PANE_TO_WINDOW_2026_11_23.md §7): the pane stays on
//! screen in every tab of its window, or goes back into the tab that is showing. Both run what the person's thumbtack
//! runs (`service::pin`), so a refusal (no room, too many pins) reads the same for both. Only the agent's own pane or a
//! pane it opened; a floating pane is its own window and is not pinnable. Nothing here runs or reads on the host, so a
//! container agent may call it.

use agentmux_common::api_types::PanePlaceRequest;
use agentmux_common::pin::DEFAULT_PIN_SIZE;
use agentmux_common::PinEdge;

use super::*;

fn refuse(status: StatusCode, text: impl Into<String>) -> Response {
    (status, Json(json!({ "error": text.into() }))).into_response()
}

fn parse_edge(edge: &str) -> Option<PinEdge> {
    match edge {
        "left" => Some(PinEdge::Left),
        "right" => Some(PinEdge::Right),
        "top" => Some(PinEdge::Top),
        "bottom" => Some(PinEdge::Bottom),
        _ => None,
    }
}

/// Whether `agent` may pin or unpin `target`: its own pane, or one it opened.
fn may_touch(state: &AppState, agent: &str, target: &str) -> bool {
    let own = super::app_api::agent_block::find_agent_block_by_uid(&state.mstore, agent).ok().flatten().map(|o| o.block.oid);
    own.as_deref() == Some(target) || super::pane_openers::opened_by(target, agent)
}

/// The pane's workspace, its tab now (the shelf when it is pinned), and whether the workspace's shelf is that tab.
async fn home(state: &AppState, target: &str) -> Option<(String, String, bool)> {
    let s = state.srv_state.lock().await;
    let tab = s.blocks.get(target)?.tab_id.clone();
    let ws = s.tabs.get(&tab)?.workspace_id.clone();
    let pinned = s.workspaces.get(&ws).is_some_and(|w| w.pin_shelf_tab_id.as_deref() == Some(tab.as_str()));
    Some((ws, tab, pinned))
}

/// The pin record of `target` in `ws`, as the answer says it.
async fn record_of(state: &AppState, ws: &str, target: &str) -> serde_json::Value {
    let s = state.srv_state.lock().await;
    let pin = s.workspaces.get(ws).and_then(|w| w.pins.iter().find(|p| p.block_id == target).cloned());
    match pin {
        Some(p) => json!({ "pane": target, "pinned": true, "edge": p.edge, "size": p.size, "order": p.order }),
        None => json!({ "pane": target, "pinned": false }),
    }
}

/// Why `agent` may not touch `target`, or nothing.
fn refusal(state: &AppState, agent: &str, target: &str) -> Option<Response> {
    if !may_touch(state, agent, target) {
        return Some(refuse(StatusCode::FORBIDDEN, "NOT_YOURS: you can pin or unpin only your own pane and panes you opened; ask the person to pin others"));
    }
    if super::pane_openers::is_floating(target) {
        return Some(refuse(StatusCode::CONFLICT, format!("FLOATING: {target} is a floating window, which has its own place on screen: Pane dock it into a tab first")));
    }
    if super::pane_openers::is_background(target) {
        return Some(refuse(StatusCode::CONFLICT, format!("BACKGROUND_SESSION: {target} is a background browser session no screen shows: Browser show makes it a pane first")));
    }
    None
}

/// `pin`: the pane goes into the window's pin band. The edge and size only matter for the first pin (later pins join
/// the band); without them the band goes on the left at the default thickness.
pub(super) async fn pin(state: &AppState, agent: &str, req: &PanePlaceRequest) -> Response {
    let target = req.target_id.as_str();
    if let Some(r) = refusal(state, agent, target) {
        return r;
    }
    let edge = match req.edge.as_deref().filter(|e| !e.is_empty()) {
        None => PinEdge::Left,
        Some(e) => match parse_edge(e) {
            Some(edge) => edge,
            None => return refuse(StatusCode::BAD_REQUEST, format!("INVALID_ARG: edge {e:?} is not one of left, right, top, bottom")),
        },
    };
    let size = req.size.unwrap_or(DEFAULT_PIN_SIZE);
    if !size.is_finite() {
        return refuse(StatusCode::BAD_REQUEST, "INVALID_ARG: size is a fraction of the window, 0.1 to 0.5");
    }
    let Some((ws, tab, pinned)) = home(state, target).await else {
        return refuse(StatusCode::NOT_FOUND, format!("that pane is gone: {target} is no longer in a tab"));
    };
    if pinned {
        return (StatusCode::OK, Json(record_of(state, &ws, target).await)).into_response();
    }
    if let Err(e) = super::service::pin::pin_block(state, &ws, target, &tab, edge, size).await {
        return refuse(StatusCode::CONFLICT, format!("NOT_PINNED: {e}"));
    }
    (StatusCode::OK, Json(record_of(state, &ws, target).await)).into_response()
}

/// `unpin`: the pane becomes a pane of the tab that is showing.
pub(super) async fn unpin(state: &AppState, agent: &str, req: &PanePlaceRequest) -> Response {
    let target = req.target_id.as_str();
    if let Some(r) = refusal(state, agent, target) {
        return r;
    }
    let Some((ws, _tab, pinned)) = home(state, target).await else {
        return refuse(StatusCode::NOT_FOUND, format!("that pane is gone: {target} is no longer in a tab"));
    };
    if !pinned {
        return refuse(StatusCode::CONFLICT, format!("NOT_PINNED: {target} is not pinned"));
    }
    let showing = {
        let s = state.srv_state.lock().await;
        s.workspaces.get(&ws).and_then(|w| w.active_tab_id.clone())
    };
    let Some(dst) = showing.filter(|t| !t.is_empty()) else {
        return refuse(StatusCode::CONFLICT, "NO_TAB: the window has no tab showing to unpin into");
    };
    if let Err(e) = super::service::pin::unpin_block(state, &ws, target, &dst).await {
        return refuse(StatusCode::CONFLICT, format!("NOT_UNPINNED: {e}"));
    }
    (StatusCode::OK, Json(json!({ "pane": target, "pinned": false, "tab_id": dst }))).into_response()
}

#[cfg(test)]
#[path = "pane_pin_tests.rs"]
mod tests;
