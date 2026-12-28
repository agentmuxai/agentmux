// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `POST /agentmux/viewer/agents/:name/input`: a paired device sends a
//! message to an agent, as the user (agentmux-mobile's
//! SPEC_SEND_FROM_THE_PHONE_2026_10_13 §4, §5). The one viewer route that
//! changes anything, so it asks for more than the token:
//!
//! - the owner's grant for this device (Settings › Paired devices, Can send);
//! - a signature by the key the device made at pairing, over method, path,
//!   time and body (`viewer::signing`), fresh within a minute;
//! - a `message_id`, so a retry is delivered once (`viewer::sends`), and at
//!   most 30 sends a minute.
//!
//! The agent gets a plain user turn, delivered the way a Swarm broadcast is:
//! a running agent reads it at its next step, mid-turn included; an idle or
//! stopped one starts a turn. The stored record says which device sent it
//! (`viewer::origin`), for the desktop pane's note and the phone's own
//! "Sending…" line.

use axum::body::Bytes;
use axum::extract::rejection::BytesRejection;
use axum::extract::Path;
use serde::Deserialize;

use super::http_viewer::{agent_hidden, ViewerCaller};
use super::*;
use crate::backend::blockcontroller::health::TurnInput;
use crate::backend::message_origin::MessageOrigin;
use crate::backend::reactive::{device_turn_message, SenderDelivery, MAX_MESSAGE_LENGTH};
use crate::backend::viewer::audit::{self, Proof, ViewerActor};
use crate::backend::viewer::origin::{self, DeviceOrigin};
use crate::backend::viewer::sends::{Admit, Sent};
use crate::backend::viewer::signing::{self, DeviceKey};
use crate::bootstrap::AgentRoute;
use crate::server::agent_handlers::{run_agent_turn, AgentTurnDeps, TurnRegistration};

/// The largest request body: a message at `MAX_MESSAGE_LENGTH` bytes, JSON
/// escaped, with room to spare.
pub(crate) const MAX_INPUT_BODY: usize = 64 * 1024;

#[derive(Deserialize)]
struct InputBody {
    message: String,
    message_id: String,
    /// The person on a sending computer, as it names them (signed with the body, but its claim): stored beside
    /// the message and named in its Audit row. Ignored from a phone.
    #[serde(default)]
    user: Option<String>,
}

fn refuse(status: StatusCode, reason: Option<&str>, error: &str) -> Response {
    let mut body = json!({ "error": error });
    if let Some(reason) = reason {
        body["reason"] = json!(reason);
    }
    (status, Json(body)).into_response()
}

/// Why delivery failed, for the phone: `starting` and `needs_login` pass;
/// `not_running` means nothing will take it until the agent is opened.
fn delivery_refusal(error: &str) -> Response {
    let lower = error.to_lowercase();
    let reason = if lower.contains("identity spawn gate") || lower.contains("log in") || lower.contains("sign in") {
        "needs_login"
    } else if lower.contains("starting up") || lower.contains("stopping") || lower.contains("queue is full") {
        "starting"
    } else if lower.contains("no controller") {
        "not_running"
    } else {
        "failed"
    };
    refuse(StatusCode::CONFLICT, Some(reason), error)
}

/// After a delivery from `device` to `agent`: the send ledger learns how it went (a failed one may be retried); a
/// delivered one shows the device as driving the agent on the host, and a failed one's origin is forgotten.
fn settle(state: &AppState, (device_id, agent): (&str, &str), block_id: &str, message_id: &str, sent: Option<Sent>) {
    state.viewer.sends.lock().finish(device_id, message_id, sent);
    match sent {
        Some(_) => state.viewer.note_sent(device_id, agent, agentmux_common::time::now_ms()),
        None => forgotten(block_id, message_id),
    }
}

/// A message that was not delivered: nothing is stored for it, and its Audit row says it failed. (A delivered one's
/// row is written when its line is stored, `audit::note_landed`.)
fn forgotten(block_id: &str, message_id: &str) {
    if let Some((actor, agent)) = origin::forget(block_id, message_id).and_then(|o| o.sender) {
        audit::record(&actor, "send", &agent, Proof::Signed, None, Some("not delivered"));
    }
}

/// Whether `body`, sent to `path`, is signed by `key` within a minute of this computer's clock: else the
/// refusal's reason and text.
fn check_signed(key: &DeviceKey, path: &str, headers: &axum::http::HeaderMap, body: &[u8]) -> Result<(), (&'static str, &'static str)> {
    let header = |name: &str| headers.get(name).and_then(|v| v.to_str().ok()).map(str::trim);
    let (Some(timestamp), Some(signature)) = (header(signing::TIMESTAMP_HEADER), header(signing::SIGNATURE_HEADER)) else {
        return Err(("bad_signature", "the request is not signed"));
    };
    let Ok(timestamp_ms) = timestamp.parse::<i64>() else {
        return Err(("bad_signature", "the signing time is not a number"));
    };
    let signed = signing::signed_text("POST", path, timestamp_ms, body);
    if !key.verifies(signed.as_bytes(), signature) {
        tracing::warn!("viewer input: signature did not verify");
        return Err(("bad_signature", "the signature does not verify"));
    }
    if !signing::fresh(timestamp_ms, agentmux_common::time::now_ms()) {
        return Err(("stale_timestamp", "the request was signed more than a minute from this computer's clock"));
    }
    Ok(())
}

/// Deliver `text` to `block_id` as the user's turn, the way a Swarm
/// broadcast is (`app_api::fleet::deliver_broadcast_turn`).
async fn deliver(state: &AppState, block_id: &str, text: &str) -> Result<Sent, Response> {
    let input = TurnInput { from: MessageOrigin::user(), text: text.to_string(), joins_turn: None };
    match crate::bootstrap::route_agent_message_from(block_id, text, Some(input), MessageOrigin::user(), &[], None) {
        Ok(AgentRoute::Sent(SenderDelivery::Delivered)) => Ok(Sent::Delivered),
        Ok(AgentRoute::Sent(SenderDelivery::Deferred)) => Ok(Sent::Queued),
        Ok(AgentRoute::Sent(SenderDelivery::Pty)) => Err(refuse(
            StatusCode::CONFLICT,
            Some("not_supported"),
            "this pane runs in a terminal; messages can't be sent to it",
        )),
        // Not running, or a kind that takes a turn per message: start one.
        // The block came from the agent registry, so it is registered.
        Ok(AgentRoute::StartTurn { .. }) => {
            let deps = AgentTurnDeps::from_state(state);
            run_agent_turn(&deps, block_id.to_string(), text.to_string(), None, TurnRegistration::Skip, MessageOrigin::user(), Vec::new())
                .await
                .map(|()| Sent::Delivered)
                .map_err(|e| delivery_refusal(&e))
        }
        Err(e) => Err(delivery_refusal(&e)),
    }
}

/// The device behind `caller`, once it may send: the owner's grant, a key made at pairing, and a signature over
/// this request that verifies. Every refusal is the answer; the Audit row says why.
fn authorize_send(
    state: &AppState,
    caller: &ViewerCaller,
    name: &str,
    (path, headers, body): (&str, &axum::http::HeaderMap, &[u8]),
) -> Result<crate::backend::storage::viewer_devices::ViewerDevice, Response> {
    let device = match state.mstore.viewer_device_get(&caller.device_id) {
        Ok(Some(device)) => device,
        // Revoked between the token check and here.
        Ok(None) => return Err(super::auth::unauthorized()),
        Err(e) => {
            tracing::warn!(error = %e, "viewer input: could not read the device");
            return Err(refuse(StatusCode::INTERNAL_SERVER_ERROR, None, "could not read the device"));
        }
    };
    if !device.can_send || !super::http_viewer_computers::list_lets_it_drive(state, &device.device_id) {
        audit::record(&ViewerActor::of(&device, None), "send", name, Proof::Token, None, Some("sending is off for this device"));
        return Err(refuse(
            StatusCode::FORBIDDEN,
            Some("send_off"),
            "sending is off for this device: turn it on in AgentMux › Settings › Paired devices",
        ));
    }
    let Ok(key) = DeviceKey::parse(&device.device_key) else {
        audit::record(&ViewerActor::of(&device, None), "send", name, Proof::Token, None, Some("the device has no key"));
        return Err(refuse(StatusCode::FORBIDDEN, Some("pair_again"), "this device has no key: pair it again to send"));
    };

    // The signature, before anything in the body is trusted.
    if let Err((reason, error)) = check_signed(&key, path, headers, body) {
        audit::record(&ViewerActor::of(&device, None), "send", name, Proof::Token, None, Some(error));
        return Err(refuse(StatusCode::FORBIDDEN, Some(reason), error));
    }
    Ok(device)
}

/// The signed body as an `InputBody`, once its message is non-empty, within `MAX_MESSAGE_LENGTH` and its id a UUID.
fn parse_input(body: &[u8]) -> Result<InputBody, Response> {
    let Ok(input) = serde_json::from_slice::<InputBody>(body) else {
        return Err(refuse(StatusCode::BAD_REQUEST, None, "expected {message, message_id}"));
    };
    let message = input.message.trim_end();
    if message.trim().is_empty() {
        return Err(refuse(StatusCode::BAD_REQUEST, None, "the message is empty"));
    }
    if message.len() > MAX_MESSAGE_LENGTH {
        return Err(refuse(StatusCode::PAYLOAD_TOO_LARGE, None, &format!("a message is at most {MAX_MESSAGE_LENGTH} bytes")));
    }
    if uuid::Uuid::parse_str(&input.message_id).is_err() {
        return Err(refuse(StatusCode::BAD_REQUEST, None, "message_id must be a UUID"));
    }
    Ok(input)
}

/// The block and agent id of the agent `name`; a missing or hidden one is a 404 (hidden agents are not even named,
/// as in the list and the feed).
fn find_agent(state: &AppState, name: &str) -> Result<(String, String), Response> {
    let Some(agent) = state.reactive_handler.get_agent(name) else {
        return Err(refuse(StatusCode::NOT_FOUND, None, "no such agent"));
    };
    if agent_hidden(state, &agent.block_id) {
        return Err(refuse(StatusCode::NOT_FOUND, None, "no such agent"));
    }
    Ok((agent.block_id.clone(), agent.agent_id.clone()))
}

/// Ask the send ledger about `message_id`: a new one goes on, and a repeat, one in flight or a device over its
/// limit is the answer.
fn admit_send(state: &AppState, device_id: &str, message_id: &str) -> Result<(), Response> {
    let admitted = state.viewer.sends.lock().admit(device_id, message_id, std::time::Instant::now());
    match admitted {
        Admit::New => Ok(()),
        Admit::Duplicate(sent) => Err((
            StatusCode::ACCEPTED,
            Json(json!({ "message_id": message_id, "state": sent.as_str(), "duplicate": true })),
        )
            .into_response()),
        Admit::InFlight => Err(refuse(StatusCode::CONFLICT, Some("in_flight"), "this message is being sent; try again in a moment")),
        Admit::RateLimited(wait) => {
            let secs = wait.as_secs().max(1).to_string();
            let mut resp = refuse(StatusCode::TOO_MANY_REQUESTS, None, "too many messages; wait a moment");
            if let Ok(v) = axum::http::HeaderValue::from_str(&secs) {
                resp.headers_mut().insert(header::RETRY_AFTER, v);
            }
            Err(resp)
        }
    }
}

/// Deliver `message` to the agent as its next user turn and answer 202, or the refusal.
async fn send_and_reply(
    state: &AppState,
    device: &crate::backend::storage::viewer_devices::ViewerDevice,
    name: &str,
    (block_id, agent_id): (String, String),
    input: InputBody,
) -> Response {
    // Delivered and recorded in a task of its own: a phone that drops the
    // connection mid-request must not leave the id in flight (a retry would
    // get `in_flight` for 10 minutes) or a delivery half done.
    let text = device_turn_message(input.message.trim_end());
    let message_id = input.message_id.clone();
    let task = tokio::spawn({
        let state = state.clone();
        let device_id = device.device_id.clone();
        let block_id = block_id.clone();
        let agent_id = agent_id.clone();
        let sender = (ViewerActor::of(device, input.user.as_deref()), agent_id.clone());
        let origin = DeviceOrigin { device: device.device_name.clone(), message_id: message_id.clone(), sender: Some(sender) };
        let message_id = message_id.clone();
        async move {
            origin::expect(&block_id, &text, origin);
            let outcome = deliver(&state, &block_id, &text).await;
            settle(&state, (&device_id, &agent_id), &block_id, &message_id, outcome.as_ref().ok().copied());
            outcome
        }
    });
    match task.await {
        Ok(Ok(sent)) => {
            tracing::info!(device = %device.device_id, agent = %name, state = sent.as_str(), "viewer input: sent");
            (StatusCode::ACCEPTED, Json(json!({ "message_id": message_id, "state": sent.as_str() }))).into_response()
        }
        Ok(Err(resp)) => resp,
        Err(e) => {
            // The task panicked: nothing recorded it as sent, so a retry tries again.
            tracing::warn!(error = %e, "viewer input: delivery task failed");
            state.viewer.sends.lock().finish(&device.device_id, &message_id, None);
            forgotten(&block_id, &message_id);
            refuse(StatusCode::INTERNAL_SERVER_ERROR, Some("failed"), "delivery failed")
        }
    }
}

/// `POST /agentmux/viewer/agents/:name/input`: `{message, message_id}`,
/// signed; `202 {message_id, state}`. See the module comment and the spec's
/// §5.2.1 for every refusal.
pub(crate) async fn handle_viewer_input(
    State(state): State<AppState>,
    Extension(caller): Extension<ViewerCaller>,
    Path(name): Path<String>,
    uri: axum::extract::OriginalUri,
    headers: axum::http::HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let Ok(body) = body else {
        return refuse(StatusCode::PAYLOAD_TOO_LARGE, None, "the request is too large");
    };
    let device = match authorize_send(&state, &caller, &name, (uri.0.path(), &headers, &body)) {
        Ok(device) => device,
        Err(resp) => return resp,
    };
    let input = match parse_input(&body) {
        Ok(input) => input,
        Err(resp) => return resp,
    };
    let agent = match find_agent(&state, &name) {
        Ok(agent) => agent,
        Err(resp) => return resp,
    };
    if let Err(resp) = admit_send(&state, &device.device_id, &input.message_id) {
        return resp;
    }
    send_and_reply(&state, &device, &name, agent, input).await
}

#[cfg(test)]
#[path = "tests/viewer/viewer_input_tests.rs"]
mod tests;
