// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! How big a browser pane's page is laid out, for srv's `Browser open` answer
//! (docs/specs/SPEC_BROWSER_PANE_NOT_ON_SCREEN_2026_11_24.md §5.1). Asked of the browser's own layout metrics, not of
//! the page: no page script runs, so a page busy in its main thread, or one that shows a secret, answers all the same.

use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

use super::act::fail;
use super::types::ApiResponse;
use crate::state::AppState;

#[derive(Debug, Deserialize)]
pub struct PaneSizeReq {
    pub block_id: String,
}

/// `POST /agentmux/browser/pane_size` — the page's layout viewport in CSS pixels, as `{ width, height }`.
pub async fn pane_size_route(
    State(state): State<Arc<AppState>>,
    Json(req): Json<PaneSizeReq>,
) -> (StatusCode, Json<ApiResponse<Value>>) {
    let mut cdp = match super::routes::open_dedicated_pane(&state, &req.block_id, "pane_size").await {
        Ok(c) => c,
        Err(e) => return fail(e),
    };
    match cdp.call("Page.getLayoutMetrics", json!({})).await.map_err(|e| e.to_string()).and_then(|m| viewport(&m)) {
        Ok((width, height)) => (StatusCode::OK, Json(ApiResponse::ok(json!({ "width": width, "height": height })))),
        Err(e) => fail(e),
    }
}

/// The layout viewport of a `Page.getLayoutMetrics` answer.
fn viewport(metrics: &Value) -> Result<(f64, f64), String> {
    let side = |k: &str| metrics.pointer(&format!("/cssLayoutViewport/{k}")).and_then(Value::as_f64);
    match (side("clientWidth"), side("clientHeight")) {
        (Some(w), Some(h)) => Ok((w, h)),
        _ => Err("couldn't read the pane's size".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_size_is_the_css_layout_viewport() {
        let m = json!({ "cssLayoutViewport": { "clientWidth": 1000, "clientHeight": 700 }, "cssVisualViewport": { "clientWidth": 5 } });
        assert_eq!(viewport(&m), Ok((1000.0, 700.0)));
    }

    #[test]
    fn an_answer_without_a_viewport_is_an_error_not_a_zero() {
        assert!(viewport(&json!({})).is_err());
        assert!(viewport(&json!({ "cssLayoutViewport": { "clientWidth": 10 } })).is_err());
    }
}
