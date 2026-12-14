// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The Move in Vault list (§7.5, §14.1): the requests for secrets withheld at ingest, synced into the Vault's
//! ordinary request list, and the panel's defer/resume/dismiss actions. The values stay in the plan's host-only
//! file; only the person's Vault form can read one, through the host's Vault operation.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::backend::base::get_mux_data_dir;
use crate::backend::move_in::vault_store;

use super::move_in_handlers::plan_id_of;
use super::AppState;

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct VaultActionBody {
    #[serde(default)]
    plan_id: String,
    #[serde(default)]
    request_id: String,
    #[serde(default)]
    action: String,
}

fn fail(status: StatusCode, why: &str) -> Response {
    (status, Json(json!({ "ok": false, "error": why }))).into_response()
}

/// Defer, resume or dismiss one Move in Vault request. The request file is the record; the Vault pane's
/// request list is kept in step with it (the ordinary Vault create/decline operations mark filled/dismissed
/// too, through the same file).
pub(crate) async fn handle_vault_action(State(state): State<AppState>, Json(body): Json<VaultActionBody>) -> Response {
    let data_dir = get_mux_data_dir();
    let plan_id = match plan_id_of(&data_dir, &body.plan_id) {
        Ok(id) => id,
        Err(e) => return fail(StatusCode::BAD_REQUEST, &e),
    };
    let id = body.request_id.trim().to_string();
    if vault_store::parse_request_id(&id).is_none() {
        return fail(StatusCode::BAD_REQUEST, "that is not a Move in Vault request");
    }
    let action = body.action.trim().to_string();
    let store = state.identity_store.clone();
    let now = agentmux_common::time::now_ms();
    let result = tokio::task::spawn_blocking(move || -> Result<Value, String> {
        let record = match action.as_str() {
            "defer" => vault_store::mark_status(&data_dir, &plan_id, &id, vault_store::DEFERRED, None, now)?,
            "resume" => vault_store::mark_status(&data_dir, &plan_id, &id, vault_store::PENDING, None, now)?,
            "dismiss" => {
                let record = vault_store::mark_status(&data_dir, &plan_id, &id, vault_store::DISMISSED, None, now)?;
                if let Some(found) = &record {
                    crate::backend::vault::record(
                        &store,
                        "",
                        &found.label,
                        crate::backend::vault::PERSON,
                        "declined a request",
                        vault_store::AGENT,
                        "declined",
                    );
                }
                record
            }
            other => return Err(format!("unknown action {other:?}; defer, resume or dismiss")),
        };
        let Some(record) = record else { return Err("that Vault request is not in this plan".to_string()) };
        vault_store::sync_plan(&data_dir, &plan_id)?;
        let requests = vault_store::read_requests(&data_dir, &plan_id)?;
        Ok(json!({ "ok": true, "planId": plan_id, "request": record, "requests": requests.requests }))
    })
    .await;
    match result {
        Ok(Ok(value)) => {
            crate::server::vault_handlers::publish(&state);
            Json(value).into_response()
        }
        Ok(Err(e)) => fail(StatusCode::BAD_REQUEST, &e),
        Err(e) => fail(StatusCode::INTERNAL_SERVER_ERROR, &format!("the Vault request could not be changed: {e}")),
    }
}

/// The plan's Vault request records, synced into the Vault pane's list.
pub(crate) fn requests_for(data_dir: &std::path::Path, plan_id: &str) -> Vec<vault_store::VaultRequestRecord> {
    let _ = vault_store::sync_plan(data_dir, plan_id);
    vault_store::read_requests(data_dir, plan_id).map(|f| f.requests).unwrap_or_default()
}
