// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `POST /agentmux/browser/frontend_stalled`: srv reports a window's WebSocket
//! connection that stopped proving its renderer is alive. Token-guarded like
//! every other route under `/agentmux/browser/*`.

use std::sync::Arc;

use axum::extract::State;
use axum::Json;
use serde::Deserialize;

use crate::state::AppState;

#[derive(Debug, Deserialize)]
pub(crate) struct FrontendStalledReq {
    pub window_label: String,
    #[serde(default)]
    pub conn_id: String,
    #[serde(default)]
    pub reason: String,
    #[serde(default)]
    pub silent_ms: u64,
}

pub(crate) async fn handle(
    State(state): State<Arc<AppState>>,
    Json(req): Json<FrontendStalledReq>,
) -> Json<serde_json::Value> {
    let label = req.window_label.trim();
    if label.is_empty() || label.len() > 200 {
        return Json(serde_json::json!({
            "ok": false,
            "error": "window_label is required",
        }));
    }
    let outcome = crate::client::frontend_stalled::received(
        &state,
        label,
        &req.conn_id,
        &req.reason,
        req.silent_ms,
    );
    Json(serde_json::json!({ "ok": true, "outcome": outcome }))
}
