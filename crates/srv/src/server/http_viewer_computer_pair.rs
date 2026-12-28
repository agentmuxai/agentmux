// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! One of my computers connects to this viewer listener with no code and no link
//! (`docs/specs/SPEC_ONE_LAN_PAIRING_WITH_A_FEATURE_LIST_2026_12_26.md` section 5), when this computer's person
//! ticked Watch for it (`server::lan_computers`). Two requests, each carrying the install envelope
//! (`backend::lan::envelope`), which signs the method, path, body and this install's id with the sender's install key:
//!
//! - `POST /agentmux/viewer/computer/challenge`: a challenge, good once and for a minute.
//! - `POST /agentmux/viewer/computer/pair`: the challenge, this listener's certificate fingerprint and the sender's
//!   device key, for a viewer token.
//!
//! The token is that of a paired computer and nothing more: every later request is checked against the list as it is
//! then (`server::http_viewer_computers`).

use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};

use crate::backend::reactive::types::LanOrigin;
use super::http_viewer_computers::COMPUTERS_OFF;
use crate::backend::remote_panes::by_list::{PairProof, CHALLENGE_PATH, NOT_TICKED, PAIR_PATH};
use crate::backend::storage::viewer_devices::DeviceKind;
use crate::backend::viewer::audit::{self, Proof, ViewerActor};
use crate::backend::viewer::{pairing, signing};
use crate::server::{lan_computers, AppState};

/// Both bodies are a few short strings.
pub(crate) const MAX_BODY: usize = 8 * 1024;

/// The longest each field of the second request can be, in bytes: a challenge and a certificate fingerprint are 32
/// bytes in hex, a device key is at most 65 bytes in base64, a name is at most 64 characters of 4 bytes each.
const MAX_HEX_32: usize = 64;
const MAX_DEVICE_KEY: usize = 88;
const MAX_NAME: usize = 64 * 4;

/// The second request's body: an object with its four fields and no other, each of them text no longer than it can
/// be. What each one says is checked afterwards.
fn read_body(value: Value) -> Option<PairProof> {
    let Value::Object(mut fields) = value else { return None };
    let mut text = |name: &str, longest: usize| match fields.remove(name) {
        Some(Value::String(text)) if text.len() <= longest => Some(text),
        _ => None,
    };
    let proof = PairProof {
        challenge: text("challenge", MAX_HEX_32)?,
        fingerprint: text("fingerprint", MAX_HEX_32)?,
        device_key: text("device_key", MAX_DEVICE_KEY)?,
        device_name: text("device_name", MAX_NAME)?,
    };
    fields.is_empty().then_some(proof)
}

fn refuse(status: StatusCode, reason: &str, error: &str) -> Response {
    (status, Json(json!({ "error": error, "reason": reason }))).into_response()
}

fn not_let_in() -> Response {
    refuse(StatusCode::FORBIDDEN, NOT_TICKED, "this computer's person has not let that computer watch its agents")
}

/// Why a computer is not let in. The asker takes "not ticked" as final, so it is said only when the list was read and
/// says so.
fn turned_away(state: &AppState, install_id: &str) -> Response {
    match lan_computers::identity(state).map(|wan| wan.lan_grant_get(install_id)) {
        Some(Ok(grant)) if !grant.watch => not_let_in(),
        // Ticked, but not let in just now (every computer is blocked, or it isn't known to be mine).
        Some(Ok(_)) => refuse(StatusCode::FORBIDDEN, COMPUTERS_OFF, "this computer is not letting that computer in now"),
        _ => refuse(StatusCode::SERVICE_UNAVAILABLE, "", "this computer's list could not be read; try again"),
    }
}

/// The computer of mine a request is from, by its envelope, when this computer's list ticks Watch for it. The list is
/// read before anything is asked about the install, so a stranger makes this computer ask nobody.
async fn ticked_sender(state: &AppState, path: &str, headers: &HeaderMap, body: &[u8]) -> Result<String, Response> {
    let LanOrigin::Install(install_id) = crate::server::lan_gate::origin::from_headers(state, "POST", path, headers, Some(body)) else {
        return Err(super::auth::unauthorized());
    };
    let ticked = lan_computers::identity(state).and_then(|wan| wan.lan_grant_get(&install_id).ok()).is_some_and(|g| g.watch);
    if !ticked || !lan_computers::allowed(state, &install_id).await.watch {
        return Err(turned_away(state, &install_id));
    }
    Ok(install_id)
}

pub(crate) async fn handle_challenge(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    match ticked_sender(&state, CHALLENGE_PATH, &headers, &body).await {
        Ok(install_id) => Json(json!({ "challenge": state.viewer.challenges.lock().issue(&install_id) })).into_response(),
        Err(refused) => refused,
    }
}

pub(crate) async fn handle_pair(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    let install_id = match ticked_sender(&state, PAIR_PATH, &headers, &body).await {
        Ok(id) => id,
        Err(refused) => return refused,
    };
    // The route's limit refuses this first; here so the body's size is checked where it is parsed.
    if body.len() > MAX_BODY {
        return refuse(StatusCode::PAYLOAD_TOO_LARGE, "", "that is more than a pairing request");
    }
    let Some(proof) = serde_json::from_slice::<Value>(&body).ok().and_then(read_body) else {
        return refuse(StatusCode::BAD_REQUEST, "", "expected {challenge, fingerprint, device_key, device_name}");
    };
    if !state.viewer.challenges.lock().take(&install_id, &proof.challenge) {
        return refuse(StatusCode::FORBIDDEN, "bad_challenge", "that challenge was not given to this computer, or is spent");
    }
    match state.viewer.tls() {
        Ok(tls) if tls.fingerprint == proof.fingerprint => {}
        Ok(_) => return refuse(StatusCode::FORBIDDEN, "other_listener", "that proof was made for another listener"),
        Err(_) => return refuse(StatusCode::SERVICE_UNAVAILABLE, "", "this computer's certificate is not ready"),
    }
    let name = proof.device_name.trim();
    if !(1..=64).contains(&name.chars().count()) || name.chars().any(char::is_control) {
        return refuse(StatusCode::BAD_REQUEST, "", "device_name must be 1 to 64 characters");
    }
    if let Err(msg) = signing::DeviceKey::parse(&proof.device_key) {
        return refuse(StatusCode::BAD_REQUEST, "", msg);
    }
    admit_computer(&state, &install_id, name, &proof.device_key).await
}

/// Make the paired device that stands for `install_id`, in place of any it had.
async fn admit_computer(state: &AppState, install_id: &str, name: &str, device_key: &str) -> Response {
    let unwritten = || refuse(StatusCode::INTERNAL_SERVER_ERROR, "", "could not record the computer");
    let Some(wan) = lan_computers::identity(state) else { return unwritten() };
    for old in wan.lan_grant_devices(install_id).unwrap_or_default() {
        if let Err(e) = crate::server::app_api::viewer::revoke_impl(state, &old) {
            tracing::warn!(error = %e, "viewer: could not remove a computer's earlier pairing");
            return unwritten();
        }
    }
    let token = pairing::new_token();
    let device_id = uuid::Uuid::new_v4().to_string();
    let now = agentmux_common::time::now_ms();
    // The mark first: a device row is never there without saying which computer's list it answers to.
    let recorded = wan.lan_grant_device_add(&device_id, install_id).and_then(|()| {
        state.mstore.viewer_device_insert_kind(&device_id, &pairing::token_hash(&token), name, device_key, now, DeviceKind::Computer)
    });
    // The grant as it is now: the person may have unticked while this ran.
    let grant = lan_computers::allowed_now(state, install_id);
    let kept = recorded.and_then(|()| state.mstore.viewer_device_set_can_send(&device_id, grant.drive));
    if kept.is_err() || !grant.watch {
        let _ = state.mstore.viewer_device_delete(&device_id);
        let _ = wan.lan_grant_device_forget(&device_id);
        return if grant.watch { unwritten() } else { turned_away(state, install_id) };
    }
    tracing::info!(%device_id, %install_id, "viewer: one of my computers connected by its list");
    let actor = ViewerActor { device_id: device_id.clone(), name: name.to_string(), kind: DeviceKind::Computer, user: None };
    audit::record(&actor, "pair", "", Proof::Install, None, None);
    lan_computers::in_use(state, install_id);
    Json(json!({
        "token": token,
        "device_id": device_id,
        "hostname": state.hostname,
        "channel": crate::backend::reactive::registry::local_channel_id(),
        "version": state.version,
    }))
    .into_response()
}
