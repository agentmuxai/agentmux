// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Another computer as a paired device (docs/specs/SPEC_REMOTE_PANES_WATCH_AND_DRIVE_AN_AGENT_ON_ANOTHER_COMPUTER_2026_11_20.md
//! §5.1): it pairs on the same listener as a phone, as `device_kind: "computer"`, and is let in only while this
//! computer's person allows computers (`viewer:allowcomputers`, off by default, a setting only the person changes).
//! While it is off a computer can't pair, a paired one is refused at every route, and a feed it has open ends at its
//! next event or heartbeat. Phones are not affected.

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

/// Whether a device of `kind` is let in now.
pub(crate) fn kind_admitted(state: &AppState, kind: DeviceKind) -> bool {
    kind == DeviceKind::Phone || computers_allowed(state)
}

/// Whether an open feed of the paired device `device_id` goes on: false only for a computer once its host's person
/// stopped allowing computers. A device whose row is gone was revoked, and revoking closes its feeds itself, silently
/// (`revoke_impl`); a read that fails now is not a reason to end a feed (the device's next request is refused by
/// [`admit`] if the store still can't be read).
pub(crate) fn device_admitted(state: &AppState, device_id: &str) -> bool {
    match state.mstore.viewer_device_get(device_id) {
        Ok(Some(device)) => kind_admitted(state, device.kind),
        Ok(None) | Err(_) => true,
    }
}

/// What a computer is told when it asks for a route of this computer that isn't an agent's, as `reason`.
pub(crate) const NOT_FOR_COMPUTERS: &str = "not_for_computers";

/// Whether a computer may ask for `path`: who this is and an agent's list, feed and input. Nothing else of this
/// computer (its terminals, processes, panes or system figures) is reachable from a remote pane (§5.3).
fn open_to_computers(path: &str) -> bool {
    match path.strip_prefix("/agentmux/viewer/") {
        Some("hello" | "agents") => true,
        Some(rest) => rest
            .strip_prefix("agents/")
            .and_then(|r| r.split_once('/'))
            .is_some_and(|(name, route)| !name.is_empty() && matches!(route, "feed" | "input")),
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
    if !kind_admitted(state, kind) {
        return Some(refused());
    }
    if kind == DeviceKind::Computer && !open_to_computers(path) {
        let body = json!({ "error": "a computer may watch this computer's agents, nothing else", "reason": NOT_FOR_COMPUTERS });
        return Some((StatusCode::FORBIDDEN, Json(body)).into_response());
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
