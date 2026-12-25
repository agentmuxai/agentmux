// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! An agent's `dock` and `float` of a pane it opened (docs/specs/SPEC_AGENT_PANE_PLACEMENT_FLOATING_2026_11_22.md
//! §2.2, §3): a floating pane goes back into a tab, a docked one gets a window of its own. Both run the tear-off
//! and redock the person's drag runs (`service::tear_off`), so the pane, its block id and everything that finds it
//! by that id (the `Browser*` tools, the opener record) are unchanged by the move. Only a pane the caller opened.

use agentmux_common::api_types::PanePlaceRequest;

use super::app_api::floater_place;
use super::*;
use crate::backend::obj::{Block, Window};
use crate::backend::rpc_types::{CommandPaneOpenData, PaneOpenResult};
use crate::backend::service::WebCallType;

fn refuse(status: StatusCode, text: impl Into<String>) -> Response {
    (status, Json(json!({ "error": text.into() }))).into_response()
}

/// The tab and workspace a block is in now.
async fn home_of(state: &AppState, block_id: &str) -> Option<(String, String)> {
    let s = state.srv_state.lock().await;
    let tab = s.blocks.get(block_id)?.tab_id.clone();
    let ws = s.tabs.get(&tab)?.workspace_id.clone();
    Some((tab, ws))
}

/// The redock's direction code for a side of the caller's pane (`layout_helpers::queue_target_layout_split`).
pub(crate) fn split_code(split: &str) -> Option<u8> {
    match split {
        "up" => Some(0),
        "right" => Some(1),
        "down" => Some(2),
        "left" => Some(3),
        _ => None,
    }
}

/// What each window records of its panes whose Editor holds unsaved text (`editor-unsaved-publish.ts`).
const UNSAVED_PANES_META: &str = "window:unsavedpanes";

/// Why an agent may not move the Editor pane `block_id` out of its window, or none. Unsaved text lives only in that
/// window's page, and the window that takes the pane builds the Editor again from what is saved. A window that has not
/// said is taken to hold some.
async fn unsaved_refusal(state: &AppState, block_id: &str) -> Option<(StatusCode, String)> {
    let block = state.mstore.get::<Block>(block_id).ok().flatten()?;
    if crate::backend::obj::meta_get_string(&block.meta, "view", "") != "editor" {
        return None;
    }
    let window = super::pane_place::window_of(state, block_id).await.and_then(|id| state.mstore.get::<Window>(&id).ok().flatten());
    let text = match window.as_ref().and_then(|w| w.meta.get(UNSAVED_PANES_META)).and_then(|v| v.as_array()) {
        None => format!("UNSAVED_UNKNOWN: no open window can say whether {block_id} holds unsaved text, so it stays where it is"),
        Some(panes) if panes.iter().any(|p| p.as_str() == Some(block_id)) => format!(
            "UNSAVED: {block_id} holds text that is not saved, and moving it would drop that text. Ask the person to save it, then try again"
        ),
        Some(_) => return None,
    };
    Some((StatusCode::CONFLICT, text))
}

fn service_call(method: &str, args: Vec<serde_json::Value>) -> WebCallType {
    WebCallType { service: "block".to_string(), method: method.to_string(), uicontext: None, args }
}

/// Redock the floating pane `target` (in `src`, a tab and its workspace) into `tgt`: beside `beside`'s pane on its
/// side code, or, with none, where it was torn from when that place can still be found. The pane is no floater after.
/// This is an agent's move, not the person's, so the layout's focus stays where it is.
async fn redock_into(
    state: &AppState,
    target: &str,
    src: (&str, &str),
    tgt: (&str, &str),
    beside: Option<(&str, u8)>,
) -> Result<serde_json::Value, String> {
    // [block, source tab, source workspace, target tab, target workspace, beside block, side, as tab, members, active, to origin, quiet]
    let call = service_call(
        "RedockFloatingPane",
        vec![
            json!(target),
            json!(src.0),
            json!(src.1),
            json!(tgt.0),
            json!(tgt.1),
            beside.map_or(serde_json::Value::Null, |(b, _)| json!(b)),
            beside.map_or(serde_json::Value::Null, |(_, c)| json!(c)),
            json!(false),
            json!(null),
            json!(null),
            json!(beside.is_none()),
            json!(true),
        ],
    );
    let ret = crate::server::service::handle_redock_floating_pane(state, &call).await;
    if let Some(e) = ret.error {
        return Err(e);
    }
    super::pane_openers::set_floating(target, false);
    Ok(ret.data.unwrap_or_default())
}

/// Put a pane back where it was torn from when the window would not open its floater. Says where it ended up.
async fn undo_float(state: &AppState, target: &str, floater_ws: &str, home: (&str, &str)) -> &'static str {
    let docked = match home_of(state, target).await {
        Some((tab, ws)) => redock_into(state, target, (&tab, &ws), home, None).await.map(|_| ()),
        None => Err("it is no longer in a tab".to_string()),
    };
    if let Err(e) = docked {
        tracing::warn!(pane = %target, "float: the pane could not be docked again: {e}");
        return "and it could not be docked again";
    }
    super::app_api::pane::delete_floater_workspace(state, floater_ws).await;
    "the pane stays docked"
}

/// A Stop of the agent `agent_uid`: each floating pane it opened is docked into the tab `home_block` (its own pane)
/// is in, where it was torn from when that place can still be found. Nothing is closed. Returns how many were docked.
pub(crate) async fn dock_all(state: &AppState, agent_uid: &str, home_block: &str) -> usize {
    let Some((tgt_tab, tgt_ws)) = home_of(state, home_block).await else { return 0 };
    let mut docked = 0;
    for pane in floater_place::live_floaters(state, agent_uid).await {
        let Some((src_tab, src_ws)) = home_of(state, &pane).await else { continue };
        if src_tab == tgt_tab {
            continue;
        }
        if let Some((_, why)) = unsaved_refusal(state, &pane).await {
            tracing::info!(pane = %pane, "agent stop: a floating pane stays floating: {why}");
            continue;
        }
        match redock_into(state, &pane, (&src_tab, &src_ws), (&tgt_tab, &tgt_ws), None).await {
            Ok(_) => docked += 1,
            Err(e) => tracing::warn!(pane = %pane, "agent stop: a floating pane could not be docked: {e}"),
        }
    }
    docked
}

/// `dock`: a floating pane the caller opened goes back into the caller's own tab, beside the caller's pane on the
/// side `split` names, or where it was torn from when that place can still be found. The window closes with its
/// last pane.
pub(super) async fn dock(state: &AppState, agent: &str, req: &PanePlaceRequest) -> Response {
    let p = &req.place;
    if p.width.is_some() || p.height.is_some() || p.spot.is_some() || p.x.is_some() || p.y.is_some() {
        return refuse(StatusCode::BAD_REQUEST, "INVALID_ARG: dock takes no size or place: it takes split (right, left, down, up) to say which side of your pane, or nothing");
    }
    let target = req.target_id.as_str();
    if let Some((status, text)) = super::pane_place::placement_refusal(agent, target) {
        return refuse(status, text);
    }
    if !super::pane_openers::is_floating(target) {
        return refuse(StatusCode::CONFLICT, format!("NOT_FLOATING: {target} is already docked in a tab"));
    }
    let split = match req.split.as_deref().filter(|s| !s.is_empty()) {
        None => None,
        Some(s) => match split_code(s) {
            Some(code) => Some(code),
            None => return refuse(StatusCode::BAD_REQUEST, format!("INVALID_ARG: split {s:?} is not one of right, left, down, up")),
        },
    };
    let Some(own) = req.block_id.as_deref().filter(|b| !b.is_empty()) else {
        return refuse(StatusCode::BAD_REQUEST, "MISSING_ARG: dock puts the pane in your own tab, and your own pane is not known here");
    };
    let (Some((src_tab, src_ws)), Some((tgt_tab, tgt_ws))) = (home_of(state, target).await, home_of(state, own).await) else {
        return refuse(StatusCode::NOT_FOUND, format!("that pane is gone: {target} or your own pane is no longer in a tab"));
    };
    if src_tab == tgt_tab {
        return refuse(StatusCode::CONFLICT, format!("NOT_FLOATING: {target} is already in your tab"));
    }
    if let Some((status, text)) = unsaved_refusal(state, target).await {
        return refuse(status, text);
    }
    let beside = split.map(|c| (own, c));
    let ret = match redock_into(state, target, (&src_tab, &src_ws), (&tgt_tab, &tgt_ws), beside).await {
        Ok(data) => data,
        Err(e) => return refuse(StatusCode::BAD_GATEWAY, format!("the pane could not be docked: {e}")),
    };
    let at = ret.get("placed").cloned().unwrap_or(json!(null));
    // With no side named the pane goes back where it was torn from, which need not be the caller's tab.
    let landed = home_of(state, target).await.map_or(tgt_tab, |(tab, _)| tab);
    (StatusCode::OK, Json(json!({ "pane": target, "docked": true, "tab_id": landed, "placed_by": at }))).into_response()
}

/// Whether a window shows the workspace `ws_id`.
async fn has_window(state: &AppState, ws_id: &str) -> bool {
    state.srv_state.lock().await.windows.values().any(|w| w.workspace_id == ws_id)
}

/// `float`: a docked pane the caller opened gets a window of its own, placed as an open's `floating` places one
/// (the same size, spot, x and y; none gives the default, a browser's 1040 x 760 flush right).
pub(super) async fn float(state: &AppState, agent: &str, req: &PanePlaceRequest) -> Response {
    match float_pane(state, agent, req.block_id.as_deref(), &req.target_id, &req.place).await {
        Ok(body) => (StatusCode::OK, Json(body)).into_response(),
        Err((status, text)) => refuse(status, text),
    }
}

/// Float the docked pane `target`, which `agent` opened: the answer of a `float` call, or the status and text it is
/// refused with. A browser's page is made again in the new window, so it reloads at its address.
pub(crate) async fn float_pane(
    state: &AppState,
    agent: &str,
    own: Option<&str>,
    target: &str,
    place: &agentmux_common::place_args::PlaceArgs,
) -> Result<serde_json::Value, (StatusCode, String)> {
    let mut cmd = CommandPaneOpenData {
        floating: Some(true),
        opener: Some(agent.to_string()),
        width: place.width.clone(),
        height: place.height.clone(),
        spot: place.spot.clone(),
        x: place.x,
        y: place.y,
        ..Default::default()
    };
    floater_place::check(&cmd).map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    if let Some(refusal) = super::pane_place::placement_refusal(agent, target) {
        return Err(refusal);
    }
    if super::pane_openers::is_floating(target) {
        return Err((StatusCode::CONFLICT, format!("NOT_DOCKED: {target} is already a floating window: use resize, move or place")));
    }
    let Some((src_tab, src_ws)) = home_of(state, target).await else {
        return Err((StatusCode::NOT_FOUND, format!("that pane is gone: {target} is no longer in a tab")));
    };
    if let Some(refusal) = unsaved_refusal(state, target).await {
        return Err(refusal);
    }
    let (ahead, slot) = floater_place::reserve(state, agent).await.map_err(|text| (StatusCode::TOO_MANY_REQUESTS, text))?;
    // The caller's window opens the floater, and the pane's own where the caller's is not known or has none. With
    // neither there is nothing to open it: the pane is left where it is instead of being torn off unseen.
    let own_ws = match own.filter(|b| !b.is_empty()) {
        Some(block) => home_of(state, block).await.map(|(_, ws)| ws),
        None => None,
    };
    let via_ws = match own_ws {
        Some(ws) if has_window(state, &ws).await => ws,
        _ if has_window(state, &src_ws).await => src_ws.clone(),
        _ => return Err((StatusCode::CONFLICT, format!("NO_WINDOW: no open window can show {target} floating; it stays in its tab"))),
    };
    super::deeplink_guard::check_place_rate(agent).map_err(|text| (StatusCode::TOO_MANY_REQUESTS, text))?;
    let view = state.mstore.get::<Block>(target).ok().flatten().map(|b| crate::backend::obj::meta_get_string(&b.meta, "view", "")).unwrap_or_default();
    if view == "browser" {
        cmd.floater_max_share = floater_place::browser_defaults(&mut cmd);
    }
    let call = service_call("TearOffBlock", vec![json!(target), json!(src_tab), json!(src_ws)]);
    let ret = crate::server::service::handle_tear_off_block(state, &call).await;
    if let Some(e) = ret.error {
        return Err((StatusCode::BAD_GATEWAY, format!("the pane could not be floated: {e}")));
    }
    if let Some(updates) = &ret.updates {
        // The tear-off's updates reach only a window that asked; the others learn of the new workspace here.
        state.event_bus.broadcast_mux_obj_updates(updates);
    }
    let Some(new_ws) = ret.data.as_ref().and_then(|d| d.as_str()).map(str::to_string) else {
        return Err((StatusCode::BAD_GATEWAY, "the pane could not be floated: no workspace was made for it".to_string()));
    };
    super::pane_openers::set_floating(target, true);
    // On the agent's record now, which the cap counts.
    drop(slot);
    let mut result = PaneOpenResult::docked(target.to_string(), String::new(), view, false);
    if let Err(why) = super::app_api::pane::announce_floater(state, &via_ws, &new_ws, &cmd, &mut result, ahead).await {
        let end = undo_float(state, target, &new_ws, (&src_tab, &src_ws)).await;
        return Err((StatusCode::BAD_GATEWAY, format!("the window could not open the floating pane ({why}); {end}")));
    }
    let mut body = json!({ "pane": target });
    if let Some(placed) = &result.placed {
        body["placed"] = json!(placed);
    }
    if result.queued {
        body["queued"] = json!(true);
    }
    Ok(body)
}

/// A browser handoff that asked for `floating: true`: the pane the person is asked to work in gets a window of its own
/// first, at a browser's default size and place (docs/specs/SPEC_AGENT_PANE_PLACEMENT_FLOATING_2026_11_22.md §4,
/// choice 1, opt in: the page is made again in the new window, so it reloads). `None` when the agent did not ask;
/// else `{ "floated": true }`, or `{ "floated": false, "why": ... }` when the pane stays where it is (it is not
/// the caller's, the cap of four, the rate limit, a popup window, a pane already waiting on the person): the handoff goes on either way and the banner shows there.
pub(crate) async fn float_for_handoff(state: &AppState, asked: Option<bool>, agent: Option<&str>, pane: &str, popup: bool) -> Option<serde_json::Value> {
    if asked != Some(true) {
        return None;
    }
    // Floating makes the page again, which would close a popup window and strand a banner the host could not show.
    let stays = if popup {
        Some("the handoff is for a popup window, which stays with its page")
    } else if super::browser_attention::waiting_on_user(pane).is_some() {
        Some("the pane is already waiting on the person")
    } else {
        None
    };
    if let Some(why) = stays {
        return Some(json!({ "floated": false, "why": why }));
    }
    let Some(agent) = agent else { return Some(json!({ "floated": false, "why": "only an agent known by its token floats a pane" })) };
    if super::pane_openers::opened_by(pane, agent) && super::pane_openers::is_floating(pane) {
        return Some(json!({ "floated": true }));
    }
    let own = super::app_api::agent_block::find_agent_block_by_uid(&state.mstore, agent).ok().flatten().map(|b| b.block.oid);
    Some(match float_pane(state, agent, own.as_deref(), pane, &Default::default()).await {
        Ok(_) => json!({ "floated": true }),
        Err((_, why)) => json!({ "floated": false, "why": why }),
    })
}

#[cfg(test)]
#[path = "pane_dock_tests.rs"]
mod tests;
