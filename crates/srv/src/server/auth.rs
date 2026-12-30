// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Origin checks and the auth middlewares.
//! Split out of server/mod.rs unchanged (SPEC_LARGE_FILE_MODULE_ANALYSIS_2026_09_30.md §4.1).

use super::*;
use agentmux_common::AUTH_KEY_HEADER;

// ---- Origin checks ----

/// A loopback origin ([`is_loopback_origin`]), or one a headless srv was
/// told to accept with `--allowed-origin` (a reverse proxy's public origin).
/// Used by CORS and by [`ws_origin_guard`].
pub(crate) fn is_allowed_origin(origin: &str) -> bool {
    is_loopback_origin(origin) || crate::headless::is_extra_allowed_origin(origin)
}

/// `http://127.0.0.1` or `http://localhost`, optionally with a numeric
/// port: where the desktop frontend is served from (the CEF host's loopback
/// server, or the Vite dev server). A headless srv behind a reverse proxy can
/// also accept the proxy's origin; see [`is_allowed_origin`], which CORS and
/// [`ws_origin_guard`] use.
pub(crate) fn is_loopback_origin(origin: &str) -> bool {
    ["http://127.0.0.1", "http://localhost"].iter().any(|host| {
        origin.strip_prefix(host).is_some_and(|rest| {
            rest.is_empty()
                || rest
                    .strip_prefix(':')
                    .is_some_and(|port| !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()))
        })
    })
}

/// Refuse a WebSocket upgrade whose `Origin` is neither loopback nor allowed
/// by `--allowed-origin` ([`is_allowed_origin`]).
///
/// CORS does not apply to WebSocket upgrades, so without this any web page
/// holding the auth key could open `/ws` (cross-site WebSocket hijacking).
/// The key is not sent automatically the way a cookie would be, so this is
/// defense in depth rather than a fix for a reachable attack. Browsers always
/// send `Origin` on an upgrade; srv's native clients (launcher, agentmux-mcp)
/// send none, so a missing header is allowed.
pub(super) async fn ws_origin_guard(req: Request<Body>, next: Next) -> Response {
    let origin = req.headers().get(header::ORIGIN).map(|v| v.to_str().unwrap_or(""));
    match origin {
        Some(o) if !is_allowed_origin(o) => {
            tracing::warn!(origin = %o, "refused /ws upgrade from an origin that isn't allowed");
            (StatusCode::FORBIDDEN, Json(json!({"error": "origin not allowed"}))).into_response()
        }
        _ => next.run(req).await,
    }
}

// ---- Auth Middleware ----

/// Auth middleware matching Go pkg/authkey/authkey.go:18-42.
pub(super) async fn auth_middleware(
    State(state): State<AppState>,
    mut req: Request<Body>,
    next: Next,
) -> Response {
    if req.method() == Method::OPTIONS {
        return next.run(req).await;
    }

    // A single-use ticket opens the app's socket (`window_credential`): its URL carries the ticket and no key.
    if let Some(ticket) = super::window_credential::ticket_in(req.uri()) {
        if !super::window_credential::redeem_ticket(&ticket) {
            return unauthorized();
        }
        req.extensions_mut().insert(ReactiveAuthVia::FullAuthKey);
        req.extensions_mut().insert(super::window_credential::Credential::Window);
        return next.run(req).await;
    }

    let auth_key = req
        .headers()
        .get(AUTH_KEY_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string());

    // 2026-05-11 audit (C3): the query-string `?authkey=` fallback
    // bypasses CORS preflight and is preserved in browser history,
    // navigation `Referer` headers, server access logs, etc. — a CSRF
    // amplifier whenever the key leaks. It is allowed **only** on the
    // WebSocket upgrade route (`/ws`), where the browser WS API doesn't
    // permit custom headers and there is no other practical channel
    // for the key. Every other route requires the header.
    let auth_key = auth_key.or_else(|| {
        if req.uri().path() != "/ws" {
            return None;
        }
        req.uri().query().and_then(|q| {
            q.split('&')
                .filter_map(|pair| pair.split_once('='))
                .find(|(k, _)| *k == "authkey")
                .map(|(_, v)| v.to_string())
        })
    });

    // A headless srv that serves its own UI also admits a browser the person signed in
    // (`local_session_routes`): the session stands in for the key, on that browser's requests only.
    if auth_key.is_none() && super::local_session_routes::enabled() {
        return match super::local_session_routes::admit_session(&req) {
            Some(session) => {
                let renamed = super::local_session_routes::renamed_cookie(req.headers(), session);
                req.extensions_mut().insert(ReactiveAuthVia::FullAuthKey);
                // The WebSocket handler closes its socket when this session ends.
                req.extensions_mut().insert(session);
                let mut response = next.run(req).await;
                for cookie in renamed.into_iter().flatten() {
                    response.headers_mut().append(axum::http::header::SET_COOKIE, cookie);
                }
                response
            }
            None => unauthorized(),
        };
    }

    match auth_key {
        Some(key) if secret_eq(key.as_bytes(), state.auth_key.as_bytes()) => {
            // The app's own socket is not the instance key's (`channel_policy`).
            if let Some(refusal) = socket_refusal(&req) {
                return refusal;
            }
            let external_host = request_external_host(&req);
            if req.uri().path() == super::window_credential::SERVICE_ROUTE && request_mode(&req).external_host {
                if let Some(external_host) = external_host {
                    return admit_external_service_call(req, next, external_host).await;
                }
            }
            // Identity M4a: `caller_middleware` derives a `Caller` only for a
            // request marked as full-key authenticated — never by default.
            req.extensions_mut().insert(ReactiveAuthVia::FullAuthKey);
            // The service route decides what the instance key reaches, per method (`channel_policy`).
            req.extensions_mut().insert(super::window_credential::Credential::Instance);
            next.run(req).await
        }
        Some(key) => match admit_app_credential(&state, &key, req.uri().path()) {
            // The app's own credentials: each is admitted on the route it is for.
            Some(credential) => {
                req.extensions_mut().insert(ReactiveAuthVia::FullAuthKey);
                req.extensions_mut().insert(credential);
                next.run(req).await
            }
            None => admit_grant(&key, req, next).await,
        },
        None => unauthorized(),
    }
}

enum AuthHost {
    Registered(&'static super::external_host::Host),
    #[cfg(test)]
    Test(Arc<super::external_host::Host>),
}

impl AuthHost {
    fn as_ref(&self) -> &super::external_host::Host {
        match self {
            Self::Registered(host) => host,
            #[cfg(test)]
            Self::Test(host) => host.as_ref(),
        }
    }
}

fn request_external_host(req: &Request<Body>) -> Option<AuthHost> {
    #[cfg(test)]
    if let Some(host) = req.extensions().get::<super::external_host::TestHost>() {
        return Some(AuthHost::Test(host.0.clone()));
    }
    super::external_host::host().map(AuthHost::Registered)
}

pub(super) fn request_mode(req: &Request<Body>) -> super::dispatch_guard::Mode {
    #[cfg(test)]
    if let Some(mode) = req.extensions().get::<super::dispatch_guard::Mode>() {
        return *mode;
    }
    super::dispatch_guard::current_mode()
}

async fn admit_external_service_call(req: Request<Body>, next: Next, host: AuthHost) -> Response {
    let Some(header) = req
        .headers()
        .get(super::external_host::SERVICE_CALL_HEADER)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned)
    else {
        let mut req = req;
        req.extensions_mut().insert(ReactiveAuthVia::FullAuthKey);
        req.extensions_mut().insert(super::window_credential::Credential::Instance);
        return next.run(req).await;
    };

    let (mut parts, body) = req.into_parts();
    let bytes = match axum::body::to_bytes(body, super::external_host::SERVICE_BODY_MAX + 1).await {
        Ok(bytes) if bytes.len() <= super::external_host::SERVICE_BODY_MAX => bytes,
        _ => {
            return (
                StatusCode::PAYLOAD_TOO_LARGE,
                Json(json!({ "error": "the service call is too large" })),
            )
                .into_response();
        }
    };
    let target = parts.uri.path_and_query().map_or_else(|| parts.uri.path().to_string(), |value| value.as_str().to_string());
    let valid = host.as_ref().check_service_call(&header, parts.method.as_str(), &target, &bytes, agentmux_common::time::now_secs_u64()).is_ok();
    parts.extensions.insert(ReactiveAuthVia::FullAuthKey);
    parts.extensions.insert(if valid {
        super::window_credential::Credential::Window
    } else {
        super::window_credential::Credential::Instance
    });
    next.run(Request::from_parts(parts, Body::from(bytes))).await
}

/// A refusal of the instance key on the app's own socket, or `None` when it is admitted there (`channel_policy`).
fn socket_refusal(req: &Request<Body>) -> Option<Response> {
    if req.uri().path() != "/ws" {
        return None;
    }
    let carries_host_proof = req.headers().contains_key(super::external_host::CONN_HEADER);
    if super::channel_policy::socket_admits_instance_key(super::dispatch_guard::current_mode(), carries_host_proof) {
        return None;
    }
    super::channel_policy::record_refusal("instance-key", "/ws", "upgrade");
    Some((StatusCode::FORBIDDEN, Json(json!({"error": super::channel_policy::SOCKET_REFUSED}))).into_response())
}

/// The app's own credentials other than the instance key: the window's and the launcher's ([`super::window_credential::admits`]), and
/// the host's registration secret on the service route.
fn admit_app_credential(state: &AppState, presented: &str, path: &str) -> Option<super::window_credential::Credential> {
    if let Some(credential) = super::window_credential::admits(presented, path) {
        return Some(credential);
    }
    let known = state.host_reg_secret.as_deref().filter(|known| !known.is_empty())?;
    (path == super::window_credential::SERVICE_ROUTE && secret_eq(presented.as_bytes(), known.as_bytes()))
        .then_some(super::window_credential::Credential::Host)
}

/// A credential that is not the instance key: a container agent's grant or a host agent's, else refused.
async fn admit_grant(key: &str, req: Request<Body>, next: Next) -> Response {
    if let Some(grant) = crate::backend::container::credential::grant_for(key) {
        return admit_container_agent(grant, req, next).await;
    }
    match crate::backend::host_grant::grant_for(key) {
        Some(grant) => admit_host_agent(grant, req, next).await,
        None => unauthorized(),
    }
}

/// What a host agent's request on its grant is told when it asks for the app's own socket.
pub(crate) const HOST_GRANT_SOCKET_REFUSED: &str = "this socket is the app's own: an agent's credential is not accepted on it; use the tools and the HTTP API";

/// A host agent's grant ([`crate::backend::host_grant`]): admitted on the routes the instance key reaches, attributed to its agent
/// by `caller_middleware`, and refused on the app's own socket.
pub(super) async fn admit_host_agent(grant: crate::backend::host_grant::HostGrant, mut req: Request<Body>, next: Next) -> Response {
    if req.uri().path() == "/ws" {
        tracing::warn!(block_id = %grant.block_id, "host agent request refused on the app's socket");
        return (StatusCode::FORBIDDEN, Json(json!({"error": format!("FORBIDDEN: {HOST_GRANT_SOCKET_REFUSED}")}))).into_response();
    }
    if let Some(why) = crate::backend::route_audience::host_grant_refusal(req.uri().path(), super::route_table::serves) {
        tracing::warn!(block_id = %grant.block_id, path = %req.uri().path(), "host agent request refused");
        return (StatusCode::FORBIDDEN, Json(json!({"error": format!("this route is not available to a host agent's credential: {why}")}))).into_response();
    }
    // From the grant's own processes ([`super::grant_origin`]).
    let conn = req.extensions().get::<axum::extract::ConnectInfo<super::confirm_peer::Conn>>().map(|c| c.0);
    if !super::grant_origin::admit(conn, &grant, req.uri().path()).await {
        let error = format!("FORBIDDEN: {}", super::grant_origin::REFUSED_TEXT);
        return (StatusCode::FORBIDDEN, Json(json!({"error": error}))).into_response();
    }
    req.extensions_mut().insert(ReactiveAuthVia::FullAuthKey);
    req.extensions_mut().insert(grant);
    next.run(req).await
}

pub(super) fn unauthorized() -> Response {
    (StatusCode::UNAUTHORIZED, Json(json!({"error": "unauthorized"}))).into_response()
}

/// A container agent's token: allowed on a route the table serves ([`super::route_table`]) unless its
/// audience refuses it ([`crate::backend::route_audience`]); a refusal carries its reason. Elsewhere it
/// stands in for the instance key it replaced (so jekt tiers and identity
/// behave as for any agent), with the caller pinned to the grant's agent by
/// `caller_middleware`.
pub(super) async fn admit_container_agent(
    grant: crate::backend::container::credential::ContainerGrant,
    mut req: Request<Body>,
    next: Next,
) -> Response {
    use crate::backend::container::credential::route_needs_identity;
    let path = req.uri().path().to_string();
    let refused = if let Some(why) = crate::backend::container::routes::refusal_message(&path, super::route_table::serves) {
        Some(why)
    } else if route_needs_identity(&path) && grant.agent_token.is_none() {
        Some("this container agent has no identity token".to_string())
    } else {
        None
    };
    if let Some(reason) = refused {
        tracing::warn!(block_id = %grant.block_id, %path, reason, "container agent request refused");
        return (StatusCode::FORBIDDEN, Json(json!({"error": reason}))).into_response();
    }
    req.extensions_mut().insert(ReactiveAuthVia::FullAuthKey);
    req.extensions_mut().insert(grant);
    next.run(req).await
}

/// Auth middleware for the two LAN-forwarding-relevant reactive routes
/// (`/agentmux/reactive/agent`, `/agentmux/reactive/inject`) — accepts
/// EITHER `state.auth_key` (the normal, full-access case: every other
/// caller of these two routes, e.g. agentmux-mcp's SendMessage tool for a
/// plain host-tier inject) OR `state.lan_key` (a LAN peer forwarding a
/// jekt or looking up which agents this instance hosts).
///
/// Deliberately a SEPARATE middleware from `auth_middleware`, applied to a
/// standalone router merged at the top level rather than nested inside
/// `authed_routes` — nesting would put `authed_routes`'s own
/// `route_layer(auth_middleware)` on the outside, rejecting the LAN key
/// before this middleware ever ran. This is why these two routes live in
/// their own `lan_forward_routes` router in `router()`, not in
/// `reactive_routes`.
///
/// `state.lan_key` grants access to ONLY the `lan_forward_routes` — never the rest
/// of `/agentmux/service`, `/agentmux/file`, shell creation, credential/
/// identity endpoints, etc. See `Config::lan_key`'s doc comment for why
/// this exists.
/// Which of the two credentials `lan_or_full_auth_middleware` accepted
/// authenticated this specific request. Inserted into the request's
/// extensions so `handle_reactive_inject` can force `delivery_tier = "lan"`
/// whenever `LanKey` authenticated the request, regardless of what the JSON
/// body itself claims — closing the bypass where a `lan_key`-only holder
/// could otherwise just self-label a request "host" to dodge LAN's stricter
/// verification entirely. See
/// docs/specs/SPEC_JEKT_LAN_TIER_SIGNING_2026_08_15.md §3 for the full
/// rationale, including why the reverse (downgrading a "lan" claim seen
/// under `FullAuthKey`) is deliberately NOT done — reagentx P0 found that
/// same-host forwarding (Tier 2a/2b in `reactive.rs`) legitimately
/// re-authenticates an already-LAN-originated jekt with a sibling
/// instance's own full `auth_key`, so downgrading there silently discarded
/// an already-detected signature failure's forced-sensitive escalation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReactiveAuthVia {
    FullAuthKey,
    LanKey,
}

pub(super) async fn lan_or_full_auth_middleware(
    State(state): State<AppState>,
    mut req: Request<Body>,
    next: Next,
) -> Response {
    if req.method() == Method::OPTIONS {
        return next.run(req).await;
    }

    let auth_key = req
        .headers()
        .get(AUTH_KEY_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);

    match auth_key.as_deref() {
        Some(key) if secret_eq(key.as_bytes(), state.auth_key.as_bytes()) => {
            req.extensions_mut().insert(ReactiveAuthVia::FullAuthKey);
            next.run(req).await
        }
        Some(key) if secret_eq(key.as_bytes(), state.lan_key.as_bytes()) => {
            // Another machine got through with the LAN key: it can find and reach us.
            if let Some(peer) = req.extensions().get::<axum::extract::ConnectInfo<std::net::SocketAddr>>() {
                crate::backend::lan::mdns_health::note_inbound_peer(peer.0.ip());
            }
            req.extensions_mut().insert(ReactiveAuthVia::LanKey);
            next.run(req).await
        }
        Some(key) => admit_grant(key, req, next).await,
        None => unauthorized(),
    }
}

#[cfg(test)]
#[path = "tests/host_grant_auth_tests.rs"]
mod host_grant_tests;
