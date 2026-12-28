// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Another computer as a paired device (docs/specs/SPEC_REMOTE_PANES_WATCH_AND_DRIVE_AN_AGENT_ON_ANOTHER_COMPUTER_2026_11_20.md
//! §5.1): it pairs on the same listener as a phone, as `device_kind: "computer"`, and is let in only while this
//! computer's person allows computers (`viewer:allowcomputers`, off by default, a setting only the person changes).
//! While it is off a computer can't pair, a paired one is refused at every route, and a feed it has open ends at its
//! next event or heartbeat. Phones are not affected.
//!
//! A computer of mine that this computer's person ticked Watch for is let in by its list instead
//! (`server::lan_computers`, docs/specs/SPEC_ONE_LAN_PAIRING_WITH_A_FEATURE_LIST_2026_12_26.md): `viewer:allowcomputers`
//! is about computers paired by link, and `viewer:blockcomputers` refuses both.

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::json;

use crate::backend::storage::viewer_devices::DeviceKind;
use crate::server::AppState;

/// The setting: whether other computers may pair with this one and watch its agents.
pub(crate) const SETTING_ALLOW_COMPUTERS: &str = "viewer:allowcomputers";

/// What a refused computer is told, as `reason`.
pub(crate) const COMPUTERS_OFF: &str = "computers_off";

/// The capability a host advertises in `hello` once it serves remote panes (§7, version mismatch).
pub(crate) const REMOTE_PANES_VERSION: u32 = 1;

/// Whether this computer's person lets other computers watch its agents.
pub(crate) fn computers_allowed(state: &AppState) -> bool {
    state
        .config_watcher
        .get_settings()
        .extra
        .get(SETTING_ALLOW_COMPUTERS)
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
}

/// Whether a device of `kind` that no list stands for (a phone, or a computer paired by link) is let in now.
pub(crate) fn kind_admitted(state: &AppState, kind: DeviceKind) -> bool {
    kind == DeviceKind::Phone || (computers_allowed(state) && !crate::server::lan_computers::blocked(state))
}

/// The computer of mine a paired device stands for, when a list let it in. `Err` when that can't be read.
pub(crate) fn listed_computer(state: &AppState, device_id: &str) -> Result<Option<String>, ()> {
    let Some(wan) = crate::server::lan_computers::identity(state) else { return Ok(None) };
    wan.lan_grant_device_install(device_id).map_err(|_| ())
}

/// Whether the device `device_id`, of `kind`, is let in now: by its computer's list when it has one.
fn device_let_in(state: &AppState, device_id: &str, kind: DeviceKind) -> bool {
    if kind == DeviceKind::Phone {
        return true;
    }
    match listed_computer(state, device_id) {
        Ok(Some(install_id)) => crate::server::lan_computers::allowed_now(state, &install_id).watch,
        Ok(None) => kind_admitted(state, kind),
        Err(()) => false,
    }
}

/// Whether the device `device_id` may send and stop, as far as a list decides it: true for a device no list stands for,
/// whose own grant then decides.
pub(crate) fn list_lets_it_drive(state: &AppState, device_id: &str) -> bool {
    match listed_computer(state, device_id) {
        Ok(Some(install_id)) => crate::server::lan_computers::allowed_now(state, &install_id).drive,
        Ok(None) => true,
        Err(()) => false,
    }
}

/// Ask the gate about the computer behind `device_id`, when a list let it in, before [`admit`] decides.
pub(crate) async fn refresh(state: &AppState, device_id: &str) {
    if let Ok(Some(install_id)) = listed_computer(state, device_id) {
        crate::server::lan_computers::refresh(state, &install_id).await;
    }
}

/// Whether an open feed of the paired device `device_id` goes on: false only for a computer once its host's person
/// stopped allowing computers. A device whose row is gone was revoked, and revoking closes its feeds itself, silently
/// (`revoke_impl`); a read that fails now is not a reason to end a feed (the device's next request is refused by
/// [`admit`] if the store still can't be read).
pub(crate) fn device_admitted(state: &AppState, device_id: &str) -> bool {
    match state.mstore.viewer_device_get(device_id) {
        Ok(Some(device)) => device_let_in(state, device_id, device.kind),
        Ok(None) | Err(_) => true,
    }
}

/// What a computer is told when it asks for a route of this computer that isn't an agent's, as `reason`.
pub(crate) const NOT_FOR_COMPUTERS: &str = "not_for_computers";

/// Whether a computer may ask for `path`: who this is and an agent's list, feed, history, attachments and input.
/// Nothing else of this
/// computer (its terminals, processes, panes or system figures) is reachable from a remote pane (§5.3).
fn open_to_computers(path: &str) -> bool {
    match path.strip_prefix("/agentmux/viewer/") {
        Some("hello" | "agents") => true,
        Some(rest) => rest
            .strip_prefix("agents/")
            .and_then(|r| r.split_once('/'))
            .is_some_and(|(name, route)| {
                let attachment = route.strip_prefix("attachments/").is_some_and(|id| !id.is_empty() && !id.contains('/'));
                !name.is_empty() && (attachment || matches!(route, "feed" | "history" | "input"))
            }),
        None => false,
    }
}

/// The answer, when the paired device `device_id` may not have `path` now: a computer while computers are
/// not allowed, or a computer asking for a route that isn't an agent's. A device that can't be read is refused.
pub(crate) fn admit(state: &AppState, device_id: &str, path: &str) -> Option<Response> {
    let kind = match state.mstore.viewer_device_get(device_id) {
        Ok(Some(device)) => device.kind,
        _ => {
            let body = json!({ "error": "the paired device could not be read; try again" });
            return Some((StatusCode::SERVICE_UNAVAILABLE, Json(body)).into_response());
        }
    };
    if !device_let_in(state, device_id, kind) {
        return Some(refused());
    }
    if kind == DeviceKind::Computer && !open_to_computers(path) {
        let body = json!({ "error": "a computer may watch this computer's agents, nothing else", "reason": NOT_FOR_COMPUTERS });
        return Some((StatusCode::FORBIDDEN, Json(body)).into_response());
    }
    None
}

fn refuse(status: StatusCode, reason: &str, error: &str) -> Option<Response> {
    Some((status, Json(json!({ "error": error, "reason": reason }))).into_response())
}

/// The answer, when a read of the paired device `device_id` for `path` (a feed open, or a history page or an
/// attachment with its query) is not signed as a computer's must be
/// (§3: `signing::open_signed_text`, by the key the computer paired with, over this computer's certificate
/// fingerprint, fresh, and with a nonce it hasn't used). A phone's open needs no signature, as before.
pub(crate) fn refuse_unsigned_open(state: &AppState, device_id: &str, path: &str, headers: &axum::http::HeaderMap) -> Option<Response> {
    use crate::backend::viewer::signing::{self, DeviceKey};
    let device = match state.mstore.viewer_device_get(device_id) {
        Ok(Some(device)) => device,
        Ok(None) => return refuse(StatusCode::UNAUTHORIZED, "revoked", "this device is no longer paired"),
        Err(_) => return refuse(StatusCode::SERVICE_UNAVAILABLE, "", "the paired device could not be read; try again"),
    };
    if device.kind != DeviceKind::Computer {
        return None;
    }
    let Ok(key) = DeviceKey::parse(&device.device_key) else {
        return refuse(StatusCode::FORBIDDEN, "pair_again", "this computer paired without a key: pair it again");
    };
    let header = |name: &str| headers.get(name).and_then(|v| v.to_str().ok()).map(str::trim);
    let (Some(timestamp), Some(nonce), Some(signature)) =
        (header(signing::TIMESTAMP_HEADER), header(signing::NONCE_HEADER), header(signing::SIGNATURE_HEADER))
    else {
        return refuse(StatusCode::FORBIDDEN, "bad_signature", "a computer's reads must be signed");
    };
    let (Ok(timestamp_ms), true) = (timestamp.parse::<i64>(), signing::nonce_shape_ok(nonce)) else {
        return refuse(StatusCode::FORBIDDEN, "bad_signature", "the signing time or the nonce is malformed");
    };
    let Ok(tls) = state.viewer.tls() else {
        return refuse(StatusCode::SERVICE_UNAVAILABLE, "", "this computer's certificate is not ready");
    };
    let signed = signing::open_signed_text("GET", path, timestamp_ms, nonce, &tls.fingerprint);
    if !key.verifies(signed.as_bytes(), signature) {
        tracing::warn!(device = %device_id, "viewer feed: a computer's open did not verify");
        return refuse(StatusCode::FORBIDDEN, "bad_signature", "the signature does not verify");
    }
    let now = agentmux_common::time::now_ms();
    if !signing::fresh(timestamp_ms, now) {
        return refuse(StatusCode::FORBIDDEN, "stale_timestamp", "the two computers' clocks differ by more than a minute");
    }
    if !state.viewer.nonces.lock().first_use(device_id, nonce, now) {
        tracing::warn!(device = %device_id, "viewer feed: a computer's open was replayed");
        return refuse(StatusCode::FORBIDDEN, "replayed", "this signed open was already used");
    }
    None
}

/// The answer to a computer while computers are not allowed.
pub(crate) fn refused() -> Response {
    (
        StatusCode::FORBIDDEN,
        Json(json!({
            "error": "this computer doesn't let other computers watch its agents; its person can allow it in Settings",
            "reason": COMPUTERS_OFF,
        })),
    )
        .into_response()
}
