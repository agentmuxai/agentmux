// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! An agent's `pin` and `unpin` of a pane (docs/specs/SPEC_PIN_TRANSFORM_FACILITY_2026_12_02.md §9): the pane stays on
//! screen in every tab of its window, at the place it has in its own tab, or stops doing so. Both run what the
//! person's thumbtack runs (`service::pin`), so a refusal (the window has its one pin, the pane is alone in its tab)
//! reads the same for both. Only the agent's own pane or a pane it opened; a floating pane is its own window and is
//! not pinnable. Nothing here runs or reads on the host, so a container agent may call it.

use agentmux_common::api_types::PanePlaceRequest;

use super::*;

fn refuse(status: StatusCode, text: impl Into<String>) -> Response {
    (status, Json(json!({ "error": text.into() }))).into_response()
}

/// Whether `agent` may pin or unpin `target`: its own pane, or one it opened.
fn may_touch(state: &AppState, agent: &str, target: &str) -> bool {
    let own = super::app_api::agent_block::find_agent_block_by_uid(&state.mstore, agent).ok().flatten().map(|o| o.block.oid);
    own.as_deref() == Some(target) || super::pane_openers::opened_by(target, agent)
}

/// The pane's workspace and its tab.
async fn home(state: &AppState, target: &str) -> Option<(String, String)> {
    let s = state.srv_state.lock().await;
    let tab = s.blocks.get(target)?.tab_id.clone();
    let ws = s.tabs.get(&tab)?.workspace_id.clone();
    Some((ws, tab))
}

/// Whether `target` is pinned in `ws`, as the answer says it: with the tab it belongs to and the place it has there
/// (fractions of the tab's area), which is where every tab shows it.
async fn record_of(state: &AppState, ws: &str, target: &str) -> serde_json::Value {
    let s = state.srv_state.lock().await;
    if super::service::pin::pin_holding(&s, ws, target).is_none() {
        return json!({ "pane": target, "pinned": false });
    }
    let tab = s.blocks.get(target).map(|b| b.tab_id.clone()).unwrap_or_default();
    let rect = super::service::pin::pane_rect(&s, target).map(|r| json!({ "left": r.left, "top": r.top, "width": r.width, "height": r.height }));
    json!({ "pane": target, "pinned": true, "tab_id": tab, "rect": rect })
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

/// `pin`: the pane stays where it is, and shows there in every tab of its window.
pub(super) async fn pin(state: &AppState, agent: &str, req: &PanePlaceRequest) -> Response {
    let target = req.target_id.as_str();
    if let Some(r) = refusal(state, agent, target) {
        return r;
    }
    let Some((ws, _tab)) = home(state, target).await else {
        return refuse(StatusCode::NOT_FOUND, format!("that pane is gone: {target} is no longer in a tab"));
    };
    let pinned = super::service::pin::pin_holding(&*state.srv_state.lock().await, &ws, target).is_some();
    if !pinned {
        if let Err(e) = super::service::pin::pin_block(state, &ws, target).await {
            return refuse(StatusCode::CONFLICT, format!("NOT_PINNED: {e}"));
        }
    }
    (StatusCode::OK, Json(record_of(state, &ws, target).await)).into_response()
}

/// `unpin`: the pane becomes an ordinary pane of the tab that is showing (it moves there when that is not its own tab).
pub(super) async fn unpin(state: &AppState, agent: &str, req: &PanePlaceRequest) -> Response {
    let target = req.target_id.as_str();
    if let Some(r) = refusal(state, agent, target) {
        return r;
    }
    let Some((ws, tab)) = home(state, target).await else {
        return refuse(StatusCode::NOT_FOUND, format!("that pane is gone: {target} is no longer in a tab"));
    };
    let (pinned, showing) = {
        let s = state.srv_state.lock().await;
        (super::service::pin::pin_holding(&s, &ws, target).is_some(), s.workspaces.get(&ws).and_then(|w| w.active_tab_id.clone()))
    };
    if !pinned {
        return refuse(StatusCode::CONFLICT, format!("NOT_PINNED: {target} is not pinned"));
    }
    let dst = showing.filter(|t| !t.is_empty()).unwrap_or(tab);
    if let Err(e) = super::service::pin::unpin_block(state, &ws, target, &dst).await {
        return refuse(StatusCode::CONFLICT, format!("NOT_UNPINNED: {e}"));
    }
    (StatusCode::OK, Json(json!({ "pane": target, "pinned": false, "tab_id": dst }))).into_response()
}

#[cfg(test)]
#[path = "pane_pin_tests.rs"]
mod tests;
