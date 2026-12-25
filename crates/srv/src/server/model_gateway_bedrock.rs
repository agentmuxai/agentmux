// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The gateway's parts that are Bedrock's own (`docs/specs/SPEC_BEDROCK_MODEL_ROUTE_2026_12_01.md`): the answers the gateway
//! gives itself, Bedrock's refusals as one sentence each, and the way to a model that does not speak Messages (Amazon Ergo):
//! its request is translated to Chat Completions, sent with the bearer key, and its answer translated back, so the harness, the
//! usage meter and the caps see Messages throughout. `model_gateway_handlers.rs` calls in from the one place a request is
//! forwarded.

use super::model_gateway_handlers::{gateway_client, refuse, relay_body, MAX_REQUEST};
use super::*;
use crate::backend::model_gateway::{bedrock, catalog, chat_adapter, token};
use axum::body::{Body, Bytes};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use futures_util::Stream;
use serde_json::Value;
use std::pin::Pin;
use std::task::{Context, Poll};

/// The harness calls the gateway answers itself on this route: Bedrock's Messages path has no count call and no models list.
pub(super) fn answered_here(tail: &str) -> bool {
    matches!(tail, "v1/messages/count_tokens" | "v1/models")
}

/// The answer to one of [`answered_here`]: no key is read and nothing leaves the machine.
pub(super) async fn answer_here(route: &'static catalog::Route, tail: &str, body: Body) -> Response {
    if tail == "v1/models" {
        return Json(bedrock::models_answer(route)).into_response();
    }
    match axum::body::to_bytes(body, MAX_REQUEST).await {
        Ok(bytes) => Json(bedrock::count_tokens_answer(&bytes)).into_response(),
        Err(_) => refuse(StatusCode::PAYLOAD_TOO_LARGE, "request_too_large", "the request is too large"),
    }
}

/// The request with its model made one the route serves, and that model: the one the request names when the route serves it,
/// else the agent's own. The wire and the price both follow it.
pub(super) fn served(route: &'static catalog::Route, chosen: &'static catalog::Model, request: &[u8]) -> (Vec<u8>, &'static catalog::Model) {
    let served = super::model_gateway_handlers::served_body(request, chosen.id, route);
    let model = crate::backend::model_gateway::request::named_model(&served).and_then(|named| route.model(&named)).unwrap_or(chosen);
    (served, model)
}

/// What Bedrock answered with when it did not serve the request.
struct Failed {
    status: StatusCode,
    error_type: Option<String>,
    retry_after: Option<HeaderValue>,
    body: String,
}

async fn failed(response: reqwest::Response) -> Failed {
    Failed {
        status: response.status(),
        error_type: response.headers().get("x-amzn-errortype").and_then(|v| v.to_str().ok()).map(str::to_string),
        retry_after: response.headers().get(header::RETRY_AFTER).cloned(),
        body: response.text().await.unwrap_or_default(),
    }
}

/// The one sentence for a refusal [`bedrock::refusal`] names, in the shape the harness shows; a 429 keeps its retry hint, so the
/// harness backs off. `None` for any other: its words are the caller's to pass on.
fn named(failure: &Failed, model: &'static catalog::Model, profile: bedrock::Profile, region: &str) -> Option<Response> {
    let profile_id = bedrock::profile_model(profile, model.id);
    let said = bedrock::refusal(failure.status.as_u16(), failure.error_type.as_deref(), &failure.body, model.label, &profile_id, region)?;
    tracing::warn!(
        route = bedrock::ROUTE_ID, status = failure.status.as_u16(), aws_said = %aws_said(&failure),
        "model gateway: Bedrock refused: {}", said.message
    );
    let mut answer = refuse(StatusCode::from_u16(said.status).unwrap_or(StatusCode::BAD_GATEWAY), said.kind, &said.message);
    if let Some(after) = &failure.retry_after {
        answer.headers_mut().insert(header::RETRY_AFTER, after.clone());
    }
    Some(answer)
}

/// Bedrock's answer when it served the request; when it did not, the sentence for a refusal that is named, and else Bedrock's own
/// words in the status it gave.
pub(super) async fn named_error(response: reqwest::Response, model: &'static catalog::Model, profile: bedrock::Profile, region: &str) -> Result<reqwest::Response, Response> {
    if response.status().is_success() {
        return Ok(response);
    }
    let failure = failed(response).await;
    Err(named(&failure, model, profile, region).unwrap_or_else(|| {
        let mut answer = (failure.status, failure.body).into_response();
        answer.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
        answer
    }))
}

/// Why Bedrock did not serve a call srv made itself, as one sentence.
pub(super) async fn sentence(response: reqwest::Response, model: &'static catalog::Model, profile: bedrock::Profile, region: &str) -> String {
    let failure = failed(response).await;
    let profile_id = bedrock::profile_model(profile, model.id);
    let sentence = bedrock::refusal(failure.status.as_u16(), failure.error_type.as_deref(), &failure.body, model.label, &profile_id, region)
        .map(|said| said.message)
        .unwrap_or_else(|| format!("Bedrock refused the request (HTTP {}): {}", failure.status.as_u16(), message_of(&failure.body)));
    tracing::warn!(route = bedrock::ROUTE_ID, status = failure.status.as_u16(), aws_said = %aws_said(&failure), "model gateway: Bedrock did not serve a call srv made: {sentence}");
    sentence
}

/// What Bedrock itself said, for the srv log: its error type and its message, cut short. The sentence the harness is shown
/// names the likeliest cause, so this is what tells the cause apart. It holds only Bedrock's answer: the request, the key and its
/// header never reach it.
fn aws_said(failure: &Failed) -> String {
    const MOST: usize = 300;
    let message: String = message_of(&failure.body).chars().take(MOST).collect();
    format!("{}: {message}", failure.error_type.as_deref().unwrap_or("no error type"))
}

/// What a Chat Completions error says, for the harness: the message in its error object, or the first of its words.
pub(super) fn message_of(body: &str) -> String {
    let said = serde_json::from_str::<Value>(body).ok().and_then(|v| {
        let message = |x: &Value| x.get("message").and_then(Value::as_str).map(str::to_string);
        v.get("error").and_then(|e| message(e).or_else(|| e.as_str().map(str::to_string))).or_else(|| message(&v))
    });
    said.filter(|m| !m.trim().is_empty()).unwrap_or_else(|| body.trim().chars().take(300).collect())
}

/// Where a request on the Bedrock route goes. The model that goes upstream is the one the request names when the route serves it,
/// and it is the one that is counted: Bedrock reports no charge, so what an agent's cap sees is this model's price. A harness that
/// speaks Chat Completions (Hermes) is sent on as it is, to a model that answers on that wire. A Messages harness is sent to a model
/// that does not speak Messages through the adapter. `Err` is the finished answer; `Ok` is the body and model of a request that goes
/// on to Bedrock's Messages path.
#[allow(clippy::too_many_arguments)]
pub(super) async fn dispatch(
    grant: &token::Grant,
    route: &'static catalog::Route,
    chosen: &'static catalog::Model,
    tail: &str,
    profile: bedrock::Profile,
    region: &str,
    key: &str,
    request: &[u8],
) -> Result<(Vec<u8>, &'static catalog::Model), Response> {
    let (served, forwarded) = served(route, chosen, request);
    if tail == crate::backend::model_gateway::request::CHAT_PATH {
        return Err(forward_chat(grant, route, forwarded, profile, region, key, request).await);
    }
    if bedrock::wire_of(forwarded) == bedrock::Wire::Chat {
        return Err(forward(grant, route, forwarded, profile, region, key, request).await);
    }
    Ok((bedrock::with_profile_model(&served, profile), forwarded))
}

/// A request to a model that speaks Chat Completions, for the harness that speaks Messages.
pub(super) async fn forward(
    grant: &token::Grant,
    route: &'static catalog::Route,
    model: &'static catalog::Model,
    profile: bedrock::Profile,
    region: &str,
    key: &str,
    request: &[u8],
) -> Response {
    let upstream_model = bedrock::profile_model(profile, model.id);
    let chat = match chat_adapter::request_to_chat_with(request, &upstream_model, model.label, bedrock::chat_rules(model.id)) {
        Ok(chat) => chat,
        Err(e) => return refuse(StatusCode::BAD_REQUEST, "invalid_request_error", &e.to_string()),
    };
    let stream = chat.stream;
    let response = match send_chat(grant, route, model, profile, region, key, chat).await {
        Ok(response) => response,
        Err(refused) => return refused,
    };
    let factor = bedrock::price_factor(profile, model);
    if stream {
        streamed(response, grant, model, factor, request.len())
    } else {
        whole(response, grant, model, factor, request.len()).await
    }
}

/// A request from a harness that speaks Chat Completions itself (Hermes): made safe for the model, sent, and the answer passed on as
/// it is, through the meter. A model that answers only on Bedrock's Messages path (a Claude model) is refused: nothing translates
/// from Chat Completions to Messages.
pub(super) async fn forward_chat(
    grant: &token::Grant,
    route: &'static catalog::Route,
    model: &'static catalog::Model,
    profile: bedrock::Profile,
    region: &str,
    key: &str,
    request: &[u8],
) -> Response {
    if bedrock::wire_of(model) != bedrock::Wire::Chat {
        return refuse(StatusCode::BAD_REQUEST, "invalid_request_error", &format!("{} answers only on Bedrock's Messages path, which this harness does not speak", model.label));
    }
    let upstream_model = bedrock::profile_model(profile, model.id);
    let chat = match chat_adapter::chat_request_with(request, &upstream_model, model.label, bedrock::chat_rules(model.id)) {
        Ok(chat) => chat,
        Err(e) => return refuse(StatusCode::BAD_REQUEST, "invalid_request_error", &e.to_string()),
    };
    match send_chat(grant, route, model, profile, region, key, chat).await {
        Ok(response) => super::model_gateway_handlers::relay(response, grant, model, bedrock::price_factor(profile, model), request.len()),
        Err(refused) => refused,
    }
}

/// A Chat Completions body sent to Bedrock with the route's key: its answer when it served the request, else the sentence for the
/// refusal, in the shape the harness shows.
async fn send_chat(
    grant: &token::Grant,
    route: &'static catalog::Route,
    model: &'static catalog::Model,
    profile: bedrock::Profile,
    region: &str,
    key: &str,
    chat: chat_adapter::ChatRequest,
) -> Result<reqwest::Response, Response> {
    let accept = if chat.stream { "text/event-stream" } else { "application/json" };
    let sent = gateway_client()
        .post(bedrock::chat_url(route, region))
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::ACCEPT, accept)
        .header(header::ACCEPT_ENCODING, "identity")
        .bearer_auth(key)
        .body(chat.body)
        .send()
        .await;
    let response = match sent {
        Ok(response) => response,
        Err(e) => {
            tracing::warn!(agent = %grant.agent, route = route.id, error = %e.without_url(), "model gateway: upstream unreachable");
            return Err(refuse(StatusCode::BAD_GATEWAY, "api_error", &format!("{} could not be reached", route.label)));
        }
    };
    if response.status().is_success() {
        return Ok(response);
    }
    let failure = failed(response).await;
    Err(named(&failure, model, profile, region).unwrap_or_else(|| refuse(failure.status, "api_error", &message_of(&failure.body))))
}

/// The answer as a Messages stream, made as the upstream's arrives.
fn streamed(response: reqwest::Response, grant: &token::Grant, model: &'static catalog::Model, price_factor: f64, sent: usize) -> Response {
    let mut headers = HeaderMap::new();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("text/event-stream"));
    let inner = Translated { inner: Box::pin(response.bytes_stream()), translator: chat_adapter::StreamTranslator::new(model.id), ended: false };
    relay_body(StatusCode::OK, headers, Box::pin(inner), true, grant, model, price_factor, sent)
}

/// The answer as one Messages body, for a caller that did not ask for a stream.
async fn whole(response: reqwest::Response, grant: &token::Grant, model: &'static catalog::Model, price_factor: f64, sent: usize) -> Response {
    let Ok(bytes) = response.bytes().await else {
        return refuse(StatusCode::BAD_GATEWAY, "api_error", "Bedrock's answer could not be read");
    };
    let body = chat_adapter::chat_json_to_message(&bytes, model.id);
    let is_error = serde_json::from_slice::<Value>(&body).ok().and_then(|v| v.get("type").and_then(Value::as_str).map(|t| t == "error")).unwrap_or(false);
    let mut headers = HeaderMap::new();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
    let status = if is_error { StatusCode::BAD_GATEWAY } else { StatusCode::OK };
    let once = futures_util::stream::once(async move { Ok::<Bytes, reqwest::Error>(Bytes::from(body)) });
    relay_body(status, headers, Box::pin(once), false, grant, model, price_factor, sent)
}

/// The upstream's bytes, translated from Chat Completions events to Messages events as they pass. At the end of the upstream
/// it says what the translator has left: the close of the message, or the error that the answer was cut off.
struct Translated {
    inner: Pin<Box<dyn Stream<Item = Result<Bytes, reqwest::Error>> + Send>>,
    translator: chat_adapter::StreamTranslator,
    ended: bool,
}

impl Stream for Translated {
    type Item = Result<Bytes, reqwest::Error>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        loop {
            if self.ended {
                return Poll::Ready(None);
            }
            match self.inner.as_mut().poll_next(cx) {
                Poll::Ready(Some(Ok(chunk))) => {
                    let out = self.translator.push(&chunk);
                    if !out.is_empty() {
                        return Poll::Ready(Some(Ok(Bytes::from(out))));
                    }
                }
                Poll::Ready(Some(Err(e))) => return Poll::Ready(Some(Err(e))),
                Poll::Ready(None) => {
                    self.ended = true;
                    let out = self.translator.finish();
                    return if out.is_empty() { Poll::Ready(None) } else { Poll::Ready(Some(Ok(Bytes::from(out)))) };
                }
                Poll::Pending => return Poll::Pending,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn failure(error_type: Option<&str>, body: &str) -> Failed {
        Failed { status: StatusCode::FORBIDDEN, error_type: error_type.map(str::to_string), retry_after: None, body: body.to_string() }
    }

    #[test]
    fn the_log_line_carries_bedrocks_error_type_and_message() {
        let f = failure(Some("AccessDeniedException"), r#"{"message":"User is not authorized to perform: bedrock:InvokeModel on resource the-profile"}"#);
        assert_eq!(
            aws_said(&f),
            "AccessDeniedException: User is not authorized to perform: bedrock:InvokeModel on resource the-profile"
        );
    }

    #[test]
    fn the_log_line_is_cut_and_names_a_missing_error_type() {
        let long = format!(r#"{{"message":"{}"}}"#, "x".repeat(2_000));
        let line = aws_said(&failure(None, &long));
        assert!(line.starts_with("no error type: x"), "{line}");
        assert_eq!(line.chars().count(), "no error type: ".len() + 300);
    }

    #[test]
    fn the_log_line_holds_only_what_bedrock_answered() {
        // The key is sent in a header and never echoed; the line is built from the answer alone, so nothing else can reach it.
        let line = aws_said(&failure(Some("AccessDeniedException"), "plain text, not json"));
        assert_eq!(line, "AccessDeniedException: plain text, not json");
    }
}
