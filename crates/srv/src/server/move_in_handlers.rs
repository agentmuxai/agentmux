// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The Move in panel's routes: what stores exist, the read-only dry run, and what the last one found
//! (SPEC_MOVE_IN_MIGRATION_2026_12_11.md §5, §6.4, §14).
//!
//! A dry run reads and reports: it writes only its own plan under the AgentMux data directory, never a
//! source, and returns the same inventory the panel shows. An agent asks the same routes the panel does
//! (§15), so nothing here is a second implementation of the scan.

use std::path::PathBuf;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::backend::base::get_mux_data_dir;
use crate::backend::move_in::{inventory, plan, stores};
use crate::server::AppState;

/// What the panel sends for a dry run. Every field is optional: the panel sends what the person chose, and
/// a missing choice means the defaults (every store, no extra folder, no model, no exclusion).
#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DryRunBody {
    /// The store ids the person left checked; empty means every store.
    #[serde(default)]
    tools: Vec<String>,
    /// Folders the person added: repositories, and a folder holding export zips.
    #[serde(default)]
    extra_folders: Vec<String>,
    /// Paths never read.
    #[serde(default)]
    exclusions: Vec<String>,
    /// Whether a later step may use a model. The dry run itself never does.
    #[serde(default)]
    model: bool,
}

fn fail(status: StatusCode, why: &str) -> Response {
    (status, Json(json!({ "ok": false, "error": why }))).into_response()
}

/// The stores this build knows, with the paths they resolve to here and what each can give. Reads the disk
/// for existence only; nothing is opened.
pub(crate) async fn handle_stores(_state: State<AppState>) -> Response {
    let joined = tokio::task::spawn_blocking(|| {
        let home = stores::Home::current();
        let list: Vec<Value> = stores::discover(&home)
            .into_iter()
            .map(|store| {
                json!({
                    "id": store.tool.id(),
                    "label": store.tool.label(),
                    "capability": store.tool.capability().name(),
                    "limitNote": store.tool.limit_note(),
                    "found": store.found,
                    "repoLevel": store.tool.repo_level(),
                    "paths": store.paths.iter().map(|p| p.to_string_lossy()).collect::<Vec<_>>(),
                })
            })
            .collect();
        json!({ "ok": true, "os": home.os.name(), "stores": list })
    })
    .await;
    match joined {
        Ok(value) => Json(value).into_response(),
        Err(e) => fail(StatusCode::INTERNAL_SERVER_ERROR, &format!("the stores could not be read: {e}")),
    }
}

/// The dry run: discovery and inventory over the chosen stores and folders, written as a plan and
/// returned. The scan runs off the async runtime (it touches the disk), and nothing it reads is changed.
pub(crate) async fn handle_inventory(_state: State<AppState>, Json(body): Json<DryRunBody>) -> Response {
    let mut tools = Vec::new();
    for id in &body.tools {
        match stores::Tool::ALL.iter().find(|t| t.id() == id) {
            Some(tool) => tools.push(*tool),
            None => return fail(StatusCode::BAD_REQUEST, &format!("no store called {id}")),
        }
    }
    let mut extra_folders = Vec::new();
    for folder in &body.extra_folders {
        let path = PathBuf::from(folder);
        if !path.exists() {
            return fail(StatusCode::BAD_REQUEST, &format!("the folder does not exist: {folder}"));
        }
        extra_folders.push(path);
    }
    let request = inventory::Request {
        home: stores::Home::current(),
        extra_folders,
        exclusions: body.exclusions.clone(),
        tools,
        consent: plan::Consent {
            model: body.model,
            tools: body.tools.clone(),
            extra_folders: body.extra_folders.clone(),
            exclusions: body.exclusions.clone(),
        },
        now_ms: agentmux_common::time::now_ms(),
    };
    let data_dir = get_mux_data_dir();
    let joined = tokio::task::spawn_blocking(move || {
        let inventory = inventory::scan(&request);
        plan::write(&data_dir, &inventory).map(|plan| json!({ "ok": true, "inventory": inventory, "plan": plan }))
    })
    .await;
    match joined {
        Ok(Ok(value)) => Json(value).into_response(),
        Ok(Err(e)) => fail(StatusCode::INTERNAL_SERVER_ERROR, &format!("the dry run finished but its report could not be written: {e}")),
        Err(e) => fail(StatusCode::INTERNAL_SERVER_ERROR, &format!("the dry run failed: {e}")),
    }
}

/// The last dry run's inventory, for a panel that opens after one ran.
pub(crate) async fn handle_status(_state: State<AppState>) -> Response {
    let data_dir = get_mux_data_dir();
    let joined = tokio::task::spawn_blocking(move || plan::read_last(&data_dir)).await;
    match joined {
        Ok(Some(inventory)) => Json(json!({ "ok": true, "inventory": inventory })).into_response(),
        Ok(None) => Json(json!({ "ok": true, "inventory": null })).into_response(),
        Err(e) => fail(StatusCode::INTERNAL_SERVER_ERROR, &format!("the last dry run could not be read: {e}")),
    }
}
