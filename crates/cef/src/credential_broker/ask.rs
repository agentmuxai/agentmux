// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The saved-sign-in question, drawn inside the browser pane that asked.
//!
//! The yes is remembered for that profile, origin and realm (not the
//! password). A first use is allow-once and is not remembered. A
//! subresource is answered from a remembered yes, or cancelled with no
//! question and no notice to an agent.

use std::sync::Arc;

use crate::state::AppState;

use super::approval::{self, Panel, ResolvedApproval};
use super::{answer_approved, call_credential_service, fall_through_noticed, fall_through_to, is_first_use, is_granted, tell_parked};

const ASK_EVENT: &str = "browser-pane-credential-approval";
const CLEAR_EVENT: &str = "browser-pane-credential-approval-clear";
pub(super) const PANEL_PREFIX: &str = "panel:";

pub(super) fn quiet_cancel(request_id: &str, origin: &str) {
    tracing::info!("[credential-broker] subresource challenge origin={origin} cancelled with no prompt");
    if let Some(cb) = crate::browser_pane::auth::take(request_id) {
        use cef::ImplAuthCallback;
        cb.cancel();
    }
}

fn miss(state: &Arc<AppState>, request_id: &str, block_id: &str, origin: &str, host: &str, port: i32, realm: &str, is_proxy: bool, subresource: bool) {
    if subresource {
        quiet_cancel(request_id, origin);
    } else {
        fall_through_noticed(state, block_id, request_id, origin, host, port, realm, is_proxy);
    }
}

pub(super) async fn finish(
    state: Arc<AppState>,
    request_id: String,
    block_id: String,
    identity_id: String,
    origin: String,
    host: String,
    port: i32,
    realm: String,
    is_proxy: bool,
    subresource: bool,
) {
    let lookup = match call_credential_service(
        &state,
        "Lookup",
        serde_json::json!({ "identity_id": identity_id, "origin": origin, "realm": realm, "is_proxy": is_proxy }),
    )
    .await
    {
        Ok(data) => data,
        Err(e) => {
            tracing::warn!("[credential-broker] Lookup failed: {e}");
            miss(&state, &request_id, &block_id, &origin, &host, port, &realm, is_proxy, subresource);
            return;
        }
    };
    let found = lookup.get("found").and_then(|v| v.as_bool()).unwrap_or(false);
    if found && is_granted(&lookup) {
        super::answer_granted(&state, &identity_id, &origin, &host, port, &realm, is_proxy, request_id, block_id).await;
        return;
    }
    if subresource {
        quiet_cancel(&request_id, &origin);
        return;
    }
    if !found {
        fall_through_noticed(&state, &block_id, &request_id, &origin, &host, port, &realm, is_proxy);
        return;
    }
    ask_person(&state, &lookup, &identity_id, &request_id, &block_id, &origin, &host, port, &realm, is_proxy);
}

fn ask_person(
    state: &Arc<AppState>,
    lookup: &serde_json::Value,
    identity_id: &str,
    request_id: &str,
    block_id: &str,
    origin: &str,
    host: &str,
    port: i32,
    realm: &str,
    is_proxy: bool,
) {
    // The page moved on while the Vault was asked: there is no question.
    if !crate::browser_pane::auth::is_parked(request_id) {
        return;
    }
    crate::client::agent_notice::auth_notice(state, block_id, "auth_waiting_approval", origin, host, port, realm, is_proxy);
    let masked = lookup.get("username").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let first = is_first_use(lookup);
    let saved_site = (lookup.get("extra_site").and_then(|v| v.as_bool()) == Some(true))
        .then(|| lookup.get("saved_site").and_then(|v| v.as_str()).unwrap_or("").to_string());
    match approval::reserve_or_join(identity_id, origin, host, port, realm, is_proxy, request_id.to_string(), block_id.to_string()) {
        approval::Reservation::Joined => {
            if let Some(panel) = approval::panel_for_block(block_id) {
                emit_ask(state, block_id, &panel);
            }
        }
        approval::Reservation::New { approval_id } => {
            open_panel(state, &approval_id, request_id, block_id, origin, host, port, realm, is_proxy, &masked, first, saved_site);
        }
    }
}

fn open_panel(
    state: &Arc<AppState>,
    approval_id: &str,
    request_id: &str,
    block_id: &str,
    origin: &str,
    host: &str,
    port: i32,
    realm: &str,
    is_proxy: bool,
    masked: &str,
    first_use: bool,
    saved_site: Option<String>,
) {
    let Some((panel, blocks)) = approval::note_ask(approval_id, masked.to_string(), first_use, saved_site) else {
        fall_through_to(state, block_id, request_id, origin, host, port, realm, is_proxy);
        return;
    };
    for block in &blocks {
        emit_ask(state, block, &panel);
    }
    if !approval::finalize_window(approval_id, format!("{PANEL_PREFIX}{approval_id}")) {
        emit_clear(state, approval_id);
        fall_through_to(state, block_id, request_id, origin, host, port, realm, is_proxy);
    }
}

fn emit_ask(state: &Arc<AppState>, block_id: &str, panel: &Panel) {
    crate::events::emit_event_to_top_level_windows(state, ASK_EVENT, &panel_json(block_id, panel));
}

fn emit_clear(state: &Arc<AppState>, approval_id: &str) {
    crate::events::emit_event_to_top_level_windows(state, CLEAR_EVENT, &serde_json::json!({ "approval_id": approval_id }));
}

fn panel_json(block_id: &str, panel: &Panel) -> serde_json::Value {
    serde_json::json!({
        "block_id": block_id,
        "approval_id": panel.approval_id,
        "origin": panel.origin,
        "realm": panel.realm,
        "is_proxy": panel.is_proxy,
        "masked_username": panel.masked_username,
        "first_use": panel.first_use,
        "extra_site": panel.saved_site.is_some(),
        "saved_site": panel.saved_site.as_deref().unwrap_or(""),
    })
}

/// Take one pane off a question: it removes its card, and any other pane on the question keeps drawing it.
pub(crate) fn clear_in(state: &Arc<AppState>, approval_id: &str, block_id: &str) {
    let payload = serde_json::json!({ "approval_id": approval_id, "block_id": block_id });
    crate::events::emit_event_to_top_level_windows(state, CLEAR_EVENT, &payload);
}

/// Take down the question that asked: clearing a pane panel tells the pane to remove it.
pub fn close_surface(state: &Arc<AppState>, window_id: &str) {
    if let Some(approval_id) = window_id.strip_prefix(PANEL_PREFIX) {
        emit_clear(state, approval_id);
    }
}

pub async fn decide(state: &Arc<AppState>, args: &serde_json::Value) -> Result<serde_json::Value, String> {
    let approval_id = args.get("approval_id").and_then(|v| v.as_str()).unwrap_or("");
    let approve = args.get("approve").and_then(|v| v.as_bool()).unwrap_or(false);
    tracing::info!("[credential-broker] approval_decide approval_id={approval_id} approve={approve}");
    let Some(resolved) = approval::take(approval_id) else {
        tracing::warn!("[credential-broker] decide for unknown approval_id {approval_id}");
        return Ok(serde_json::json!(false));
    };
    if approve {
        // A first use is allow-once: the realm may be recorded if the site
        // accepts it, and the yes is not kept for the next challenge.
        if !resolved.first_use {
            remember_yes(state, &resolved).await;
        }
        answer_approved(state, &resolved).await;
    } else {
        forget_yes(state, &resolved).await;
        deny(state, &resolved);
    }
    if let Some(window_id) = resolved.window_id.as_deref() {
        close_surface(state, window_id);
    }
    Ok(serde_json::json!(true))
}

fn deny(state: &Arc<AppState>, resolved: &ResolvedApproval) {
    use cef::ImplAuthCallback;
    for parked in &resolved.auth_requests {
        if let Some(cb) = crate::browser_pane::auth::take(&parked.request_id) {
            cb.cancel();
            tell_parked(state, parked, "auth_denied", resolved);
        }
    }
}

fn space_of(resolved: &ResolvedApproval) -> serde_json::Value {
    serde_json::json!({
        "identity_id": resolved.identity_id,
        "origin": resolved.origin,
        "realm": resolved.realm,
        "is_proxy": resolved.is_proxy,
    })
}

async fn remember_yes(state: &Arc<AppState>, resolved: &ResolvedApproval) {
    if let Err(e) = call_credential_service(state, "Remember", space_of(resolved)).await {
        tracing::warn!("[credential-broker] could not remember the approval: {e}");
    }
}

async fn forget_yes(state: &Arc<AppState>, resolved: &ResolvedApproval) {
    if let Err(e) = call_credential_service(state, "Forget", space_of(resolved)).await {
        tracing::warn!("[credential-broker] could not forget the approval: {e}");
    }
}

/// Questions still open in `block_id`, so a pane that mounts after the
/// event can draw them.
pub fn pending(args: &serde_json::Value) -> serde_json::Value {
    let block_id = args.get("block_id").and_then(|v| v.as_str()).unwrap_or("");
    let rows: Vec<serde_json::Value> = approval::panels_for_block(block_id).iter().map(|panel| panel_json(block_id, panel)).collect();
    serde_json::Value::Array(rows)
}
