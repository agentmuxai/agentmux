// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `POST /api/v1/vault/{archive,merge}`: an agent tidies the Vault, restorably
//! (docs/specs/SPEC_VAULT_AGENTS_FIND_CREDENTIALS_SAVE_WITHOUT_CARDS_TIDY_AND_IN_PANE_CARDS_2026_12_09.md §5). Nobody is
//! asked: the history line (agent and reason) is the record and the strip shows the person the change with Undo. An entry that
//! other agents share, or a model route or a drone reads, is archived only with `force`. Never a value.

use std::collections::HashMap;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Deserialize;
use serde_json::json;

use super::vault_handlers::{asking_agent, publish};
use super::AppState;
use crate::backend::vault::pace;
use crate::backend::vault::tidy::{self, ArchiveRequest, MergeRequest};

type Auth = Option<agentmux_common::api_types::UiAutomationAuth>;

fn error(status: StatusCode, message: impl Into<String>) -> Response {
    (status, Json(json!({ "error": message.into() }))).into_response()
}

#[derive(Debug, Deserialize)]
pub(crate) struct ArchiveBody {
    #[serde(flatten)]
    request: ArchiveRequest,
    #[serde(default)]
    auth: Auth,
}

#[derive(Debug, Deserialize)]
pub(crate) struct MergeBody {
    #[serde(flatten)]
    request: MergeRequest,
    #[serde(default)]
    auth: Auth,
}

/// Whether a drone's credential references name entry `id`: a reference is `id` or `id.part`.
fn names(references: &[String], id: &str) -> bool {
    references.iter().any(|r| crate::backend::vault::slots::split(r).0 == id)
}

/// The drones that read each of `ids`, by name, so an archive can say who would be stopped.
fn drones_reading(state: &AppState, ids: &[String]) -> HashMap<String, Vec<String>> {
    let mut out: HashMap<String, Vec<String>> = HashMap::new();
    let Ok(drones) = super::drone_handlers::list_drones(state) else { return out };
    for drone in drones {
        let read = super::drone_agent::tree_entries(state, &drone.graph);
        for id in ids.iter().filter(|id| names(&read, id)) {
            out.entry(id.clone()).or_default().push(format!("the drone {}", drone.name));
        }
    }
    out
}

/// Runs one tidy call as the verified asking agent: the pace is spent first and given back when the call is refused.
async fn tidy_call(
    state: AppState,
    caller: Option<axum::Extension<super::caller::Caller>>,
    auth: Auth,
    what: &'static str,
    ids: Vec<String>,
    run: impl FnOnce(&crate::backend::storage::store::Store, &str, Option<&str>, &HashMap<String, Vec<String>>) -> Result<serde_json::Value, String> + Send + 'static,
) -> Response {
    let (agent, pane) = asking_agent(&state, caller.as_deref(), auth.as_ref());
    if pane.is_none() {
        return error(StatusCode::FORBIDDEN, format!("{what} needs to know which agent asks (its token or its signed identity, neither of which verified): the Vault records who tidied each entry; respawn the agent if it has neither"));
    }
    let spent = [pace::Act::Edit];
    if let Err(why) = pace::admit(&agent, &spent) {
        return error(StatusCode::TOO_MANY_REQUESTS, why);
    }
    let uid = state.reactive_handler.get_agent(&agent).and_then(|a| a.uid);
    let (store, by, st) = (state.identity_store.clone(), agent.clone(), state.clone());
    let result = tokio::task::spawn_blocking(move || {
        let used = drones_reading(&st, &ids);
        run(&store, &by, uid.as_deref(), &used)
    })
    .await
    .unwrap_or_else(|e| Err(e.to_string()));
    match result {
        Ok(out) => {
            publish(&state);
            Json(out).into_response()
        }
        Err(e) => {
            pace::refund(&agent, &spent);
            let status = if e.starts_with("no entry") { StatusCode::NOT_FOUND } else { StatusCode::BAD_REQUEST };
            error(status, e)
        }
    }
}

/// `POST /api/v1/vault/archive`
pub(crate) async fn handle_vault_archive(State(state): State<AppState>, caller: Option<axum::Extension<super::caller::Caller>>, Json(body): Json<ArchiveBody>) -> Response {
    let request = body.request;
    let ids = vec![request.id.trim().to_string()];
    tidy_call(state, caller, body.auth, "archive", ids, move |store, agent, uid, used| {
        let extra = used.get(request.id.trim()).cloned().unwrap_or_default();
        let done = tidy::archive(store, &request, agent, uid, &extra)?;
        serde_json::to_value(done).map_err(|e| e.to_string())
    })
    .await
}

/// `POST /api/v1/vault/merge`
pub(crate) async fn handle_vault_merge(State(state): State<AppState>, caller: Option<axum::Extension<super::caller::Caller>>, Json(body): Json<MergeBody>) -> Response {
    let request = body.request;
    let ids = request.ids.iter().map(|i| i.trim().to_string()).collect();
    tidy_call(state, caller, body.auth, "merge", ids, move |store, agent, _uid, used| {
        let merged = tidy::merge(store, &request, agent, used)?;
        serde_json::to_value(merged).map_err(|e| e.to_string())
    })
    .await
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_drones_reference_to_a_part_of_an_entry_is_a_reference_to_the_entry() {
        let read = ["login-db.password".to_string(), "api-key-deploy".to_string()];
        assert!(super::names(&read, "login-db"));
        assert!(super::names(&read, "api-key-deploy"));
        assert!(!super::names(&read, "login"));
        assert!(!super::names(&read, "api-key"));
    }
}
