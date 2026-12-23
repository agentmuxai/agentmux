// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `POST /api/v1/host/browser_popup`: the host reports a popup a browser pane's page opened, and srv
//! opens it as a pane or refuses it. The rules for who may drive it live in `ui_handlers`.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::Json;
use serde_json::json;

use super::ui_handlers::{chain_root, err_response, from_host, opener_allows, owning_agent};
use super::AppState;

/// Give the popup pane `popup` to `agent` (the opener's owner, if any), if the
/// opener is still that agent's; if the person took it over meanwhile, clear
/// the owner `popup` was created with. Returns who drives the popup.
fn record_popup_owner(state: &AppState, opener: &str, popup: &str, agent: Option<String>) -> Option<String> {
    let agent = agent?;
    let still = state
        .mstore
        .get::<crate::backend::obj::Block>(opener)
        .ok()
        .flatten()
        .and_then(|b| owning_agent(&b, opener))
        .is_some_and(|a| a.eq_ignore_ascii_case(&agent));
    if still {
        crate::server::browser_owner::record(popup, &agent);
        return Some(agent);
    }
    let mut clear = crate::backend::obj::MetaMapType::new();
    clear.insert(crate::server::browser_owner::OWNER_META_KEY.to_string(), serde_json::Value::Null);
    if let Err(e) = crate::server::http_shell::broadcast_meta_update(state, popup, &clear) {
        tracing::warn!(pane = %popup, error = %e, "[browser-popup] couldn't clear the popup's owner");
    }
    None
}

/// What the host reported about a popup.
struct PopupAsk {
    opener: String,
    url: String,
    opener_url: String,
    as_window: bool,
    user_gesture: bool,
}

impl PopupAsk {
    fn of(body: &serde_json::Value) -> Self {
        let s = |k: &str| body.get(k).and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
        Self {
            opener: s("opener"),
            url: s("url"),
            opener_url: s("opener_url"),
            as_window: s("asked") == "window",
            user_gesture: body.get("user_gesture").and_then(|v| v.as_bool()).unwrap_or(false),
        }
    }
}

/// A popup srv will open: the pane that opened it, who drives it, and its slot under the cap.
struct PopupAdmitted {
    block: crate::backend::obj::Block,
    by_person: bool,
    /// The agent that drives the popup; none when the person's click opened it.
    drive: Option<String>,
    reservation: crate::server::browser_popup::Reservation,
}

fn popup_refused(reason: &str) -> axum::response::Response {
    (StatusCode::OK, Json(json!({ "ok": true, "data": { "admitted": false, "reason": reason } }))).into_response()
}

/// Checks before a popup opens as a pane: its opener is a browser pane, the site limits allow it, and it
/// fits under the cap. The count and the slot are taken together: two popups reported at once can't both
/// fit. The slot is given back if the pane doesn't open.
fn admit_popup(state: &AppState, ask: &PopupAsk) -> Result<PopupAdmitted, axum::response::Response> {
    use crate::server::browser_popup as popup;
    let PopupAsk { opener, url, opener_url, user_gesture, .. } = ask;
    let block = match state.mstore.get::<crate::backend::obj::Block>(opener) {
        Ok(Some(b)) => b,
        Ok(None) => return Err(popup_refused("the pane that opened it is gone")),
        Err(e) => return Err(err_response(StatusCode::INTERNAL_SERVER_ERROR, format!("load pane {opener:?}: {e}"))),
    };
    if block.meta.get("view").and_then(|v| v.as_str()) != Some("browser") {
        return Err(popup_refused("it was not opened by a browser pane"));
    }
    // The opener's owner, if the whole chain above it (when the opener is a
    // popup pane itself) is still that agent's: a popup from a popup of a pane
    // the person took over belongs to nobody.
    let owner = owning_agent(&block, opener).filter(|agent| opener_allows(state, Some(&block), agent, opener).is_ok());
    // The person's own click, while the agent has been quiet on the pane, opens
    // the person's pane: no site limit and no agent (browser_agent_calls.rs).
    let by_person = crate::server::browser_agent_calls::person_clicked(opener, *user_gesture);
    let drive = owner.clone().filter(|_| !by_person);
    if !by_person {
        if let Some(why) = crate::server::browser_allowlist::refuse_popup(opener, url) {
            return Err(popup_refused(why));
        }
    }
    let root = chain_root(state, opener);
    let reservation = match popup::reserve(
        opener,
        &root,
        |id| matches!(state.mstore.get::<crate::backend::obj::Block>(id), Ok(Some(_))),
        |taken| popup::decide(url, opener_url, *user_gesture, owner.is_some(), taken),
    ) {
        Ok(r) => r,
        Err(r) => {
            tracing::info!(opener = %opener, url = %crate::server::browser_identity::address_for_log(state, opener, url), reason = r.reason(), "[browser-popup] not opened as a pane");
            return Err(popup_refused(r.reason()));
        }
    };
    Ok(PopupAdmitted { block, by_person, drive, reservation })
}

/// The pane the popup opens as, with the opener's identity, site limits and driver on it from the start.
fn popup_pane_command(ask: &PopupAsk, admitted: &PopupAdmitted, chain: Option<&[String]>) -> Result<crate::backend::rpc_types::CommandPaneOpenData, String> {
    let PopupAsk { opener, url, opener_url, as_window, .. } = ask;
    let mut cmd = crate::backend::rpc_types::CommandPaneOpenData {
        view: "browser".to_string(),
        file: None,
        url: Some(url.clone()),
        cwd: None,
        title: None,
        tab_id: None,
        split_direction: as_window.then(|| "right".to_string()),
        split_reference_block_id: as_window.then(|| opener.clone()),
        // The person clicked: show them the popup. An agent's popup opens
        // without taking the person's focus, like OpenBrowser.
        focus: Some(admitted.drive.is_none()),
        tree_expanded: None,
        floating: None,
        meta: None,
        skip_placement: None,
        stack_onto_block_id: (!as_window).then(|| opener.clone()),
        connection: None,
        auth: None,
        ..Default::default()
    };
    let mut meta = crate::server::app_api::pane::build_pane_meta(&cmd)?;
    crate::server::browser_popup::mark_popup_meta(&mut meta, opener, opener_url);
    crate::server::browser_identity::inherit(&mut meta, &admitted.block);
    // On the new pane from the start, so the host has it before the first load.
    crate::server::browser_allowlist::mirror(&mut meta, chain);
    if let Some(agent) = &admitted.drive {
        meta.extend(crate::server::browser_owner::driver_meta(agent));
    }
    cmd.meta = Some(meta);
    Ok(cmd)
}

/// `POST /api/v1/host/browser_popup` — a browser pane's page opened a popup
/// (docs/specs/SPEC_BROWSER_PANE_POPUPS_ADOPTED_2026_10_08.md). Only the host
/// calls it, from `on_before_popup`. Answers `{admitted: true, pane}` when
/// srv opened the popup as a pane tab (a window: beside its opener), or `{admitted: false,
/// reason}`, and the host opens it in the system browser as it always did.
pub(crate) async fn handle_host_browser_popup(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    Json(body): Json<serde_json::Value>,
) -> impl IntoResponse {
    if !from_host(&state, &headers).await {
        return err_response(StatusCode::FORBIDDEN, "only the AgentMux host can report a popup".to_string());
    }
    let ask = PopupAsk::of(&body);
    let admitted = match admit_popup(&state, &ask) {
        Ok(a) => a,
        Err(response) => return response,
    };
    let chain = crate::server::browser_allowlist::list_for(&ask.opener).filter(|_| !admitted.by_person);
    let cmd = match popup_pane_command(&ask, &admitted, chain.as_deref()) {
        Ok(cmd) => cmd,
        Err(e) => return err_response(StatusCode::BAD_REQUEST, e),
    };
    let result = match crate::server::app_api::open_pane(&state, cmd).await {
        Ok(r) => r,
        Err(e) => return err_response(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let joined = chain.and_then(|_| crate::server::browser_allowlist::join(&result.block_id, &ask.opener));
    // The opener's owner owns its popup, from srv's own record, never from the
    // page or a client. Checked again now the pane is open: the person may have
    // taken the opener over meanwhile, and then the agent gets neither.
    let owner = record_popup_owner(&state, &ask.opener, &result.block_id, admitted.drive);
    admitted.reservation.commit(&result.block_id);
    crate::server::browser_allowlist::settle_popup_pane(&state, &result.block_id, joined, owner.is_some()).await;
    tracing::info!(
        opener = %ask.opener, pane = %result.block_id, url = %crate::server::browser_identity::address_for_log(&state, &ask.opener, &ask.url), owner = ?owner,
        "[browser-popup] popup opened as a pane"
    );
    (
        StatusCode::OK,
        Json(json!({ "ok": true, "data": { "admitted": true, "pane": result.block_id } })),
    )
        .into_response()
}
