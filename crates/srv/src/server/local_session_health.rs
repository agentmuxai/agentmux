// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `POST /auth/health`: the `App health` answer for the Headless tray helper, over the signed
//! local-proof channel (the same proof `agentmux open` and `agentmux update` use). The helper never
//! sends the key itself; it reads it only to prove the channel.

use axum::body::Bytes;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::response::Response;

use super::local_session_routes::{channel_gate, proved};
use super::AppState;

const ROUTE: &str = "/auth/health";

pub(super) async fn handle_health(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    let admitted = match channel_gate(&headers, ROUTE, &body).await {
        Ok(a) => a,
        Err(r) => return r,
    };
    let messaging = super::messaging_health::MessagingHealth::probe(state.reactive_handler).await;
    proved(&admitted, super::remote_ops::app_ops::health_report(&state, &messaging))
}
