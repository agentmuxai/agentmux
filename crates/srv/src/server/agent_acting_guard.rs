// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A request that acts for an agent, or for the person, and carries no token is refused when it comes from inside an agent's
//! process tree: an agent's own calls carry its token. From anywhere else it is served as before (the app's window, a terminal
//! of the person's, a peer server). The routes this covers are in [`GUARDED`].
//!
//! A sender that cannot be determined is admitted and counted (`m4.token_origin_undetermined`). A token from such a sender is
//! refused (`token_origin`).

use axum::body::Body;
use axum::extract::State;
use axum::http::{Method, Request, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

use super::caller::Caller;
use super::token_origin::{self, Verdict};
use super::{AppState, ReactiveAuthVia};

/// The routes that act for an agent or for the person: a sender in an agent's tree sends its token.
pub(super) const GUARDED: &[(&str, &str)] = &[
    ("POST", "/agentmux/agent/broadcast"),
    ("POST", "/agentmux/agent/broadcast/confirm"),
    ("POST", "/agentmux/agent/stop"),
    ("POST", "/agentmux/agent/stop-pending"),
    ("POST", "/agentmux/agent/release"),
    ("POST", "/api/v1/agent/move"),
    ("POST", "/api/v1/agent/bring_back"),
    ("POST", "/api/v1/agent/move_status"),
    ("POST", "/api/v1/agent/retire"),
    ("POST", "/api/v1/agent/open"),
    ("POST", "/api/v1/agent/open_view"),
    ("POST", "/api/v1/agent/open_many"),
    ("POST", "/api/v1/agent/pane/close"),
    ("POST", "/agentmux/reactive/inject"),
    ("POST", "/agentmux/reactive/inject-files"),
    ("POST", "/agentmux/reactive/register"),
    ("POST", "/agentmux/reactive/ensure-signing-key"),
    ("POST", "/agentmux/service/notice"),
    ("GET", "/agentmux/reactive/transcript"),
    ("GET", "/agentmux/reactive/history/search"),
    ("POST", "/api/v1/agent/memory/session-start/part"),
    ("POST", "/api/v1/agent/memory/session-start/ack"),
];

/// Whether a request is on a guarded route.
pub(super) fn is_guarded(method: &Method, path: &str) -> bool {
    GUARDED.iter().any(|(m, p)| method.as_str() == *m && path == *p)
}

/// What a refused request is told.
pub(crate) const REFUSED_TEXT: &str = "this acts for an agent, so a request from the agent's process tree must carry the agent's token (AGENTMUX_AGENT_TOKEN)";

/// Layered inside `caller_middleware`: refuses a guarded request that has the full key and no token when it comes from inside an
/// agent's tree.
pub(super) async fn refuse_untokened_from_an_agent_tree(State(state): State<AppState>, req: Request<Body>, next: Next) -> Response {
    let untokened_full_key = req.extensions().get::<ReactiveAuthVia>() == Some(&ReactiveAuthVia::FullAuthKey)
        && req.extensions().get::<Caller>() == Some(&Caller::Unattributed);
    if untokened_full_key && is_guarded(req.method(), req.uri().path()) {
        let conn = req.extensions().get::<axum::extract::ConnectInfo<super::confirm_peer::Conn>>().map(|c| c.0);
        if token_origin::check_untokened(&state, conn).await == Verdict::Refuse {
            return (StatusCode::FORBIDDEN, axum::Json(serde_json::json!({ "error": format!("FORBIDDEN: {REFUSED_TEXT}") }))).into_response();
        }
    }
    next.run(req).await
}

#[cfg(test)]
#[path = "tests/agent_acting_guard_tests.rs"]
mod tests;
