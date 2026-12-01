// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The `Zoom` tool's route to the page (docs/specs/SPEC_MUXAPI_ZOOM_2026_11_24.md §4.2). srv sends the caller's own,
//! verified block and what to do; this resolves the window whose page holds that block and calls the frontend's
//! `window.__agentmux_zoom.<op>` there (frontend/app/store/zoom-agent.ts). No script from the request runs: the op is
//! one of a fixed few, and the arguments reach the page as one JSON literal.

use std::sync::Arc;

use axum::extract::State;
use axum::http::HeaderMap;
use axum::Json;
use serde::Deserialize;
use serde_json::Value;

use super::routes::authorized_pub as authorized;
use super::shortcuts::{eval, js_str, open_app_window, reply, unauthorized, Reply};
use crate::state::AppState;

/// What the page's zoom API does; anything else is refused before a page is touched.
const OPS: &[&str] = &["get", "set", "reset", "undo", "check", "fit", "prompt"];

#[derive(Deserialize)]
pub struct ZoomOpReq {
    pub block_id: String,
    pub op: String,
    #[serde(default)]
    pub args: Value,
}

/// The expression that calls `window.__agentmux_zoom.<op>(<args>)`, or an error for an op the page has none of.
fn call_expr(op: &str, args: &Value) -> Result<String, String> {
    if !OPS.contains(&op) {
        return Err(format!("zoom has no operation {}", js_str(op)));
    }
    Ok(format!(
        "(() => {{ const z = window.__agentmux_zoom; \
         if (!z) throw new Error('this window has no zoom API (a build from before it)'); \
         return z.{op}({args}); }})()"
    ))
}

/// `POST /agentmux/browser/zoom_op`
pub async fn zoom_op(State(state): State<Arc<AppState>>, headers: HeaderMap, Json(req): Json<ZoomOpReq>) -> Reply {
    if !authorized(&headers, &state.ipc_token) {
        return unauthorized();
    }
    let expr = match call_expr(&req.op, &req.args) {
        Ok(e) => e,
        Err(e) => return reply(Err(e)),
    };
    reply(match open_app_window(&state, &req.block_id).await {
        Err(e) => Err(e),
        Ok(mut cdp) => {
            let r = eval(&mut cdp, &expr).await;
            let _ = cdp.close().await;
            r
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_the_known_ops_reach_the_page() {
        for op in OPS {
            assert!(call_expr(op, &json!({})).is_ok());
        }
        // The two the Zoom tool sends for fit and check must be let through, or every such call fails in the window.
        for op in ["fit", "check", "prompt"] {
            assert!(call_expr(op, &json!({})).is_ok(), "{op}");
        }
        assert!(call_expr("constructor", &json!({})).is_err());
        assert!(call_expr("get(); alert(1); (", &json!({})).is_err());
    }

    #[test]
    fn the_arguments_reach_the_page_as_one_json_literal() {
        let e = call_expr("set", &json!({ "agent": "x'); alert(1); ('", "value": 0.8 })).unwrap();
        assert!(e.contains(r#"z.set({"agent":"x'); alert(1); ('","value":0.8})"#), "{e}");
    }
}
