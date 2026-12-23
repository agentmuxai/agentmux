// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The gateway's route for a model server the person added (`backend::model_gateway::local_server`).
//!
//! The harness is pointed at `/api/v1/model/local-<name>/...` with its own token, as for any route. The server's address is
//! the person's, read from the registry at each request, never from the request, and judged again here: a literal address that
//! is not on this computer or a private network, a link-local one, or srv's own port is refused before anything is sent, and a
//! name is looked up and judged just before the call and connected to at the addresses judged. No key is sent and the harness's
//! gateway token is not either; no redirect is followed; only the model paths of the route's protocols are passed on.

use super::model_gateway_handlers::{denied, refuse, relay, MAX_REQUEST};
use super::*;
use crate::backend::model_gateway::{catalog, launch, local_server, own_endpoint, request as gw, token};
use axum::body::Body;
use axum::http::StatusCode;

/// The gateway's answer to a request on a local server's route. The path was already checked against the route's protocols.
pub(super) async fn forward(state: &AppState, grant: &token::Grant, route: &'static catalog::Route, tail: &str, parts: &axum::http::request::Parts, body: Body) -> Response {
    let Some(chosen) = launch::model_on_route(&state.mstore, &grant.def_id, route) else {
        return denied(Some(grant), route.id, StatusCode::FORBIDDEN, "permission_error", "this agent is not set to use that route");
    };
    let Some(server) = local_server::server_of(route.id) else {
        return denied(Some(grant), route.id, StatusCode::NOT_FOUND, "not_found_error", "this local server is no longer set up");
    };
    let own = own_endpoint::srv_addresses();
    let problem = match local_server::address_problem(&server.url, &own) {
        Some(why) => Some(why),
        None => local_server::name_problem(&server.url, &own).await,
    };
    if let Some(why) = problem {
        return denied(Some(grant), route.id, StatusCode::FORBIDDEN, "permission_error", &format!("AgentMux will not call this server: {why}"));
    }
    let Ok(bytes) = axum::body::to_bytes(body, MAX_REQUEST).await else {
        return refuse(StatusCode::PAYLOAD_TOO_LARGE, "request_too_large", "the request is too large");
    };
    let (bytes, model) = super::model_gateway_handlers::body_for(route, tail, chosen, &bytes);
    let url = own_endpoint::upstream_url(&server.url, tail, parts.uri.query());
    let request = local_server::client().request(parts.method.clone(), url).headers(gw::with_api_version(gw::forwarded_headers(&parts.headers), tail));
    match request.body(bytes).send().await {
        Ok(response) => relay(response, grant, model, 1.0),
        Err(e) => {
            tracing::warn!(agent = %grant.agent, route = route.id, error = %e.without_url(), "model gateway: a local server could not be reached");
            refuse(StatusCode::BAD_GATEWAY, "api_error", &format!("{} could not be reached", route.label))
        }
    }
}
