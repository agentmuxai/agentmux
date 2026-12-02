// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The model gateway: `/api/v1/model/<route>/...`, a streaming pass-through from an agent's harness to
//! a model route (`docs/specs/SPEC_AGENT_MODEL_ROUTES_ANY_MODEL_SPAWN_AND_SWITCH_2026_11_06.md`, section 4).
//!
//! The caller proves itself with its gateway token, not the instance key, so these routes sit outside
//! `auth_middleware`. srv reads the route's key from the Vault, adds it to the upstream request and
//! streams the answer back unbuffered, counting the usage that passes. The key is in this function's
//! memory for one request and nowhere else.

use super::*;
use crate::backend::model_gateway::{bedrock, cap, catalog, launch, request as gw, spend, token, usage::UsageTap};
use axum::body::{Body, Bytes};
use axum::extract::{Path, Request};
use axum::http::{header, HeaderMap, HeaderName, StatusCode};
use futures_util::Stream;
use std::pin::Pin;
use std::sync::OnceLock;
use std::task::{Context, Poll};
use std::net::IpAddr;
use std::time::Duration;

/// The largest request body forwarded; a conversation is far below it.
const MAX_REQUEST: usize = 64 * 1024 * 1024;
/// Response headers that describe the upstream's framing, which this hop replaces.
const FRAMING: &[&str] = &["content-length", "transfer-encoding", "connection", "keep-alive", "content-encoding"];

/// The client for model traffic. `AppState::http_client` ends every request 10 seconds after it starts,
/// reading the body included, which would cut off a streamed answer; this one bounds connecting and each
/// wait for the next chunk, and puts no limit on the whole answer.
fn gateway_client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        crate::http_client::client_with(|b| b.connect_timeout(Duration::from_secs(15)).read_timeout(Duration::from_secs(300)))
    })
}

/// [`refuse`], and the refusal in the log: its status, why, the route and, when the token is known, the agent and the account.
/// Nothing of the token or of any key. A harness shows a refused request as a bare "HTTP 401 Not logged in", so this line is
/// where the cause is.
pub(super) fn denied(grant: Option<&token::Grant>, route: &str, status: StatusCode, kind: &str, message: &str) -> Response {
    match grant {
        Some(g) => tracing::warn!(route, agent = %g.agent, account = %g.account, status = status.as_u16(), "model gateway: refused: {message}"),
        None => tracing::warn!(route, status = status.as_u16(), "model gateway: refused: {message}"),
    }
    refuse(status, kind, message)
}

/// An error in the shape the harness already parses.
pub(super) fn refuse(status: StatusCode, kind: &str, message: &str) -> Response {
    let body = json!({ "type": "error", "error": { "type": kind, "message": message } });
    (status, Json(body)).into_response()
}

/// The route's key from the Vault, or the answer that says it has none.
async fn route_key(state: &AppState, route: &'static catalog::Route, grant: &token::Grant) -> Result<zeroize::Zeroizing<String>, Response> {
    let (store, agent, label, id) = (state.identity_store.clone(), grant.agent.clone(), route.key_label, route.id);
    match tokio::task::spawn_blocking(move || crate::backend::vault::route_key::for_route(&store, label, &agent, id)).await {
        Ok(Ok(key)) => Ok(key.value),
        Ok(Err(why)) => Err(refuse(StatusCode::SERVICE_UNAVAILABLE, "api_error", &format!("{} has no usable key: {why}", route.label))),
        Err(_) => Err(refuse(StatusCode::INTERNAL_SERVER_ERROR, "api_error", "the key lookup failed")),
    }
}

/// A header value marked sensitive, so no log of the request prints it.
fn sensitive(key: &str) -> header::HeaderValue {
    let mut value = header::HeaderValue::from_str(key).unwrap_or_else(|_| header::HeaderValue::from_static(""));
    value.set_sensitive(true);
    value
}

/// Which container a gateway request is from, when it can be shown: the peer the container listener checked, or the one a
/// forwarder's stamp names with a proof made from this launch's secret (`container::gateway_fwd`).
fn verified_peer(parts: &axum::http::request::Parts) -> Result<IpAddr, agentmux_common::gateway_stamp::Refusal> {
    use crate::backend::container::{gateway_fwd, listener::AgentsNetworkPeer};
    if let Some(AgentsNetworkPeer(peer)) = parts.extensions.get::<AgentsNetworkPeer>() {
        return Ok(*peer);
    }
    let target = parts.uri.path_and_query().map_or_else(|| parts.uri.path().to_string(), |p| p.as_str().to_string());
    gateway_fwd::verify_stamp(&parts.headers, parts.method.as_str(), &target)
}

const CLOCKS_DIFFER: &str = "the clock in Docker Desktop and this machine's clock differ by more than the gateway allows, so this request cannot be tied to its container; restart Docker Desktop to set its clock right, then send the message again";

/// A token bound to a container's address (a container agent's turn) is used only from that container. Anything else showing
/// it, including a request straight to srv with no proof of where it is from, is refused and the token ends. A token with no
/// address (a host agent's) is not asked for one.
fn check_bound_peer(state: &AppState, grant: &token::Grant, parts: &axum::http::request::Parts) -> Result<(), Response> {
    let Some(bound) = grant.peer else { return Ok(()) };
    let from = match verified_peer(parts) {
        Ok(peer) if peer == bound => return Ok(()),
        Ok(peer) => Some(peer),
        // A proof made with this launch's secret whose time is off: the forwarder's clock and this one disagree. That is no
        // stranger, so the token stays; the request is refused with the reason.
        Err(agentmux_common::gateway_stamp::Refusal::Expired) => {
            tracing::warn!(route = %grant.route, "model gateway: a forwarder's stamp is outside the time window; its clock and this machine's differ");
            return Err(refuse(StatusCode::FORBIDDEN, "permission_error", CLOCKS_DIFFER));
        }
        Err(_) => None,
    };
    token::revoke(&grant.def_id, &grant.route);
    super::model_gateway_key::audit_foreign_use(state, grant, from);
    tracing::warn!(route = %grant.route, "model gateway: a token bound to a container was shown without proof it came from that container; the token is ended");
    Err(refuse(StatusCode::FORBIDDEN, "permission_error", "this token is not for this container"))
}

pub(crate) async fn handle_model_gateway(State(state): State<AppState>, Path((route_id, tail)): Path<(String, String)>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let presented = gw::bearer_token(&parts.headers);
    let Some(grant) = presented.as_deref().and_then(token::grant_for) else {
        return denied(None, &route_id, StatusCode::UNAUTHORIZED, "authentication_error", token::unknown_token_reason(presented.as_deref()));
    };
    if let Err(refused) = check_bound_peer(&state, &grant, &parts) {
        return refused;
    }
    let Some(route) = catalog::gateway_route(&route_id).filter(|r| r.id == grant.route) else {
        return denied(Some(&grant), &route_id, StatusCode::FORBIDDEN, "permission_error", "this token is not for that model route");
    };
    if !gw::path_allowed(route.harness, &tail) {
        return denied(Some(&grant), &route.id, StatusCode::NOT_FOUND, "not_found_error", "the gateway forwards only the harness's own model paths");
    }
    // Bedrock's Messages path has no count call: the harness's sizing question is answered here, with no key and no upstream.
    if route.id == bedrock::ROUTE_ID && tail == "v1/messages/count_tokens" {
        return match axum::body::to_bytes(body, MAX_REQUEST).await {
            Ok(bytes) => Json(bedrock::count_tokens_answer(&bytes)).into_response(),
            Err(_) => refuse(StatusCode::PAYLOAD_TOO_LARGE, "request_too_large", "the request is too large"),
        };
    }
    // The key route has no chosen model: the agent asks for the models it always does.
    let key_route = route.id == catalog::KEY_ROUTE_ID;
    let chosen = launch::model_on_route(&state.mstore, &grant.def_id, route);
    if chosen.is_none() && !key_route {
        return denied(Some(&grant), &route.id, StatusCode::FORBIDDEN, "permission_error", "this agent is not set to use that route");
    }
    // A cap used today (the agent's, or the route's) ends the request here, where it cannot be bypassed. 402 is the status
    // the provider's own out-of-credit answer has, after which the harness ends the turn rather than retrying.
    let settings = state.config_watcher.get_settings().extra;
    if let Some(hit) = cap::reached(&state.mstore, &settings, &grant, agentmux_common::time::now_ms()) {
        crate::server::spend_watch::refused(&grant, hit.clone());
        return refuse(StatusCode::PAYMENT_REQUIRED, "billing_error", &cap::refusal_text(&hit));
    }
    let (key, account_name) = match &chosen {
        Some(_) => match route_key(&state, route, &grant).await {
            Ok(key) => (key, String::new()),
            Err(refused) => return refused,
        },
        None => match super::model_gateway_key::key_of(&state, &grant).await {
            Ok(k) => (k.key, k.name),
            Err(refused) => return refused,
        },
    };
    let Ok(bytes) = axum::body::to_bytes(body, MAX_REQUEST).await else {
        return refuse(StatusCode::PAYLOAD_TOO_LARGE, "request_too_large", "the request is too large");
    };
    // A model route maps the harness's model to the agent's; the key route sends the body as it is (prompt caching included)
    // and counts the answer at the price of the model the request names.
    let region = bedrock::region(&settings);
    let profile = bedrock::profile(&settings);
    let (bytes, model) = match chosen {
        // The model that goes upstream is the one the request names when the route serves it, and it is the one that is counted:
        // Bedrock reports no charge, so what an agent's cap sees is this model's price.
        Some(m) if route.id == bedrock::ROUTE_ID => {
            let served = gw::with_served_model(&bytes, m.id, |named| route.model(named).is_some());
            let forwarded = gw::named_model(&served).and_then(|named| route.model(&named)).unwrap_or(m);
            (bedrock::with_profile_model(&served, profile), forwarded)
        }
        Some(m) => (gw::with_served_model(&bytes, m.id, |named| route.model(named).is_some()), m),
        None => {
            let model = catalog::key_route_price(&super::model_gateway_key::requested_model(&bytes));
            (bytes.to_vec(), model)
        }
    };
    let request = gateway_client().request(parts.method, gw::upstream_url(route, &region, &tail, parts.uri.query())).headers(gw::forwarded_headers(&parts.headers));
    let request = if route.key_in_x_api_key() { request.header("x-api-key", sensitive(&key)) } else { request.bearer_auth(key.as_str()) };
    let upstream = request.body(bytes).send().await;
    let price_factor = if route.id == bedrock::ROUTE_ID { profile.price_factor() } else { 1.0 };
    match upstream {
        Ok(response) if key_route => match super::model_gateway_key::named_error(response, &account_name).await {
            Ok(response) => relay(response, &grant, model, price_factor),
            Err(answer) => answer,
        },
        Ok(response) if route.id == bedrock::ROUTE_ID => match named_bedrock_error(response, model, profile, &region).await {
            Ok(response) => relay(response, &grant, model, price_factor),
            Err(answer) => answer,
        },
        Ok(response) => relay(response, &grant, model, price_factor),
        Err(e) => {
            tracing::warn!(agent = %grant.agent, route = route.id, error = %e.without_url(), "model gateway: upstream unreachable");
            refuse(StatusCode::BAD_GATEWAY, "api_error", &format!("{} could not be reached", route.label))
        }
    }
}

/// Bedrock's answer, or, when it refused the request for a reason [`bedrock::refusal`] names, that one sentence in the shape the
/// harness shows. What it does not name goes on as Bedrock said it. A 429 keeps its retry hint, so the harness backs off.
async fn named_bedrock_error(response: reqwest::Response, model: &'static catalog::Model, profile: bedrock::Profile, region: &str) -> Result<reqwest::Response, Response> {
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    let error_type = response.headers().get("x-amzn-errortype").and_then(|v| v.to_str().ok()).map(str::to_string);
    let retry_after = response.headers().get(header::RETRY_AFTER).cloned();
    let body = response.text().await.unwrap_or_default();
    let profile_id = bedrock::profile_model(profile, model.id);
    let Some(said) = bedrock::refusal(status.as_u16(), error_type.as_deref(), &body, model.label, &profile_id, region) else {
        // Not named here: Bedrock's own words, in the status it gave.
        let mut answer = (status, body).into_response();
        answer.headers_mut().insert(header::CONTENT_TYPE, header::HeaderValue::from_static("application/json"));
        return Err(answer);
    };
    tracing::warn!(route = bedrock::ROUTE_ID, status = status.as_u16(), error_type = error_type.as_deref().unwrap_or(""), "model gateway: Bedrock refused: {}", said.message);
    let mut answer = refuse(StatusCode::from_u16(said.status).unwrap_or(StatusCode::BAD_GATEWAY), said.kind, &said.message);
    if let Some(after) = retry_after {
        answer.headers_mut().insert(header::RETRY_AFTER, after);
    }
    Err(answer)
}

/// The upstream's answer, streamed through a meter that reads its usage. `price_factor` is what the route's listed prices are
/// multiplied by when the response has no charge of its own to count (Bedrock's `us` profile costs more).
fn relay(response: reqwest::Response, grant: &token::Grant, model: &'static catalog::Model, price_factor: f64) -> Response {
    let status = response.status();
    let mut headers = HeaderMap::new();
    for (name, value) in response.headers() {
        if !FRAMING.contains(&name.as_str()) {
            headers.append(name.clone(), value.clone());
        }
    }
    let streaming = headers.get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).is_some_and(|v| v.starts_with("text/event-stream"));
    let metered = Metered { inner: Box::pin(response.bytes_stream()), tap: Some(UsageTap::new(streaming)), grant: grant.clone(), model, price_factor };
    let mut out = Response::new(Body::from_stream(metered));
    *out.status_mut() = status;
    *out.headers_mut() = headers;
    out.headers_mut().insert(HeaderName::from_static("x-accel-buffering"), "no".parse().unwrap());
    out
}

/// The response body, reading usage from each chunk and writing it to the agent's day when the body
/// ends or the harness hangs up.
struct Metered {
    inner: Pin<Box<dyn Stream<Item = Result<Bytes, reqwest::Error>> + Send>>,
    tap: Option<UsageTap>,
    grant: token::Grant,
    model: &'static catalog::Model,
    price_factor: f64,
}

impl Metered {
    fn settle(&mut self) {
        let Some(tap) = self.tap.take() else { return };
        let (tokens, answered, mut actual, split) = tap.finish_with_split();
        if actual.is_none() && catalog::counts_like_key_route(&self.grant.route) {
            // No provider charge on this route: count it at the real cache-write rates, never under.
            actual = Some(catalog::key_route_cost(self.model, &tokens, split) * self.price_factor);
        }
        if tokens.input + tokens.output + tokens.cache_read + tokens.cache_creation == 0 {
            return;
        }
        let cost = spend::record(&self.grant.agent, &self.grant.route, self.model, &tokens, actual, agentmux_common::time::now_ms());
        crate::server::spend_watch::settled(&self.grant);
        tracing::info!(
            agent = %self.grant.agent, model = self.model.id, answered = answered.as_deref().unwrap_or(""),
            input = tokens.input, output = tokens.output, cache_read = tokens.cache_read, cost_usd = cost,
            "model gateway: response"
        );
    }
}

impl Stream for Metered {
    type Item = Result<Bytes, reqwest::Error>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let polled = self.inner.as_mut().poll_next(cx);
        match &polled {
            Poll::Ready(Some(Ok(chunk))) => {
                if let Some(tap) = self.tap.as_mut() {
                    tap.push(chunk);
                }
            }
            Poll::Ready(_) => self.settle(),
            Poll::Pending => {}
        }
        polled
    }
}

impl Drop for Metered {
    fn drop(&mut self) {
        self.settle();
    }
}
