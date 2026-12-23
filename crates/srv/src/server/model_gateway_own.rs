// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The gateway's route for a container agent's own model server (`backend::model_gateway::own_endpoint`).
//!
//! The container is pointed at `/api/v1/model/own/...` with a token that names the agent and the container. The address
//! and the key the agent asked for (`Agents env_set`, My Agents) are srv's: the address is read from what the launch
//! recorded, the key from the Vault for this request only (the Vault must be open to the agent, as for a host agent's key),
//! and the container never holds either. Only the Messages paths are forwarded, so the key is no way into the rest of the
//! server's API; redirects are not followed, so it goes nowhere the agent did not name.

use super::model_gateway_handlers::{denied, refuse, relay, sensitive, MAX_REQUEST};
use super::*;
use crate::backend::model_gateway::{catalog::Protocol, own_endpoint, request as gw, token};
use axum::body::Body;
use axum::http::StatusCode;
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use zeroize::Zeroizing;

/// Resolves a name for the gateway's client, leaving out every address AgentMux makes no call to (a link-local one, the
/// unspecified one): a name that points there is refused when it is connected to, not only when it was first looked at.
struct PublicOnly;

impl reqwest::dns::Resolve for PublicOnly {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        Box::pin(public_addresses(name.as_str().to_string()))
    }
}

async fn public_addresses(host: String) -> Result<reqwest::dns::Addrs, Box<dyn std::error::Error + Send + Sync>> {
    let found: Vec<std::net::SocketAddr> = tokio::net::lookup_host((host.as_str(), 0)).await?.filter(|a| own_endpoint::connect_problem(a.ip()).is_none()).collect();
    if found.is_empty() {
        return Err("every address of that name is one AgentMux will not call".into());
    }
    Ok(Box::new(found.into_iter()))
}

/// The client for a model server of an agent's own: a redirect is not followed, so the key it is sent with goes only where
/// the agent said, and a name is resolved by [`PublicOnly`].
///
/// A server on this computer is asked directly, never through a proxy.
fn client_for(url: &str) -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    static LOCAL: OnceLock<reqwest::Client> = OnceLock::new();
    let settings = |b: reqwest::ClientBuilder| {
        b.redirect(reqwest::redirect::Policy::none())
            .dns_resolver(Arc::new(PublicOnly))
            .connect_timeout(Duration::from_secs(15))
            .read_timeout(Duration::from_secs(300))
    };
    if crate::http_client::is_this_computer(url) {
        LOCAL.get_or_init(|| crate::http_client::local_client_with(settings))
    } else {
        CLIENT.get_or_init(|| crate::http_client::client_with(settings))
    }
}

/// Why the name in `base_url` (if its host is a name) may not be called: one of the addresses it resolves to is a link-local
/// one, or srv itself. Looked at before the call; the client's resolver judges again when it connects.
async fn name_problem(base_url: &str, own: &[String]) -> Option<&'static str> {
    let (name, port) = own_endpoint::domain_of(base_url)?;
    let found: Vec<std::net::SocketAddr> = tokio::net::lookup_host((name.as_str(), port)).await.ok()?.collect();
    found.into_iter().find_map(|a| own_endpoint::ip_problem(a.ip(), Some(port), own))
}

/// What srv sends the server: the key headers the CLI would have sent, resolved for this request.
struct Resolved {
    bearer: Option<Zeroizing<String>>,
    x_api_key: Option<Zeroizing<String>>,
}

/// A key as the agent wrote it: `vault:<entry id>` is read from the Vault (BLOCKING), anything else (a placeholder, or a key
/// the person wrote in My Agents) is as written.
fn resolve_one(state: &AppState, grant: &token::Grant, written: &Option<String>) -> Result<Option<Zeroizing<String>>, String> {
    let Some(written) = written.as_deref() else { return Ok(None) };
    match crate::backend::agent_env::vault_ref(written) {
        Some(entry) => crate::backend::vault::endpoint_key::for_launch(&state.identity_store, entry, &grant.def_id, &grant.agent).map(Some),
        None => Ok(Some(Zeroizing::new(written.to_string()))),
    }
}

fn resolve(state: &AppState, grant: &token::Grant, endpoint: &crate::backend::spawn_env::endpoint::Endpoint) -> Result<Resolved, String> {
    let (token, key) = (resolve_one(state, grant, &endpoint.auth_token)?, resolve_one(state, grant, &endpoint.api_key)?);
    // The CLI sends the token as a Bearer token and the key as `x-api-key`; with neither, the placeholder a host launch gives it.
    let bearer = token.or_else(|| key.is_none().then(|| Zeroizing::new(crate::backend::spawn_env::endpoint::NO_KEY_PLACEHOLDER.to_string())));
    Ok(Resolved { bearer, x_api_key: key })
}

/// The gateway's answer to a request whose token is for the route of an agent's own server.
pub(super) async fn forward(state: &AppState, grant: &token::Grant, route_id: &str, tail: &str, parts: &axum::http::request::Parts, body: Body) -> Response {
    if route_id != own_endpoint::ROUTE_ID {
        return denied(Some(grant), route_id, StatusCode::FORBIDDEN, "permission_error", "this token is not for that model route");
    }
    // Only a container's token has this route, and one is always tied to its container (`container::key_route`).
    if grant.peer.is_none() {
        return denied(Some(grant), route_id, StatusCode::FORBIDDEN, "permission_error", "this token is not tied to a container");
    }
    if !gw::path_allowed(&[Protocol::Messages], tail) {
        return denied(Some(grant), route_id, StatusCode::NOT_FOUND, "not_found_error", "the gateway forwards only the model paths of a Messages server");
    }
    let Some(endpoint) = own_endpoint::get(&grant.def_id) else {
        return denied(Some(grant), route_id, StatusCode::FORBIDDEN, "permission_error", "this agent is no longer set to use a server of its own");
    };
    let own = own_endpoint::srv_addresses();
    let problem = match own_endpoint::address_problem(&endpoint.base_url, &own) {
        Some(why) => Some(why),
        None => name_problem(&endpoint.base_url, &own).await,
    };
    if let Some(why) = problem {
        return denied(Some(grant), route_id, StatusCode::FORBIDDEN, "permission_error", &format!("AgentMux will not call this agent's server: {why}"));
    }
    let (st, gr, ep) = (state.clone(), grant.clone(), endpoint.clone());
    let resolved = match tokio::task::spawn_blocking(move || resolve(&st, &gr, &ep)).await {
        Ok(Ok(resolved)) => resolved,
        Ok(Err(why)) => {
            tracing::warn!(agent = %grant.agent, error = %why, "model gateway: an agent's own server: its key is not available");
            return refuse(StatusCode::SERVICE_UNAVAILABLE, "api_error", &format!("the key this agent was given for its server is not available: {why}"));
        }
        Err(_) => return refuse(StatusCode::INTERNAL_SERVER_ERROR, "api_error", "the key lookup failed"),
    };
    let Ok(bytes) = axum::body::to_bytes(body, MAX_REQUEST).await else {
        return refuse(StatusCode::PAYLOAD_TOO_LARGE, "request_too_large", "the request is too large");
    };
    let url = own_endpoint::upstream_url(&endpoint.base_url, tail, parts.uri.query());
    let mut request = client_for(&url).request(parts.method.clone(), url).headers(gw::with_api_version(gw::forwarded_headers(&parts.headers), tail));
    if let Some(bearer) = &resolved.bearer {
        request = request.bearer_auth(bearer.as_str());
    }
    if let Some(key) = &resolved.x_api_key {
        request = request.header("x-api-key", sensitive(key));
    }
    let sent = bytes.len();
    match request.body(bytes).send().await {
        Ok(response) => relay(response, grant, &own_endpoint::MODEL, 1.0, sent),
        Err(e) => {
            tracing::warn!(agent = %grant.agent, error = %e.without_url(), "model gateway: an agent's own server could not be reached");
            refuse(StatusCode::BAD_GATEWAY, "api_error", "the agent's own server could not be reached")
        }
    }
}
