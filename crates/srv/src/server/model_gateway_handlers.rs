// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The model gateway: `/api/v1/model/<route>/...`, a streaming pass-through from an agent's harness to
//! a model route (`docs/specs/SPEC_AGENT_MODEL_ROUTES_ANY_MODEL_SPAWN_AND_SWITCH_2026_11_06.md`, section 4).
//!
//! The caller proves itself with its gateway token, not the instance key, so these routes sit outside
//! `auth_middleware`. srv reads the route's key from the Vault, adds it to the upstream request and
//! streams the answer back unbuffered, counting the usage that passes. The key is in this function's
//! memory for one request and nowhere else.

use super::model_gateway_bedrock as bedrock_chat;
use super::*;
use crate::agents::types::TokenCounts;
use crate::backend::model_gateway::{bedrock, cap, catalog, free_limit, launch, null_counts, request as gw, spend, token, usage::UsageTap};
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
pub(super) const MAX_REQUEST: usize = 64 * 1024 * 1024;
/// Response headers that describe the upstream's framing, which this hop replaces.
const FRAMING: &[&str] = &["content-length", "transfer-encoding", "connection", "keep-alive", "content-encoding"];

/// The client for model traffic. `AppState::http_client` ends every request 10 seconds after it starts,
/// reading the body included, which would cut off a streamed answer; this one bounds connecting and each
/// wait for the next chunk, and puts no limit on the whole answer.
pub(super) fn gateway_client() -> &'static reqwest::Client {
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

/// The request body with its model made one the route serves (the agent's `chosen` when it names none that the route does).
pub(super) fn served_body(request: &[u8], chosen: &str, route: &catalog::Route) -> Vec<u8> {
    gw::with_served_model(request, chosen, |named| route.model(named).is_some())
}

/// The body a route is sent on `tail` (Bedrock's has its own steps), and the model the answer is counted at.
fn body_for(route: &'static catalog::Route, tail: &str, chosen: &'static catalog::Model, request: &[u8]) -> (Vec<u8>, &'static catalog::Model) {
    let serves = |named: &str| route.model(named).is_some();
    // Chat Completions and Responses: the body is made safe to send, and what is counted is the model it then names.
    let sent = match tail {
        gw::CHAT_PATH => gw::chat_body(request, chosen.id, serves),
        gw::RESPONSES_PATH => gw::responses_body(request, chosen.id, serves),
        _ => return (served_body(request, chosen.id, route), chosen),
    };
    let counted = gw::named_model(&sent).and_then(|named| route.model(&named)).unwrap_or(chosen);
    (sent, counted)
}

/// A header value marked sensitive, so no log of the request prints it.
pub(super) fn sensitive(key: &str) -> header::HeaderValue {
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
    // A container agent's own server has no catalog entry: its address and key are the agent's, kept by srv.
    if crate::backend::model_gateway::own_endpoint::is_own(&grant.route) {
        return super::model_gateway_own::forward(&state, &grant, &route_id, &tail, &parts, body).await;
    }
    let Some(route) = catalog::gateway_route(&route_id).filter(|r| r.id == grant.route) else {
        return denied(Some(&grant), &route_id, StatusCode::FORBIDDEN, "permission_error", "this token is not for that model route");
    };
    if !gw::path_allowed(route.protocols, &tail) {
        return denied(Some(&grant), &route.id, StatusCode::NOT_FOUND, "not_found_error", "the gateway forwards only the model paths of this route");
    }
    // Bedrock's Messages path has no count call and no models list: a harness's question about either is answered here.
    if route.id == bedrock::ROUTE_ID && bedrock_chat::answered_here(&tail) {
        return bedrock_chat::answer_here(route, &tail, body).await;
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
        Some(m) if route.id == bedrock::ROUTE_ID => match bedrock_chat::dispatch(&grant, route, m, &tail, profile, &region, &key, &bytes).await {
            Ok(sent) => sent,
            Err(answered) => return answered,
        },
        Some(m) => body_for(route, &tail, m, &bytes),
        None => {
            let model = catalog::key_route_price(&super::model_gateway_key::requested_model(&bytes));
            (bytes.to_vec(), model)
        }
    };
    let request = gateway_client().request(parts.method, gw::upstream_url(route, &region, &tail, parts.uri.query())).headers(gw::with_api_version(gw::forwarded_headers(&parts.headers), &tail));
    let request = if route.key_in_x_api_key() { request.header("x-api-key", sensitive(&key)) } else { request.bearer_auth(key.as_str()) };
    let sent = bytes.len();
    let upstream = request.body(bytes).send().await;
    let price_factor = if route.id == bedrock::ROUTE_ID { profile.price_factor() } else { 1.0 };
    match upstream {
        Ok(response) if key_route => match super::model_gateway_key::named_error(response, &account_name).await {
            Ok(response) => relay(response, &grant, model, price_factor, sent),
            Err(answer) => answer,
        },
        Ok(response) if route.id == bedrock::ROUTE_ID => match bedrock_chat::named_error(response, model, profile, &region).await {
            Ok(response) => relay(response, &grant, model, price_factor, sent),
            Err(answer) => answer,
        },
        // A free model that has used its requests: one sentence that names the limit, not the provider's bare 429.
        Ok(response) if model.is_free() && response.status() == StatusCode::TOO_MANY_REQUESTS => free_model_refused(response, &grant, model).await,
        Ok(response) => relay(response, &grant, model, price_factor, sent),
        Err(e) => {
            tracing::warn!(agent = %grant.agent, route = route.id, error = %e.without_url(), "model gateway: upstream unreachable");
            refuse(StatusCode::BAD_GATEWAY, "api_error", &format!("{} could not be reached", route.label))
        }
    }
}

/// A free model's 429 as one sentence: the limit that was reached, or that its provider is busy.
async fn free_model_refused(response: reqwest::Response, grant: &token::Grant, model: &'static catalog::Model) -> Response {
    let reset = response.headers().get("x-ratelimit-reset").and_then(|v| v.to_str().ok()).and_then(|v| v.trim().parse::<i64>().ok());
    let retry_after = response.headers().get(header::RETRY_AFTER).cloned();
    // No reset time: not OpenRouter's own limit but the model's provider, busy for now.
    let said = match reset {
        Some(_) => free_limit::refusal(model.label, reset, agentmux_common::time::now_ms()),
        None => free_limit::provider_busy(model.label, &response.text().await.unwrap_or_default()),
    };
    tracing::info!(agent = %grant.agent, model = model.id, has_reset = reset.is_some(), "model gateway: a free model was refused for its rate");
    let mut answer = refuse(StatusCode::TOO_MANY_REQUESTS, said.kind, &said.message);
    if let (None, Some(wait)) = (reset, retry_after) {
        answer.headers_mut().insert(header::RETRY_AFTER, wait);
    }
    answer
}

/// The upstream's answer, streamed through a meter that reads its usage. `price_factor` is what the route's listed prices are
/// multiplied by when the response has no charge of its own to count (Bedrock's `us` profile costs more).
pub(super) fn relay(response: reqwest::Response, grant: &token::Grant, model: &'static catalog::Model, price_factor: f64, sent: usize) -> Response {
    let status = response.status();
    let mut headers = HeaderMap::new();
    for (name, value) in response.headers() {
        if !FRAMING.contains(&name.as_str()) {
            headers.append(name.clone(), value.clone());
        }
    }
    let streaming = headers.get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).is_some_and(|v| v.starts_with("text/event-stream"));
    let body: Pin<Box<dyn Stream<Item = Result<Bytes, reqwest::Error>> + Send>> = if streaming && null_counts::applies_to(&grant.route) {
        Box::pin(WithoutNullCounts { inner: Box::pin(response.bytes_stream()), lines: null_counts::NullCounts::default(), ended: false })
    } else {
        Box::pin(response.bytes_stream())
    };
    relay_body(status, headers, body, streaming, grant, model, price_factor, sent)
}

/// An OpenRouter stream with the `null` token counts of its `usage` taken out, which Grok refuses (`null_counts`).
struct WithoutNullCounts {
    inner: Pin<Box<dyn Stream<Item = Result<Bytes, reqwest::Error>> + Send>>,
    lines: null_counts::NullCounts,
    ended: bool,
}

impl Stream for WithoutNullCounts {
    type Item = Result<Bytes, reqwest::Error>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        loop {
            if self.ended {
                return Poll::Ready(None);
            }
            match self.inner.as_mut().poll_next(cx) {
                Poll::Ready(Some(Ok(chunk))) => {
                    let out = self.lines.push(&chunk);
                    if !out.is_empty() {
                        return Poll::Ready(Some(Ok(Bytes::from(out))));
                    }
                }
                Poll::Ready(None) => {
                    self.ended = true;
                    let rest = self.lines.finish();
                    return Poll::Ready((!rest.is_empty()).then(|| Ok(Bytes::from(rest))));
                }
                Poll::Ready(Some(Err(e))) => return Poll::Ready(Some(Err(e))),
                Poll::Pending => return Poll::Pending,
            }
        }
    }
}

/// A body (the upstream's, or one made here from it) sent on through the meter. `streaming`: it is `text/event-stream`.
/// `sent`: the size of the request, which an answer that never gave its count is estimated from.
#[allow(clippy::too_many_arguments)]
pub(super) fn relay_body(
    status: StatusCode,
    headers: HeaderMap,
    inner: Pin<Box<dyn Stream<Item = Result<Bytes, reqwest::Error>> + Send>>,
    streaming: bool,
    grant: &token::Grant,
    model: &'static catalog::Model,
    price_factor: f64,
    sent: usize,
) -> Response {
    let metered = Metered { inner, tap: Some(UsageTap::new(streaming)), grant: grant.clone(), model, price_factor, sent, answered_ok: status.is_success() };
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
    sent: usize,
    answered_ok: bool,
}

/// The bytes of a request or an answer counted as one token where the provider gave no count: an estimate.
const BYTES_PER_TOKEN: usize = 4;

impl Metered {
    fn settle(&mut self) {
        let Some(tap) = self.tap.take() else { return };
        // An answer stopped before its count (the person stopped it, or the connection dropped) was still charged by the
        // provider. What it is counted at is estimated from the size of the request and the text read; how much each
        // provider really bills for such an answer is not known.
        let unfinished = self.answered_ok && tap.unfinished();
        let read = tap.read_bytes();
        let (mut tokens, answered, mut actual) = used(&self.grant.route, self.model, self.price_factor, tap);
        if unfinished {
            if tokens.input + tokens.cache_read + tokens.cache_creation == 0 {
                // A request can carry far more bytes (images) than the model can take as tokens.
                tokens.input = ((self.sent / BYTES_PER_TOKEN) as u64).min(u64::from(self.model.context));
            }
            tokens.output = tokens.output.max((read / BYTES_PER_TOKEN) as u64);
            let estimate = if catalog::counts_like_key_route(&self.grant.route) {
                catalog::key_route_cost(self.model, &tokens, None)
            } else {
                spend::cost(self.model, &tokens)
            };
            actual = Some(estimate * self.price_factor);
        }
        if tokens.input + tokens.output + tokens.cache_read + tokens.cache_creation == 0 {
            return;
        }
        // An agent's own server has no bill AgentMux counts: its tokens are recorded at no price whatever the server reports as a
        // charge, in the agent's day and not its session, and no cap is checked for it.
        let own = crate::backend::model_gateway::own_endpoint::is_own(&self.grant.route);
        let now = agentmux_common::time::now_ms();
        let cost = if own {
            spend::record_call(&self.grant.agent, &self.grant.route, self.model, &tokens, Some(0.0), now)
        } else {
            spend::record(&self.grant.agent, &self.grant.def_id, &self.grant.route, self.model, &tokens, actual, now)
        };
        if !own {
            crate::server::spend_watch::settled(&self.grant);
        }
        tracing::info!(
            agent = %self.grant.agent, model = self.model.id, answered = answered.as_deref().unwrap_or(""),
            input = tokens.input, output = tokens.output, cache_read = tokens.cache_read, cost_usd = cost, estimated = unfinished,
            "model gateway: response"
        );
    }
}

/// What a response used, the model that answered it, and what it is counted at where the price table is not enough: the
/// provider's own charge, or on a route priced like the key route the real cache-write rates, never under.
pub(super) fn used(route: &str, model: &catalog::Model, price_factor: f64, tap: UsageTap) -> (TokenCounts, Option<String>, Option<f64>) {
    let (tokens, answered, mut actual, split) = tap.finish_with_split();
    if actual.is_none() && catalog::counts_like_key_route(route) {
        actual = Some(catalog::key_route_cost(model, &tokens, split) * price_factor);
    }
    (tokens, answered, actual)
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
