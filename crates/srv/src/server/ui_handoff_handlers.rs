// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The hand-off's own handlers, split out of `ui_handlers` (which held the
//! agent-facing UI automation routes): `POST /api/v1/ui/browser/handoff`
//! (the agent asks the person to do something in the page; the call waits
//! for Done or Cancel) and the host-relayed `POST /api/v1/host/browser_attention`
//! (the person's answer, relayed by the CEF host so no agent can answer its
//! own request — SPEC_AGENT_DRIVEN_BROWSER_PANES_2026_10_07.md §5.2, §5.4),
//! plus the host's popup-window reports. The helpers they use
//! (`target_block_id`, `banner_for`, `err_response`, `from_host`,
//! `owning_agent`) stay in `ui_handlers`.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::Json;
use serde_json::json;

use super::AppState;
use super::ui_handlers::{banner_for, err_response, from_host, opener_allows, owning_agent, target_block_id};
use crate::server::browser_actions::{note, How, Kind};

/// `POST /api/v1/ui/browser/handoff` — backs `BrowserHandoff` (spec §5.2):
/// a banner in the pane asks the user to do something the agent mustn't
/// (sign in, a CAPTCHA), and the call waits for their Done or Cancel. The
/// agent's tools on that pane are refused meanwhile (`target_block_id`).
pub(crate) async fn handle_ui_browser_handoff(
    State(state): State<AppState>,
    caller: Option<axum::Extension<crate::server::caller::Caller>>,
    Json(req): Json<agentmux_common::api_types::UiBrowserHandoffRequest>,
) -> impl IntoResponse {
    let block_id = match target_block_id(&state, caller.as_deref(), &req.auth, req.pane.as_deref()) {
        Ok(b) => b,
        Err((code, e)) => return err_response(code, e),
    };
    // A popup window's request shows on its opener's banner.
    let (banner_at, in_window) = banner_for(&block_id);
    // Only a browser pane shows the banner; anywhere else the request would
    // lock the agent's own tools with nothing for the user to click.
    let is_browser = state
        .mstore
        .get::<crate::backend::obj::Block>(&banner_at)
        .ok()
        .flatten()
        .is_some_and(|b| b.meta.get("view").and_then(|v| v.as_str()) == Some("browser"));
    if !is_browser {
        return err_response(
            StatusCode::BAD_REQUEST,
            "Browser's handoff action needs a browser pane: pass the `pane` its open action returned".to_string(),
        );
    }
    let reason = match crate::server::browser_handoff_reason::handoff_reason(req.reason.trim()) {
        Ok(r) => r,
        Err(why) => return err_response(StatusCode::BAD_REQUEST, why),
    };
    // Only the host relays the user's Done or Cancel (`/api/v1/host/browser_attention`).
    // With none connected nobody can answer: refuse now rather than hold the
    // agent's tools on this pane until the timeout.
    if let Err(e) = crate::server::app_api::connections::host_to_ask_user(&state).await {
        return err_response(StatusCode::SERVICE_UNAVAILABLE, e);
    }
    let minutes = req.timeout_minutes.unwrap_or(15).clamp(1, 60);
    let floated = match crate::server::browser_sessions::handoff_float(&state, req.floating, caller.as_ref().and_then(|c| c.0.uid()), &banner_at, in_window.is_some()).await { Ok(f) => f, Err(why) => return err_response(StatusCode::CONFLICT, why) };
    let watch = crate::server::browser_attached::Watch::begin(&state, &block_id).await;
    tracing::info!(agent_id = %req.auth.agent_id, block_id = %block_id, "[ui-automation] browser hand-off");
    let raised = match crate::server::browser_attention::raise(
        &state,
        &banner_at,
        &req.auth.agent_id,
        crate::server::browser_attention::Kind::Handoff,
        json!({ "reason": reason, "window": in_window }),
    ) {
        Ok(r) => r,
        Err(e) => return err_response(e.status(), e.to_string()),
    };
    let handoff_id = raised.id().to_string();
    // If this call ends before the person answers, the hand-off reads as abandoned.
    let tracked = crate::server::browser_handoffs::Tracked::start(&handoff_id, &block_id, &req.auth.agent_id);
    let (wait, started) = (std::time::Duration::from_secs(minutes * 60), std::time::Instant::now());
    // The person's answer if it comes soon; else "waiting", and the agent ends its turn (`browser_waiting`).
    let (settled, waiting) = match raised.settled_within(crate::server::browser_waiting::grace()).await {
        Ok(answered) => answered,
        Err(raised) => {
            let who = crate::server::browser_waiting::Handoff { agent: &req.auth.agent_id, block_id: &block_id, banner_at: &banner_at, reason: &reason, watch, float: floated.clone() };
            return crate::server::browser_waiting::detach_handoff(&state, who, raised, tracked, wait, started);
        }
    };
    let answer = settled.answer;
    drop(waiting);
    let open = started.elapsed();
    tracked.finish(crate::server::browser_handoffs::State::of_answer(answer));
    note(&block_id, &req.auth.agent_id, Kind::Handoff)
        .target(&reason)
        .how(How::from_answer(answer))
        .detail(&crate::server::browser_handoffs::ended_words(settled, open))
        .record(&state);
    let done = matches!(answer, crate::server::browser_attention::Answer::Yes | crate::server::browser_attention::Answer::YesAlways | crate::server::browser_attention::Answer::YesAsking);
    let attached = if done { Some(watch.sentence(&state, &block_id).await) } else { None };
    let answer = match answer {
        crate::server::browser_attention::Answer::Yes | crate::server::browser_attention::Answer::YesAlways | crate::server::browser_attention::Answer::YesAsking => "done",
        crate::server::browser_attention::Answer::Cancelled => "cancelled",
        crate::server::browser_attention::Answer::TimedOut => "timed_out",
    };
    (StatusCode::OK, Json(json!({ "ok": true, "data": { "answer": answer, "handoff_id": handoff_id, "open_secs": open.as_secs(), "handoff": settled.handoff.map(|f| json!({ "seconds": f.seconds, "changed": f.changed })), "attached": attached, "float": floated } }))).into_response()
}

/// `POST /api/v1/host/browser_attention` — the user's answer to a hand-off
/// or approval banner, relayed by the CEF host. Only the host can call it:
/// `X-Host-Token` must be the IPC token the host registered with
/// (`host_ipc.Register`), which agents never see; the instance auth key
/// alone, which every agent has, isn't enough.
pub(crate) async fn handle_host_browser_attention(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    Json(body): Json<serde_json::Value>,
) -> impl IntoResponse {
    if !from_host(&state, &headers).await {
        return err_response(StatusCode::FORBIDDEN, "only the AgentMux host can answer a pane's request".to_string());
    }
    let s = |k: &str| body.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
    let (block_id, id, decision) = (s("block_id"), s("id"), s("decision"));
    if decision == "give_back" {
        return crate::server::browser_retake::give_back(&state, &block_id);
    }
    let Some(answer) = crate::server::browser_attention::Answer::parse(&decision) else {
        return err_response(StatusCode::BAD_REQUEST, format!("unknown decision {decision:?}"));
    };
    // A hand-off's Done may carry how it was given (seconds since the card
    // appeared, whether the page changed): numbers and a flag only, only on
    // `done`, so the agent is told (spec §4). Anything else is ignored here
    // and refused by `resolve` if it is addressed to the wrong request.
    let handoff =
        (decision == "done").then(|| body.get("handoff_seconds").and_then(|v| v.as_u64()).zip(body.get("handoff_changed").and_then(|v| v.as_bool()))).flatten().map(|(seconds, changed)| {
            crate::server::browser_attention::HandoffFacts { seconds, changed }
        });
    match crate::server::browser_attention::resolve(&id, &block_id, answer, handoff) {
        Ok(()) => (StatusCode::OK, Json(json!({ "ok": true }))).into_response(),
        Err(e) => {
            // Nothing waits on that banner any more: take it down.
            crate::server::browser_attention::clear_stale(&state, &block_id, &id);
            err_response(StatusCode::NOT_FOUND, e)
        }
    }
}

/// `POST /api/v1/host/browser_popup_window` — the host created, navigated
/// or closed a popup window, or the person took a taken-over window back
/// from its opener's strip (a native window a browser pane's page opened;
/// SPEC_BROWSER_PANE_NATIVE_POPUPS_AGENT_DRIVEN_2026_10_08.md §4). Body
/// `{event: "opened"|"navigated"|"closed"|"take_back", popup, opener, url}`.
/// Only the host can call it. The window's owner is the opener's, from srv's
/// own record; the opener's popup-windows strip is kept current.
pub(crate) async fn handle_host_browser_popup_window(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    Json(body): Json<serde_json::Value>,
) -> impl IntoResponse {
    use crate::server::browser_popup as popup;
    if !from_host(&state, &headers).await {
        return err_response(StatusCode::FORBIDDEN, "only the AgentMux host can report a popup window".to_string());
    }
    let s = |k: &str| body.get(k).and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    let (event, id, opener, url) = (s("event"), s("popup"), s("opener"), s("url"));
    if !popup::is_window_id(&id) {
        return err_response(StatusCode::BAD_REQUEST, format!("not a popup window id: {id:?}"));
    }
    let touched = match event.as_str() {
        "opened" => {
            let block = match state.mstore.get::<crate::backend::obj::Block>(&opener) {
                Ok(Some(b)) if b.meta.get("view").and_then(|v| v.as_str()) == Some("browser") => b,
                // Not from a browser pane srv knows: nobody drives it.
                _ => return (StatusCode::OK, Json(json!({ "ok": true }))).into_response(),
            };
            let owner = owning_agent(&block, &opener)
                .filter(|agent| opener_allows(&state, Some(&block), agent, &opener).is_ok());
            tracing::info!(popup = %id, opener = %opener, url = %crate::server::browser_identity::address_for_log(&state, &opener, &url), owner = ?owner, "[browser-popup] popup window opened");
            popup::window_opened(&id, &opener, &url, owner);
            Some(opener)
        }
        "navigated" => popup::window_navigated(&id, &url),
        "closed" => {
            tracing::info!(popup = %id, "[browser-popup] popup window closed");
            popup::window_closed(&id)
        }
        // The person's strip Take back, relayed by the host: the revocation
        // path for a transferred window, which no pane take-over reaches.
        "take_back" => {
            tracing::info!(popup = %id, "[browser-popup] popup window taken back by the user");
            if popup::release_window(&id) { popup::window(&id).map(|w| w.opener) } else { None }
        }
        other => return err_response(StatusCode::BAD_REQUEST, format!("unknown event {other:?}")),
    };
    if let Some(opener) = touched {
        update_popup_windows_strip(&state, &opener);
    }
    (StatusCode::OK, Json(json!({ "ok": true }))).into_response()
}

/// Forget every popup window and clear every opener's strip. Called when the
/// host registers: after either side restarts, the windows srv knew of are
/// gone or no longer known, and the strip, which is saved with the pane, must
/// not keep listing them.
pub(crate) fn reset_popup_windows(state: &AppState) {
    use crate::server::browser_popup as popup;
    // The windows opened from this srv's panes (in a test, other srvs share
    // the record).
    popup::clear_windows(|opener| matches!(state.mstore.get::<crate::backend::obj::Block>(opener), Ok(Some(_))));
    let blocks = match state.mstore.get_all::<crate::backend::obj::Block>() {
        Ok(b) => b,
        Err(e) => {
            tracing::warn!(error = %e, "[browser-popup] couldn't list panes to clear popup-window strips");
            return;
        }
    };
    for b in blocks.into_iter().filter(|b| b.meta.get(popup::POPUP_WINDOWS_META_KEY).is_some_and(|v| !v.is_null())) {
        let mut meta = crate::backend::obj::MetaMapType::new();
        meta.insert(popup::POPUP_WINDOWS_META_KEY.to_string(), serde_json::Value::Null);
        if let Err(e) = crate::server::http_shell::broadcast_meta_update(state, &b.oid, &meta) {
            tracing::debug!(block = %b.oid, error = %e, "[browser-popup] stale popup-window strip not cleared");
        }
    }
}

/// Rewrite `opener`'s popup-windows strip (`browser:popup_windows`). The
/// opener may be closing; then there's nothing to update.
pub(crate) fn update_popup_windows_strip(state: &AppState, opener: &str) {
    use crate::server::browser_popup as popup;
    let value = popup::strip_value(opener);
    let value = if value.as_array().is_some_and(|a| a.is_empty()) { serde_json::Value::Null } else { value };
    let mut meta = crate::backend::obj::MetaMapType::new();
    meta.insert(popup::POPUP_WINDOWS_META_KEY.to_string(), value);
    if let Err(e) = crate::server::http_shell::broadcast_meta_update(state, opener, &meta) {
        tracing::debug!(opener = %opener, error = %e, "[browser-popup] popup-windows strip not updated");
    }
}
