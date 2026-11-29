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
    bring_into_view(state, pane).await
}

/// Move the window of background session `pane` into the work area, on the right, keeping the size it has.
async fn bring_into_view(state: &AppState, pane: &str) -> Result<Value, (StatusCode, String)> {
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

/// The agent pane's meta key that lists its background sessions (pane ids), which the strip in the pane shows.
pub(crate) const META_SESSIONS: &str = "agent:bgsessions";

type Lists = std::collections::BTreeMap<String, Value>;

/// What `agent:bgsessions` was last set to on each agent pane, so a change is written once.
fn written() -> std::sync::MutexGuard<'static, Lists> {
    static WRITTEN: std::sync::OnceLock<std::sync::Mutex<Lists>> = std::sync::OnceLock::new();
    WRITTEN.get_or_init(Default::default).lock().unwrap_or_else(|p| p.into_inner())
}

/// What each agent pane's `agent:bgsessions` should be: the sessions it opened that are still background ones and still
/// there. A pane with none has no list.
fn wanted(by_block: std::collections::BTreeMap<String, Vec<String>>, exists: impl Fn(&str) -> bool) -> Lists {
    let lists = by_block.into_iter().map(|(from, panes)| (from, panes.into_iter().filter(|p| exists(p)).collect::<Vec<_>>()));
    lists.filter(|(_, live)| !live.is_empty()).map(|(from, live)| (from, json!(live))).collect()
}

/// Make each agent pane's `agent:bgsessions` say which background sessions it holds, writing only what changed. The first
/// call also clears a list a previous run left on a pane. Run whenever the sessions may have changed
/// (`browser_owner::changed`).
pub(crate) fn sync_strips(state: &AppState) {
    let mut written = written();
    if written.is_empty() {
        for b in state.mstore.get_all::<Block>().unwrap_or_default() {
            if let Some(v) = b.meta.get(META_SESSIONS).filter(|v| !v.is_null()) {
                written.insert(b.oid.clone(), v.clone());
            }
        }
    }
    let exists = |pane: &str| state.mstore.get::<Block>(pane).ok().flatten().is_some();
    let wanted = wanted(crate::server::pane_openers::background_by_block(), exists);
    let panes: std::collections::BTreeSet<String> = wanted.keys().chain(written.keys()).cloned().collect();
    for from in panes {
        let value = wanted.get(&from).cloned().unwrap_or(Value::Null);
        if written.get(&from).unwrap_or(&Value::Null) == &value {
            continue;
        }
        crate::server::prep::set_block_meta(state, &[from.as_str()], &[(META_SESSIONS, value.clone())]);
        match value.is_null() {
            true => written.remove(&from),
            false => written.insert(from, value),
        };
    }
}

/// `browser.session.show`: the person shows an agent's background session, from the strip in the agent's pane.
pub const COMMAND_BROWSER_SESSION_SHOW: &str = "browser.session.show";

/// Data for `browser.session.show`: the session's pane.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, Default, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandBrowserSessionShowData {
    pub pane: String,
}

/// The answer to `browser.session.show`.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, Default, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct BrowserSessionShowResult {
    pub shown: bool,
}

/// Register `browser.session.show`, accepted only from the proven AgentMux window: the person's own choice to see the
/// page, never an agent's.
pub fn register(engine: &std::sync::Arc<crate::backend::rpc::engine::WshRpcEngine>, state: &AppState) {
    let state = state.clone();
    engine.register_typed(COMMAND_BROWSER_SESSION_SHOW, move |cmd: CommandBrowserSessionShowData, ctx| {
        let state = state.clone();
        async move {
            ctx.operator_only("only the person can show an agent's background session")?;
            if !crate::server::pane_openers::is_background(&cmd.pane) {
                return Err(format!("NOT_BACKGROUND: {} is not a background session", cmd.pane));
            }
            bring_into_view(&state, &cmd.pane).await.map_err(|(_, why)| why)?;
            Ok(BrowserSessionShowResult { shown: true })
        }
    });
}

/// What a hand-off does about where its pane is: a background session is shown first (the person is asked to work in a
/// page they can see, whoever the caller is: it is the caller's hand-off to make), and the hand-off is refused when it
/// cannot be, since its banner would wait on a window above every display. Any other pane is as `float_for_handoff` says.
pub(crate) async fn handoff_float(state: &AppState, asked: Option<bool>, agent: Option<&str>, pane: &str, popup: bool) -> Result<Option<Value>, String> {
    if !crate::server::pane_openers::is_background(pane) {
        return Ok(crate::server::pane_dock::float_for_handoff(state, asked, agent, pane, popup).await);
    }
    match bring_into_view(state, pane).await {
        Ok(_) => Ok(Some(json!({ "floated": true, "shown": true }))),
        Err((_, why)) => Err(format!("this pane is a background session no screen shows, and it could not be shown for the hand-off: {why}")),
    }
}

/// A prompt for the person (an approval, a sign-in, a request for a value, a navigation to ask about) was raised in
/// `pane`: when it is a background session its window is above every display, so it is shown, and the prompt is where
/// the person can see it. Nothing else changes for a pane the person already sees.
pub(crate) fn reveal_for_prompt(state: &AppState, pane: &str) {
    if !crate::server::pane_openers::is_background(pane) {
        return;
    }
    let (state, pane) = (state.clone(), pane.to_string());
    tokio::spawn(async move {
        if let Err((_, why)) = bring_into_view(&state, &pane).await {
            tracing::warn!(pane = %pane, "[browser-sessions] a prompt waits in a background session that could not be shown: {why}");
        }
    });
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

    #[test]
    fn a_background_session_is_refused_where_its_window_cannot_be_kept_off_every_screen() {
        assert!(floater_place::background_refusal(true).is_none());
        let why = floater_place::background_refusal(false).expect("refused");
        assert!(why.starts_with("BACKGROUND_UNAVAILABLE") && why.contains("floating: true"), "{why}");
    }

    #[test]
    fn a_pane_lists_the_sessions_it_opened_that_still_exist() {
        let by_block = [("agent-1".to_string(), vec!["s1".to_string(), "gone".to_string()]), ("agent-2".to_string(), vec!["gone".to_string()])].into();
        let wanted = wanted(by_block, |pane| pane != "gone");
        assert_eq!(wanted.get("agent-1"), Some(&json!(["s1"])));
        assert!(!wanted.contains_key("agent-2"), "a pane with no session left has no list");
    }
}
