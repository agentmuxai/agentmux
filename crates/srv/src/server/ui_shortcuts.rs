// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Agent-facing shortcuts (`ListShortcuts` / `RunCommand` / `PressKeys`, and `UI` `bind` / `reset`),
//! docs/specs/PLAN_SHORTCUTS_VERIFIED_AND_APP_API_2026_10_10.md §4. Same
//! identity model as the rest of `ui_handlers`: the caller's own pane is
//! derived from its verified identity, never taken from the request.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::Json;
use serde_json::json;

use agentmux_common::api_types::{UiPressKeysRequest, UiResetShortcutsRequest, UiRunCommandRequest, UiSetShortcutRequest, UiShortcutsListRequest};

use super::ui_handlers::{err_response, proxy_data, target_block_id};
use super::AppState;

// Each acts in the window that holds the caller's own pane (owner decision §8.1): the
// host resolves that window from the verified block and calls the page's
// `window.__agentmux_shortcuts` (frontend keybindings/app-api.ts), which
// reveals `target` (a pane in that window, in any tab) before acting on it.

/// Commands no agent may run: agents are first-class owners, so only what
/// has no protection. A permanent delete can't be undone. The frontend
/// refuses it too, and PressKeys of any key bound to it.
fn refused_command(command: &str) -> Option<&'static str> {
    match command {
        "files:deletePermanently" => Some("it can't be undone"),
        // The person's emergency stop on agent browsing: not for an agent to turn off, or to turn on and lock itself out.
        "browser:pauseAll" | "browser:resumeAll" => Some("only the user pauses or resumes all agent browsing"),
        _ => None,
    }
}

/// The pane a command or key press acts on: the caller's own pane (`own`) when `requested` is
/// absent or names it, else the pane `other` accepts (a browser pane it opened), else the
/// refusal. A command is the person's own action as far as the app can tell, so an agent
/// never runs one against the focused pane (which may be another agent's, or theirs) or any
/// pane it doesn't drive.
fn shortcut_target(
    own: &str,
    requested: Option<&str>,
    other: impl FnOnce(&str) -> Result<String, (StatusCode, String)>,
) -> Result<String, (StatusCode, String)> {
    match requested.map(str::trim).filter(|t| !t.is_empty()) {
        None => Ok(own.to_string()),
        Some(t) if t == own => Ok(own.to_string()),
        Some(t) => other(t),
    }
}

/// `POST /api/v1/ui/shortcuts/list` — backs `ListShortcuts`.
pub(crate) async fn handle_ui_shortcuts_list(
    State(state): State<AppState>,
    caller: Option<axum::Extension<crate::server::caller::Caller>>,
    Json(req): Json<UiShortcutsListRequest>,
) -> impl IntoResponse {
    let block_id = match target_block_id(&state, caller.as_deref(), &req.auth, None) {
        Ok(b) => b,
        Err((code, e)) => return err_response(code, e),
    };
    proxy_data(&state, "list_shortcuts", json!({ "block_id": block_id }), std::time::Duration::from_secs(10)).await
}

/// `POST /api/v1/ui/shortcuts/run` — backs `RunCommand`.
pub(crate) async fn handle_ui_run_command(
    State(state): State<AppState>,
    caller: Option<axum::Extension<crate::server::caller::Caller>>,
    Json(req): Json<UiRunCommandRequest>,
) -> impl IntoResponse {
    let block_id = match target_block_id(&state, caller.as_deref(), &req.auth, None) {
        Ok(b) => b,
        Err((code, e)) => return err_response(code, e),
    };
    if let Some(why) = refused_command(&req.command) {
        return err_response(StatusCode::FORBIDDEN, format!("{} is not available to agents: {why}", req.command));
    }
    if req.command == "pane:close" {
        return close_pane(&state, &req).await;
    }
    let target = match shortcut_target(&block_id, req.target.as_deref(), |t| {
        target_block_id(&state, caller.as_deref(), &req.auth, Some(t))
    }) {
        Ok(t) => t,
        Err((code, e)) => return err_response(code, e),
    };
    tracing::info!(agent_id = %req.auth.agent_id, block_id = %block_id, command = %req.command, "[ui-automation] run command");
    proxy_data(
        &state,
        "run_command",
        json!({ "block_id": block_id, "command": req.command, "target": target }),
        std::time::Duration::from_secs(10),
    )
    .await
}

/// `POST /api/v1/ui/shortcuts/press` — backs `PressKeys`.
pub(crate) async fn handle_ui_press_keys(
    State(state): State<AppState>,
    caller: Option<axum::Extension<crate::server::caller::Caller>>,
    Json(req): Json<UiPressKeysRequest>,
) -> impl IntoResponse {
    let block_id = match target_block_id(&state, caller.as_deref(), &req.auth, None) {
        Ok(b) => b,
        Err((code, e)) => return err_response(code, e),
    };
    let target = match shortcut_target(&block_id, req.target.as_deref(), |t| {
        target_block_id(&state, caller.as_deref(), &req.auth, Some(t))
    }) {
        Ok(t) => t,
        Err((code, e)) => return err_response(code, e),
    };
    tracing::info!(agent_id = %req.auth.agent_id, block_id = %block_id, keys = %req.keys, "[ui-automation] press keys");
    proxy_data(
        &state,
        "press_keys",
        json!({ "block_id": block_id, "keys": req.keys, "target": target }),
        std::time::Duration::from_secs(10),
    )
    .await
}

/// What the person calls the agent: the name it was given, not the lowercase id it signs its requests with. The id
/// stands in for an agent the registry does not know.
pub(crate) fn agent_name(agent_id: &str) -> String {
    name_or_id(crate::server::native_memory_handlers::find_active_registry_record_by_slug(agent_id).map(|r| r.data.instance_name), agent_id)
}

fn name_or_id(name: Option<String>, agent_id: &str) -> String {
    name.map(|n| n.trim().to_string()).filter(|n| !n.is_empty()).unwrap_or_else(|| agent_id.to_string())
}

/// The most keys, and the longest key or `when`, a request may carry: a command has a handful of keys.
const MAX_BINDINGS: usize = 8;
const MAX_KEY_LEN: usize = 64;
const MAX_WHEN_LEN: usize = 200;

/// `POST /api/v1/ui/shortcuts/set` — backs `UI` action `bind`. The page applies the same edit the Settings view
/// makes and refuses what an agent may not do (a key another command has, a key the system takes); the person is
/// told and can undo it.
pub(crate) async fn handle_ui_set_shortcut(
    State(state): State<AppState>,
    caller: Option<axum::Extension<crate::server::caller::Caller>>,
    Json(req): Json<UiSetShortcutRequest>,
) -> impl IntoResponse {
    let block_id = match target_block_id(&state, caller.as_deref(), &req.auth, None) {
        Ok(b) => b,
        Err((code, e)) => return err_response(code, e),
    };
    if let Some(why) = refused_command(&req.command) {
        return err_response(StatusCode::FORBIDDEN, format!("{} is not available to agents: {why}", req.command));
    }
    if req.command.trim().is_empty() {
        return err_response(StatusCode::BAD_REQUEST, "`command` is required: a command id from `shortcuts`".to_string());
    }
    if req.bindings.len() > MAX_BINDINGS || req.bindings.iter().any(|k| k.len() > MAX_KEY_LEN) || req.when.as_deref().is_some_and(|w| w.len() > MAX_WHEN_LEN) {
        return err_response(StatusCode::BAD_REQUEST, format!("at most {MAX_BINDINGS} keys of {MAX_KEY_LEN} characters, and a `when` of {MAX_WHEN_LEN}"));
    }
    tracing::info!(agent_id = %req.auth.agent_id, block_id = %block_id, command = %req.command, keys = ?req.bindings, "[ui-automation] set shortcut");
    proxy_data(
        &state,
        "set_shortcut",
        json!({ "block_id": block_id, "command": req.command, "bindings": req.bindings, "when": req.when, "agent": agent_name(&req.auth.agent_id) }),
        std::time::Duration::from_secs(10),
    )
    .await
}

/// `POST /api/v1/ui/shortcuts/reset` — backs `UI` action `reset`.
pub(crate) async fn handle_ui_reset_shortcuts(
    State(state): State<AppState>,
    caller: Option<axum::Extension<crate::server::caller::Caller>>,
    Json(req): Json<UiResetShortcutsRequest>,
) -> impl IntoResponse {
    let block_id = match target_block_id(&state, caller.as_deref(), &req.auth, None) {
        Ok(b) => b,
        Err((code, e)) => return err_response(code, e),
    };
    let command = req.command.as_deref().map(str::trim).filter(|c| !c.is_empty());
    if command.is_none() && !req.all {
        return err_response(StatusCode::BAD_REQUEST, "give `command`, or `all: true` to put every shortcut back on its default".to_string());
    }
    if let Some((command, why)) = command.and_then(|c| refused_command(c).map(|why| (c, why))) {
        return err_response(StatusCode::FORBIDDEN, format!("{command} is not available to agents: {why}"));
    }
    tracing::info!(agent_id = %req.auth.agent_id, block_id = %block_id, command = ?command, all = req.all, "[ui-automation] reset shortcuts");
    proxy_data(
        &state,
        "reset_shortcuts",
        json!({ "block_id": block_id, "command": command, "all": req.all, "agent": agent_name(&req.auth.agent_id) }),
        std::time::Duration::from_secs(10),
    )
    .await
}

/// RunCommand `pane:close`: the pane named by `target`, closed the way
/// ClosePane closes it (`app_api::pane::close_pane_as`): it waits 30 s for
/// its user to keep it, and the answer says so. The key itself closes the
/// focused pane at once, with no undo, so the page never runs it for MuxAPI.
async fn close_pane(state: &AppState, req: &UiRunCommandRequest) -> axum::response::Response {
    let Some(target) = req.target.as_deref().map(str::trim).filter(|t| !t.is_empty()) else {
        return err_response(
            StatusCode::BAD_REQUEST,
            format!("pane:close needs `target`, the pane to close (the user gets {} seconds to keep it)", crate::sagas::pending_shutdown::OVERRIDE_WINDOW.as_secs()),
        );
    };
    let (code, body) = crate::server::app_api::pane::close_pane_as(
        state,
        &req.auth.agent_id,
        target,
        Some("UI command pane:close"),
        "UI command",
    )
    .await;
    match code {
        StatusCode::OK => Json(json!({ "ok": true, "data": { "ran": true, "closed": body } })).into_response(),
        StatusCode::ACCEPTED => Json(json!({ "ok": true, "data": {
            "ran": false,
            "pending": body,
            "reason": format!("its user has {} seconds to keep it, and it closes after that unless they do", crate::sagas::pending_shutdown::OVERRIDE_WINDOW.as_secs()),
        } }))
        .into_response(),
        _ => err_response(code, body.get("error").and_then(|e| e.as_str()).unwrap_or("close failed").to_string()),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_person_is_told_the_agents_name_and_falls_back_to_its_id() {
        assert_eq!(super::name_or_id(Some("Opaz".into()), "opaz"), "Opaz");
        assert_eq!(super::name_or_id(Some(" Loap-3 ".into()), "loap-loap-2-loap-3"), "Loap-3");
        assert_eq!(super::name_or_id(Some("".into()), "opaz"), "opaz");
        assert_eq!(super::name_or_id(None, "opaz"), "opaz");
    }

    use super::{refused_command, shortcut_target};
    use axum::http::StatusCode;

    #[test]
    fn refuses_only_the_commands_the_owner_ruled_out() {
        assert!(refused_command("files:deletePermanently").is_some());
        // The person's emergency stop on agent browsing is theirs to turn on and off.
        assert!(refused_command("browser:pauseAll").is_some());
        assert!(refused_command("browser:resumeAll").is_some());
        assert!(refused_command("pane:close").is_none(), "pane:close goes through ClosePane's undo");
        for allowed in ["tab:close", "split:right", "pane:replaceWithLauncher", "files:trash"] {
            assert!(refused_command(allowed).is_none(), "{allowed} keeps its own confirmation or undo");
        }
    }

    /// A command or key press acts on the caller's own pane unless it names a pane it drives:
    /// never the focused pane, which may be another agent's or the user's.
    #[test]
    fn a_shortcut_acts_on_the_callers_own_pane_or_one_it_drives() {
        let refuse = |_: &str| -> Result<String, (StatusCode, String)> { Err((StatusCode::FORBIDDEN, "not yours".into())) };
        let accept = |t: &str| -> Result<String, (StatusCode, String)> { Ok(t.to_string()) };
        // No target: its own pane, not whatever is focused.
        assert_eq!(shortcut_target("mine", None, refuse).unwrap(), "mine");
        assert_eq!(shortcut_target("mine", Some(""), refuse).unwrap(), "mine");
        assert_eq!(shortcut_target("mine", Some("  "), refuse).unwrap(), "mine");
        // Its own pane by name needs no further check.
        assert_eq!(shortcut_target("mine", Some("mine"), refuse).unwrap(), "mine");
        // Another pane goes through the ownership check, whose answer stands.
        assert_eq!(shortcut_target("mine", Some(" theirs "), accept).unwrap(), "theirs");
        let (code, why) = shortcut_target("mine", Some("theirs"), refuse).unwrap_err();
        assert_eq!((code, why.as_str()), (StatusCode::FORBIDDEN, "not yours"));
    }
}
