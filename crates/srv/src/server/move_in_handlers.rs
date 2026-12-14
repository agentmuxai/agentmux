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
use crate::backend::move_in::{domains, ingest, inventory, plan, stores, team};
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

/// What the panel sends to import: the plan to import, or nothing for the last dry run.
#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct IngestBody {
    #[serde(default)]
    plan_id: String,
}

/// What the panel sends to group the work: the plan, or nothing for the last dry run.
#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DomainsBody {
    #[serde(default)]
    plan_id: String,
}

/// What the panel sends to change the map: the plan, and the edit.
#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DomainsEditBody {
    #[serde(default)]
    plan_id: String,
    #[serde(default)]
    edit: Option<domains::Edit>,
}

/// What the panel sends for the team proposal: the plan, or nothing for the last dry run.
#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TeamBody {
    #[serde(default)]
    plan_id: String,
}

/// What the panel sends to change the team: the plan, and the edit.
#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TeamEditBody {
    #[serde(default)]
    plan_id: String,
    #[serde(default)]
    edit: Option<team::Edit>,
}

fn fail(status: StatusCode, why: &str) -> Response {
    (status, Json(json!({ "ok": false, "error": why }))).into_response()
}

/// One lock for the team proposal's read-modify-write: a rebuild and an edit must not overwrite each other.
static TEAM_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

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

/// The import: every parsed session of a plan into its tool's zone in the history store (§7). Off the async
/// runtime, so a long import does not stall the server; a session that fails is named in the report and the
/// rest carry on.
pub(crate) async fn handle_ingest(state: State<AppState>, Json(body): Json<IngestBody>) -> Response {
    let asked = body.plan_id.trim();
    if !asked.is_empty() && !plan::valid_plan_id(asked) {
        return fail(StatusCode::BAD_REQUEST, "that is not a plan id this build wrote");
    }
    let data_dir = get_mux_data_dir();
    // The shared transcript store is the one agent history is read from; the per-channel store is only a
    // fallback for a build that has no shared one.
    let fs = state.global_transcript_store.clone().unwrap_or_else(|| state.filestore.clone());
    let joined = tokio::task::spawn_blocking(move || -> Result<Value, String> {
        // One import at a time: two panels writing the same tool's zone together would each see a partial
        // view of what the other wrote.
        static IMPORT: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _import = IMPORT.lock().map_err(|_| "an import is already running; try again".to_string())?;
        let plan_id = if body.plan_id.trim().is_empty() {
            plan::last_plan_id(&data_dir).ok_or("there is no dry run to import; run one first")?
        } else {
            body.plan_id.trim().to_string()
        };
        let inventory = plan::read(&data_dir, &plan_id).ok_or("the plan could not be read")?;
        let report = ingest::run(&fs, &inventory, &data_dir)?;
        plan::write_ingest_report(&data_dir, &plan_id, &report)
            .map_err(|e| format!("the import report could not be written: {e}"))?;
        Ok(json!({ "ok": true, "planId": plan_id, "report": report }))
    })
    .await;
    match joined {
        Ok(Ok(value)) => Json(value).into_response(),
        Ok(Err(e)) => fail(StatusCode::BAD_REQUEST, &e),
        Err(e) => fail(StatusCode::INTERNAL_SERVER_ERROR, &format!("the import failed: {e}")),
    }
}

/// The plan's domains (§8): built once from the dry run's folders, then read back with the person's edits.
pub(crate) async fn handle_domains(_state: State<AppState>, Json(body): Json<DomainsBody>) -> Response {
    let data_dir = get_mux_data_dir();
    let joined = tokio::task::spawn_blocking(move || -> Result<Value, String> {
        let plan_id = if body.plan_id.trim().is_empty() {
            plan::last_plan_id(&data_dir).ok_or("there is no dry run to group; run one first")?
        } else {
            body.plan_id.trim().to_string()
        };
        // The id is joined onto the plans folder, so it must be one this build wrote: no separators, no `..`.
        if !plan::valid_plan_id(&plan_id) {
            return Err("that is not a plan id this build wrote".to_string());
        }
        match plan::read_domains(&data_dir, &plan_id)? {
            Some(state) => return Ok(json!({ "ok": true, "planId": plan_id, "domains": state })),
            None => {}
        }
        let inventory = plan::read(&data_dir, &plan_id).ok_or("the plan could not be read")?;
        let state = domains::build(&inventory, agentmux_common::time::now_ms());
        plan::write_domains(&data_dir, &state).map_err(|e| format!("the map could not be written: {e}"))?;
        Ok(json!({ "ok": true, "planId": plan_id, "domains": state }))
    })
    .await;
    match joined {
        Ok(Ok(value)) => Json(value).into_response(),
        Ok(Err(e)) => fail(StatusCode::BAD_REQUEST, &e),
        Err(e) => fail(StatusCode::INTERNAL_SERVER_ERROR, &format!("the map failed: {e}")),
    }
}

/// One edit to the map: rename, mark private or skipped, merge, move a session, split or add.
pub(crate) async fn handle_domains_edit(_state: State<AppState>, Json(body): Json<DomainsEditBody>) -> Response {
    let data_dir = get_mux_data_dir();
    let Some(edit) = body.edit else {
        return fail(StatusCode::BAD_REQUEST, "an edit is needed");
    };
    let joined = tokio::task::spawn_blocking(move || -> Result<Value, String> {
        // Read, apply and write as one step: a rename on Enter and on blur, or a click during another edit,
        // must not race and lose one of them.
        static EDITS: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _edits = EDITS.lock().map_err(|_| "the map is busy; try again".to_string())?;
        let plan_id = if body.plan_id.trim().is_empty() {
            plan::last_plan_id(&data_dir).ok_or("there is no dry run to group")?
        } else {
            body.plan_id.trim().to_string()
        };
        if !plan::valid_plan_id(&plan_id) {
            return Err("that is not a plan id this build wrote".to_string());
        }
        let mut state = plan::read_domains(&data_dir, &plan_id)?.ok_or("build the map first")?;
        domains::apply(&mut state, &edit).map_err(|e| format!("that change could not be applied: {e}"))?;
        state.updated_ms = agentmux_common::time::now_ms();
        plan::write_domains(&data_dir, &state).map_err(|e| format!("the map could not be written: {e}"))?;
        Ok(json!({ "ok": true, "planId": plan_id, "domains": state }))
    })
    .await;
    match joined {
        Ok(Ok(value)) => Json(value).into_response(),
        Ok(Err(e)) => fail(StatusCode::BAD_REQUEST, &e),
        Err(e) => fail(StatusCode::INTERNAL_SERVER_ERROR, &format!("the change failed: {e}")),
    }
}

/// The plan's proposed team (§9): built once from the plan's domain map, then read back with the person's
/// choices. Nothing is created here.
pub(crate) async fn handle_team(state: State<AppState>, Json(body): Json<TeamBody>) -> Response {
    let data_dir = get_mux_data_dir();
    let mstore = state.mstore.clone();
    let joined = tokio::task::spawn_blocking(move || -> Result<Value, String> {
        // The rebuild reads the previous proposal and writes a new one; an edit landing in between would be
        // lost, so both take this one lock.
        let _team = TEAM_LOCK.lock().map_err(|_| "the proposal is busy; try again".to_string())?;
        let plan_id = if body.plan_id.trim().is_empty() {
            plan::last_plan_id(&data_dir).ok_or("there is no dry run to propose a team for; run one first")?
        } else {
            body.plan_id.trim().to_string()
        };
        if !plan::valid_plan_id(&plan_id) {
            return Err("that is not a plan id this build wrote".to_string());
        }
        let domains = plan::read_domains(&data_dir, &plan_id)?.ok_or("group your work into domains first")?;
        let previous = plan::read_team(&data_dir, &plan_id)?;
        if let Some(existing) = &previous {
            // A proposal built before the map changed describes the old grouping: rebuild it below, and only
            // the person's choices are carried over.
            if existing.domains_ms == domains.updated_ms {
                return Ok(json!({ "ok": true, "planId": plan_id, "team": existing }));
            }
        }
        let texts = team::texts_for(&domains);
        let taken: Vec<String> = mstore
            .agent_def_list()
            .map_err(|e| format!("the agents could not be listed: {e}"))?
            .into_iter()
            .map(|agent| agent.name)
            .collect();
        let root = agentmux_common::data_paths::agentmux_root()
            .map(|path| path.join("agents").to_string_lossy().into_owned())
            .unwrap_or_default();
        let mut proposal = team::build(&domains, &root, &taken, &texts, agentmux_common::time::now_ms());
        if let Some(previously) = &previous {
            team::carry_choices(&mut proposal, previously);
        }
        plan::write_team(&data_dir, &proposal).map_err(|e| format!("the proposal could not be written: {e}"))?;
        Ok(json!({ "ok": true, "planId": plan_id, "team": proposal }))
    })
    .await;
    match joined {
        Ok(Ok(value)) => Json(value).into_response(),
        Ok(Err(e)) => fail(StatusCode::BAD_REQUEST, &e),
        Err(e) => fail(StatusCode::INTERNAL_SERVER_ERROR, &format!("the proposal failed: {e}")),
    }
}

/// One edit to the proposal: the chosen name, or whether the agent is approved.
pub(crate) async fn handle_team_edit(_state: State<AppState>, Json(body): Json<TeamEditBody>) -> Response {
    let data_dir = get_mux_data_dir();
    let Some(edit) = body.edit else {
        return fail(StatusCode::BAD_REQUEST, "an edit is needed");
    };
    let joined = tokio::task::spawn_blocking(move || -> Result<Value, String> {
        // Read, apply and write as one step, under the same lock the rebuild takes: a name typed on Enter and
        // on blur must not race, and a rebuild must not overwrite an edit.
        let _team = TEAM_LOCK.lock().map_err(|_| "the proposal is busy; try again".to_string())?;
        let plan_id = if body.plan_id.trim().is_empty() {
            plan::last_plan_id(&data_dir).ok_or("there is no dry run to propose a team for")?
        } else {
            body.plan_id.trim().to_string()
        };
        if !plan::valid_plan_id(&plan_id) {
            return Err("that is not a plan id this build wrote".to_string());
        }
        let mut state = plan::read_team(&data_dir, &plan_id)?.ok_or("propose the team first")?;
        team::apply(&mut state, &edit).map_err(|e| format!("that change could not be applied: {e}"))?;
        state.updated_ms = agentmux_common::time::now_ms();
        plan::write_team(&data_dir, &state).map_err(|e| format!("the proposal could not be written: {e}"))?;
        Ok(json!({ "ok": true, "planId": plan_id, "team": state }))
    })
    .await;
    match joined {
        Ok(Ok(value)) => Json(value).into_response(),
        Ok(Err(e)) => fail(StatusCode::BAD_REQUEST, &e),
        Err(e) => fail(StatusCode::INTERNAL_SERVER_ERROR, &format!("the change failed: {e}")),
    }
}

/// The last dry run's inventory, for a panel that opens after one ran.
pub(crate) async fn handle_status(_state: State<AppState>) -> Response {
    let data_dir = get_mux_data_dir();
    let joined = tokio::task::spawn_blocking(move || {
        plan::read_last(&data_dir).map(|inventory| {
            let report = plan::read_ingest_report(&data_dir, &inventory.plan_id);
            // A map that cannot be read is not shown as no map: the pane says nothing rather than rebuild it.
            let domains = plan::read_domains(&data_dir, &inventory.plan_id).ok().flatten();
            // A proposal built before the map changed is not shown as current: the pane offers to propose
            // again, and the team route rebuilds it with the person's choices carried over.
            let team = plan::read_team(&data_dir, &inventory.plan_id).ok().flatten().filter(|team| {
                plan::read_domains(&data_dir, &inventory.plan_id)
                    .ok()
                    .flatten()
                    .map(|domains| domains.updated_ms == team.domains_ms)
                    .unwrap_or(false)
            });
            (inventory, report, domains, team)
        })
    })
    .await;
    match joined {
        Ok(Some((inventory, report, domains, team))) => Json(json!({ "ok": true, "inventory": inventory, "ingest": report, "domains": domains, "team": team })).into_response(),
        Ok(None) => Json(json!({ "ok": true, "inventory": null, "ingest": null, "domains": null, "team": null })).into_response(),
        Err(e) => fail(StatusCode::INTERNAL_SERVER_ERROR, &format!("the last dry run could not be read: {e}")),
    }
}
