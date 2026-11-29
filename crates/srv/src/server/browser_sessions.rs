// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! An agent's background browser sessions: which browser panes it holds, and `show`, which turns a background
//! session into a floating pane the person sees (docs/specs/SPEC_BACKGROUND_BROWSER_SESSIONS_2026_11_28.md §4, §6).
//!
//! A background session is a browser pane in a floating window kept above every display (`app_api::floater_place`,
//! `pane_openers`). It is the agent's, as any pane it opened is: the opener record decides who may list and show it.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::Json;
use serde_json::{json, Value};

use crate::backend::obj::Block;
use crate::backend::rpc_types::CommandPaneOpenData;
use crate::server::app_api::floater_place;
use crate::server::ui_handlers::{err_response, verified_block_id};
use crate::server::AppState;

/// The agent a request is from: its token's uid, else the signed id (as `floater_place::for_browser` reads it).
fn agent_of(caller: Option<&crate::server::caller::Caller>, auth: &agentmux_common::api_types::UiAutomationAuth) -> String {
    caller.and_then(|c| c.uid()).map_or_else(|| auth.agent_id.clone(), str::to_string)
}

/// One pane of `list`: where it is and what it shows.
fn row(block_id: &str, block: &Block, floating: bool, background: bool) -> Value {
    let text = |key: &str| block.meta.get(key).and_then(Value::as_str).unwrap_or("").to_string();
    json!({ "pane": block_id, "url": text("url"), "title": text("frame:title"), "floating": floating, "background": background })
}

/// `POST /api/v1/ui/browser/list` — the browser panes the caller opened and still has: each pane's id, address and
/// title, whether it floats and whether it is a background session.
pub(crate) async fn handle_ui_browser_list(
    State(state): State<AppState>,
    caller: Option<axum::Extension<crate::server::caller::Caller>>,
    Json(req): Json<agentmux_common::browser_control_types::UiBrowserListRequest>,
) -> impl IntoResponse {
    if let Err(e) = verified_block_id(&state, caller.as_deref(), &req.auth) {
        return err_response(StatusCode::UNAUTHORIZED, e);
    }
    let agent = agent_of(caller.as_deref(), &req.auth);
    let mut panes = Vec::new();
    for (block_id, floating, background) in crate::server::pane_openers::opened_by_agent(&agent) {
        let Some(block) = state.mstore.get::<Block>(&block_id).ok().flatten() else { continue };
        if block.meta.get("view").and_then(Value::as_str) == Some("browser") {
            panes.push(row(&block_id, &block, floating, background));
        }
    }
    let background = panes.iter().filter(|p| p["background"] == json!(true)).count();
    let data = json!({ "panes": panes, "background": background, "background_limit": floater_place::MAX_BACKGROUND_PER_AGENT });
    (StatusCode::OK, Json(json!({ "ok": true, "data": data }))).into_response()
}

/// The refusal for a pane that is not the caller's background session, or none.
fn not_background(agent: &str, pane: &str) -> Option<(StatusCode, String)> {
    if !crate::server::pane_openers::opened_by(pane, agent) {
        return Some((StatusCode::FORBIDDEN, crate::server::pane_place::NOT_YOURS.to_string()));
    }
    (!crate::server::pane_openers::is_background(pane))
        .then(|| (StatusCode::CONFLICT, format!("NOT_BACKGROUND: {pane} is not a background session: it is already a pane the person sees")))
}

/// Make the caller's background session `pane` a floating pane the person sees, on the right of the work area, at the size
/// it has. It counts as a floating pane from then on, so it is refused when the caller already has the most of those.
pub(crate) async fn show(state: &AppState, agent: &str, pane: &str) -> Result<Value, (StatusCode, String)> {
    if let Some(refusal) = not_background(agent, pane) {
        return Err(refusal);
    }
    let open = floater_place::live_floaters(state, agent).await;
    if open.len() >= floater_place::MAX_FLOATERS {
        return Err((StatusCode::TOO_MANY_REQUESTS, floater_place::limit_text(&open)));
    }
    crate::server::deeplink_guard::check_place_rate(agent).map_err(|text| (StatusCode::TOO_MANY_REQUESTS, text))?;
    let Some(win) = crate::server::pane_place::window_of(state, pane).await else {
        return Err((StatusCode::CONFLICT, format!("NOT_FLOATING: the window of {pane} is not open (the person may have closed it)")));
    };
    let cmd = CommandPaneOpenData { floating: Some(true), spot: Some("right".to_string()), ..Default::default() };
    match crate::server::pane_place::ask(state, win, pane, Some("size"), Some(&cmd), floater_place::WAIT).await {
        Ok(placed) => {
            crate::server::pane_openers::clear_background(pane);
            Ok(json!({ "pane": pane, "placed": placed }))
        }
        Err(crate::server::pane_place::Asked::Failed(why)) => Err((StatusCode::BAD_GATEWAY, format!("the window could not show it: {why}"))),
        Err(crate::server::pane_place::Asked::NoAnswer) => {
            Err((StatusCode::GATEWAY_TIMEOUT, "NO_ANSWER: the session's window did not answer (it may still be starting): try again".to_string()))
        }
    }
}

/// What a hand-off does about where its pane is: a background session is shown first (the person is asked to work in a
/// page they can see), and the hand-off is refused when it cannot be, since its banner would wait on a window above every
/// display. Any other pane is as `float_for_handoff` says.
pub(crate) async fn handoff_float(state: &AppState, asked: Option<bool>, agent: Option<&str>, pane: &str, popup: bool) -> Result<Option<Value>, String> {
    let (Some(agent), true) = (agent, crate::server::pane_openers::is_background(pane)) else {
        return Ok(crate::server::pane_dock::float_for_handoff(state, asked, agent, pane, popup).await);
    };
    match show(state, agent, pane).await {
        Ok(_) => Ok(Some(json!({ "floated": true, "shown": true }))),
        Err((_, why)) => Err(format!("this pane is a background session no screen shows, and it could not be shown for the hand-off: {why}")),
    }
}

/// `POST /api/v1/ui/browser/show` — show a background session.
pub(crate) async fn handle_ui_browser_show(
    State(state): State<AppState>,
    caller: Option<axum::Extension<crate::server::caller::Caller>>,
    Json(req): Json<agentmux_common::browser_control_types::UiBrowserShowRequest>,
) -> impl IntoResponse {
    if let Err(e) = verified_block_id(&state, caller.as_deref(), &req.auth) {
        return err_response(StatusCode::UNAUTHORIZED, e);
    }
    let agent = agent_of(caller.as_deref(), &req.auth);
    tracing::info!(agent_id = %agent, pane = %req.pane, "[ui-automation] browser show (background session)");
    match show(&state, &agent, &req.pane).await {
        Ok(data) => (StatusCode::OK, Json(json!({ "ok": true, "data": data }))).into_response(),
        Err((code, e)) => err_response(code, e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pane_that_is_not_the_callers_background_session_is_refused_with_its_reason() {
        crate::server::pane_openers::record_background("bs-1", "alice");
        crate::server::pane_openers::record("bs-2", "alice", true);
        assert!(not_background("alice", "bs-1").is_none());
        assert_eq!(not_background("bob", "bs-1").map(|r| r.0), Some(StatusCode::FORBIDDEN));
        let shown = not_background("alice", "bs-2").expect("a pane the person sees is not a session");
        assert_eq!(shown.0, StatusCode::CONFLICT);
        assert!(shown.1.starts_with("NOT_BACKGROUND"), "{}", shown.1);
        crate::server::pane_openers::forget("bs-1");
        crate::server::pane_openers::forget("bs-2");
    }

    #[test]
    fn the_caps_name_who_holds_the_sessions() {
        let two = vec!["a".to_string(), "b".to_string()];
        assert!(floater_place::background_limit(&two, 2).expect("two is the most").starts_with("BACKGROUND_LIMIT: you hold 2"));
        assert!(floater_place::background_limit(&two[..1], 6).expect("six is the most").contains("on this machine"));
        assert!(floater_place::background_limit(&two[..1], 5).is_none());
    }
}
