// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `POST /api/v1/ui/browser/scroll` - backs Browser's `scroll`: the wheel over a pane's page, or an element of the last
//! snapshot brought into view. The host does it; this carries the call and the answer (where the page is now).

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::Json;
use serde_json::json;

use crate::server::ui_handlers::{err_response, get_host_ipc, proxy_to_host_timeout, target_block_id};
use crate::server::AppState;

/// A wheel scroll the page animates takes a second or so; the host gives up on one that does not settle.
const HOST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);

pub(crate) async fn handle_ui_browser_scroll(
    State(state): State<AppState>,
    caller: Option<axum::Extension<crate::server::caller::Caller>>,
    Json(req): Json<agentmux_common::browser_control_types::UiBrowserScrollRequest>,
) -> impl IntoResponse {
    let block_id = match target_block_id(&state, caller.as_deref(), &req.auth, req.pane.as_deref()) {
        Ok(b) => b,
        Err((code, e)) => return err_response(code, e),
    };
    let host = match get_host_ipc(&state).await {
        Ok(h) => h,
        Err(e) => return err_response(StatusCode::SERVICE_UNAVAILABLE, e),
    };
    let body = json!({ "block_id": block_id, "ref": req.ref_, "dx": req.dx, "dy": req.dy });
    let host_resp = match proxy_to_host_timeout(&state, &host, "scroll", body, Some(HOST_TIMEOUT)).await {
        Ok(v) => v,
        Err(e) => return err_response(StatusCode::BAD_GATEWAY, e),
    };
    if host_resp.get("ok").and_then(|v| v.as_bool()) != Some(true) {
        let err = host_resp.get("error").and_then(|v| v.as_str()).unwrap_or("unknown host error").to_string();
        return err_response(StatusCode::BAD_REQUEST, err);
    }
    tracing::info!(agent_id = %req.auth.agent_id, block_id = %block_id, "[ui-automation] browser scroll");
    (StatusCode::OK, Json(json!({ "ok": true, "data": host_resp.get("data").cloned().unwrap_or_default() }))).into_response()
}
