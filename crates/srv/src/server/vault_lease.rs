// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `POST /api/v1/vault/lease`: an agent asks to be able to sign in with a login without being asked each time
//! (docs/specs/SPEC_AGENT_SIGN_IN_AUTONOMY_2026_12_12.md §3 and §5). A login the person tagged `test-account` gives its lease
//! at once, with the tag's limits; any other login waits for the person's card in the Vault pane, and a login flagged `master` is never
//! leased. The agent learns the lease's id, its sites and its limits: never a user name, a password or a code, which the
//! browser types when the agent signs in.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Deserialize;
use serde_json::json;

use super::vault_handlers::{asking_agent, publish};
use super::AppState;
use crate::backend::vault::leases::{self, Refusal};

#[derive(Debug, Deserialize)]
pub(crate) struct LeaseBody {
    /// The login to lease (`list` shows them).
    #[serde(default)]
    id: Option<String>,
    /// The sites to lease it for: exact origins among the login's own; none means all of them.
    #[serde(default)]
    sites: Vec<String>,
    /// Why the agent needs it: required.
    #[serde(default)]
    reason: Option<String>,
    /// The asking agent's signed identity: a name in the body proves nothing.
    #[serde(default)]
    auth: Option<agentmux_common::api_types::UiAutomationAuth>,
}

fn error(status: StatusCode, message: impl Into<String>) -> Response {
    (status, Json(json!({ "error": message.into() }))).into_response()
}

/// The answer while the person's card waits: not a refusal, and not a lease yet.
fn pending(request: &str) -> Response {
    (StatusCode::ACCEPTED, Json(json!({ "status": "pending", "request": request, "next": leases::PENDING_TEXT }))).into_response()
}

/// `POST /api/v1/vault/lease`.
pub(crate) async fn handle_vault_lease(State(state): State<AppState>, caller: Option<axum::Extension<super::caller::Caller>>, Json(body): Json<LeaseBody>) -> Response {
    let (agent, pane) = asking_agent(&state, caller.as_deref(), body.auth.as_ref());
    if pane.is_none() {
        return error(StatusCode::FORBIDDEN, "a lease is for the agent that proved who it is (its token or its signed identity, neither of which verified): respawn the agent if it has neither");
    }
    let uid = state.reactive_handler.get_agent(&agent).and_then(|a| a.uid).unwrap_or_default();
    let Some(id) = body.id.map(|i| i.trim().to_string()).filter(|i| !i.is_empty()) else {
        return error(StatusCode::BAD_REQUEST, "lease needs an id: the login to be leased (list shows them)");
    };
    let (store, who, who_uid, sites, reason) = (state.identity_store.clone(), agent.clone(), uid, body.sites, body.reason);
    let asked = tokio::task::spawn_blocking(move || leases::ask(&store, &id, &who, &who_uid, &sites, reason.as_deref())).await;
    let issued = match asked {
        Ok(Ok(issued)) => issued,
        Ok(Err(Refusal::Pending(request))) => {
            // The person's card is in the pane now.
            publish(&state);
            return pending(&request);
        }
        Ok(Err(Refusal::No(why))) if why.starts_with("no entry") => return error(StatusCode::NOT_FOUND, why),
        Ok(Err(Refusal::No(why))) => return error(StatusCode::BAD_REQUEST, why),
        Err(e) => return error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    };
    publish(&state);
    let lease = issued.lease;
    let minutes = ((lease.expires_at - agentmux_common::time::now_ms()) / 60_000).max(0);
    Json(json!({
        "status": "leased",
        "lease": lease.id,
        "entry": lease.entry_id,
        "sites": leases::sites_of(&lease),
        "expires_in_minutes": minutes,
        "cap_per_day": lease.cap_per_day,
        "already": issued.already,
        "next": "sign in with Browser signin (the entry and a reason): the browser types the login and nobody is asked while the lease holds; you never see the password",
    }))
    .into_response()
}
