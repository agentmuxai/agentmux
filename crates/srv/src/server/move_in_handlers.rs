// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The Move in panel's routes: what stores exist, the read-only dry run, and what the last one found
//! (SPEC_MOVE_IN_MIGRATION_2026_12_11.md §5, §6.4, §14).
//!
//! A dry run reads and reports: it writes only its own plan under the AgentMux data directory, never a
//! source, and returns the same inventory the panel shows. An agent asks the same routes the panel does
//! (§15), so nothing here is a second implementation of the scan.

use std::path::{Path, PathBuf};

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::backend::base::get_mux_data_dir;
use crate::backend::move_in::{create, domains, ingest, inventory, plan, stores, team};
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

/// What the panel sends to make the approved agents: the plan, or nothing for the last one.
#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CreateBody {
    #[serde(default)]
    plan_id: String,
}

/// What the panel sends to undo the ready step: the plan, and whether the person keeps the agents it made.
#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UndoBody {
    #[serde(default)]
    plan_id: String,
    #[serde(default)]
    keep_agents: bool,
}

fn fail(status: StatusCode, why: &str) -> Response {
    (status, Json(json!({ "ok": false, "error": why }))).into_response()
}

/// One lock for the team proposal's read-modify-write: a rebuild and an edit must not overwrite each other.
static TEAM_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// One ready step at a time: a double click must not make two agents for one proposal, and an undo must not run
/// while a create is still making them.
static READY_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// The plan a call is about, checked as one this build wrote.
fn plan_id_of(data_dir: &Path, asked: &str) -> Result<String, String> {
    let plan_id = if asked.trim().is_empty() {
        plan::last_plan_id(data_dir).ok_or("there is no dry run to use; run one first")?
    } else {
        asked.trim().to_string()
    };
    if !plan::valid_plan_id(&plan_id) {
        return Err("that is not a plan id this build wrote".to_string());
    }
    Ok(plan_id)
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
            .ok()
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

/// Make the approved agents (§9.1, §14.1): one at a time through the host's own definition path, so a name
/// already taken or a folder that is gone fails that agent alone and the others are still made. Nothing is
/// started; an agent runs when the person opens it. What was made is recorded beside the plan, and undo reads
/// that record.
pub(crate) async fn handle_create(state: State<AppState>, Json(body): Json<CreateBody>) -> Response {
    let _ready = READY_LOCK.lock().await;
    let data_dir = get_mux_data_dir();
    let plan_id = match plan_id_of(&data_dir, &body.plan_id) {
        Ok(id) => id,
        Err(e) => return fail(StatusCode::BAD_REQUEST, &e),
    };
    let team = match plan::read_team(&data_dir, &plan_id) {
        Ok(Some(team)) => team,
        Ok(None) => return fail(StatusCode::BAD_REQUEST, "propose the team first"),
        Err(e) => return fail(StatusCode::BAD_REQUEST, &e),
    };
    // A proposal made before the map changed describes the old grouping, privacy and folders. The panel does not
    // show one, but another pane or a direct call could hand it over, so it is refused rather than made.
    let domains = match plan::read_domains(&data_dir, &plan_id) {
        Ok(Some(domains)) => domains,
        Ok(None) => return fail(StatusCode::BAD_REQUEST, "group your work into domains first"),
        Err(e) => return fail(StatusCode::BAD_REQUEST, &e),
    };
    if team.domains_ms != domains.updated_ms {
        return fail(StatusCode::BAD_REQUEST, "the domain map changed since this team was proposed; propose the team again");
    }
    let mut ready = match plan::read_ready(&data_dir, &plan_id) {
        Ok(Some(ready)) => ready,
        Ok(None) => create::new_ready(&plan_id, agentmux_common::time::now_ms()),
        Err(e) => return fail(StatusCode::BAD_REQUEST, &e),
    };
    if ready.undone_ms.is_some() {
        // The panel hides Create once undone; the route refuses it too, so a direct call cannot make agents the
        // undone record will not remove.
        return fail(StatusCode::BAD_REQUEST, "this move-in was undone; run a new dry run to move in again");
    }
    let Some(root) = agentmux_common::data_paths::agentmux_root().ok() else {
        return fail(StatusCode::INTERNAL_SERVER_ERROR, "the AgentMux data folder is not known");
    };
    let moved_in = root.join("agents").join(team::MOVED_IN);
    let pending = create::pending(&team, &ready);
    let mut failed: Vec<create::CreateFailure> = create::duplicate_names(&pending).into_iter().map(create::CreateFailure::from).collect();
    let mut created = Vec::new();
    for proposed in pending {
        if failed.iter().any(|failure| failure.proposed_id == proposed.id) {
            continue;
        }
        match make_agent(&state, proposed, &moved_in).await {
            Ok(agent) => match record_agent(&data_dir, &mut ready, agent, &state).await {
                Ok(agent) => created.push(agent),
                Err(reason) => failed.push(create::CreateFailure { proposed_id: proposed.id.clone(), name: proposed.name.clone(), reason }),
            },
            Err(reason) => failed.push(create::CreateFailure { proposed_id: proposed.id.clone(), name: proposed.name.clone(), reason }),
        }
    }
    Json(json!({ "ok": true, "planId": plan_id, "ready": ready, "created": created, "failed": failed })).into_response()
}

/// Put one made agent in the record and write it, before the next agent is made. The record is what undo reads,
/// so an agent it cannot name is taken back rather than left where nothing can remove it.
async fn record_agent(
    data_dir: &Path,
    ready: &mut create::ReadyState,
    agent: create::CreatedAgent,
    state: &AppState,
) -> Result<create::CreatedAgent, String> {
    create::record(ready, agent.clone());
    if let Err(e) = plan::write_ready(data_dir, ready) {
        create::forget(ready, &agent.proposed_id);
        return match remove_agent(state, &agent).await {
            Ok(()) => Err(format!("it was not recorded, so it was removed: {e}")),
            Err(back) => {
                // It could not be taken back either: keep it in the record and try once more, so undo can name it.
                create::record(ready, agent.clone());
                let _ = plan::write_ready(data_dir, ready);
                Err(format!("the record could not be written ({e}) and the agent could not be removed ({back})"))
            }
        };
    }
    Ok(agent)
}

/// Make one agent: its folder first (nothing is started, so no launch can meet a missing one), then the host's
/// own definition call. A definition that fails takes back the folder this step made, so nothing is half-made.
async fn make_agent(state: &AppState, proposed: &team::ProposedAgent, moved_in: &Path) -> Result<create::CreatedAgent, String> {
    let agent = proposed.clone();
    let root = moved_in.to_path_buf();
    let prepared = tokio::task::spawn_blocking(move || create::prepare(&agent, &root))
        .await
        .map_err(|e| format!("the workspace could not be prepared: {e}"))??;
    let made = crate::server::app_api::agent_define_core(state.mstore.clone(), state.broker.clone(), create::definition(&prepared)).await;
    match made {
        Ok(result) => Ok(create::created(proposed, &prepared, result, agentmux_common::time::now_ms())),
        Err(e) => {
            create::forget_workspace(&prepared);
            Err(e)
        }
    }
}

/// Undo the ready step (§16): stop and remove the agents it made, take back a folder it made when the folder is
/// empty, and keep the record as undone. Keeping the agents forgets the record only. A removal that fails keeps
/// the record, so undo can be run again instead of forgetting what is still there.
pub(crate) async fn handle_undo(state: State<AppState>, Json(body): Json<UndoBody>) -> Response {
    let _ready = READY_LOCK.lock().await;
    let data_dir = get_mux_data_dir();
    let plan_id = match plan_id_of(&data_dir, &body.plan_id) {
        Ok(id) => id,
        Err(e) => return fail(StatusCode::BAD_REQUEST, &e),
    };
    let ready = match plan::read_ready(&data_dir, &plan_id) {
        Ok(Some(ready)) => ready,
        Ok(None) => {
            return Json(json!({ "ok": true, "planId": plan_id, "ready": null, "removed": [], "workspaces": [], "notes": ["there is nothing to undo"], "undone": false })).into_response();
        }
        Err(e) => return fail(StatusCode::BAD_REQUEST, &e),
    };
    let mut notes = Vec::new();
    let mut removed: Vec<String> = Vec::new();
    let mut workspaces: Vec<String> = Vec::new();
    let mut failed = false;
    if ready.undone_ms.is_some() || ready.agents.is_empty() {
        return Json(json!({ "ok": true, "planId": plan_id, "ready": ready, "removed": [], "workspaces": [], "notes": ["there is nothing to undo"], "undone": false })).into_response();
    }
    if body.keep_agents {
        notes.push("the agents it made are kept".to_string());
    } else {
        for agent in &ready.agents {
            match remove_agent(&state, agent).await {
                Ok(()) => removed.push(agent.name.clone()),
                Err(e) => {
                    failed = true;
                    notes.push(format!("{} was left: {e}", agent.name));
                }
            }
        }
        if !failed {
            let made = ready.clone();
            match tokio::task::spawn_blocking(move || created_folders(&made)).await {
                Ok((folders, mut folder_notes)) => {
                    workspaces.extend(folders);
                    notes.append(&mut folder_notes);
                }
                Err(e) => notes.push(format!("the folders could not be checked: {e}")),
            }
        }
    }
    let mut answer = json!({ "ok": true, "planId": plan_id, "ready": ready.clone(), "removed": removed, "workspaces": workspaces, "notes": notes, "undone": false });
    if !failed {
        let undone = create::undone(&ready, agentmux_common::time::now_ms());
        if let Err(e) = plan::write_ready(&data_dir, &undone) {
            return fail(StatusCode::INTERNAL_SERVER_ERROR, &format!("what was made was removed but the record could not be written: {e}"));
        }
        answer["ready"] = json!(undone);
        answer["undone"] = json!(true);
    }
    Json(answer).into_response()
}

/// Remove one made agent: its panes first (a placed pane is in one of the person's tabs, which deleting the
/// definition does not close), then the definition itself, which stops it and takes its parked block.
async fn remove_agent(state: &AppState, agent: &create::CreatedAgent) -> Result<(), String> {
    if let Ok(blocks) = crate::server::app_api::agent_block::agent_blocks_by_uid(&state.mstore, &agent.definition_id) {
        for found in blocks {
            let Some(tab_id) = found.tab_id.clone() else { continue };
            if let Err(e) = crate::sagas::delete_block::run(state, tab_id, found.block.oid).await {
                tracing::warn!(agent = %agent.name, error = %e, "move-in undo: a pane was left open");
            }
        }
    }
    crate::server::agent_handlers::delete_agent_definition(state, &agent.definition_id, "move-in undo").await
}

/// Take back the folders this step made, when they are empty, and say which ones still hold files.
fn created_folders(ready: &create::ReadyState) -> (Vec<String>, Vec<String>) {
    let mut removed = Vec::new();
    let mut notes = Vec::new();
    for agent in &ready.agents {
        if !agent.workspace_created {
            continue;
        }
        match std::fs::remove_dir(&agent.workspace) {
            Ok(()) => removed.push(agent.workspace.clone()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => notes.push(format!("the folder {} still has files in it, so it was left", agent.workspace)),
        }
    }
    (removed, notes)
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
            // What the ready step made: the panel shows it, and undo names it.
            let ready = plan::read_ready(&data_dir, &inventory.plan_id).ok().flatten();
            (inventory, report, domains, team, ready)
        })
    })
    .await;
    match joined {
        Ok(Some((inventory, report, domains, team, ready))) => {
            Json(json!({ "ok": true, "inventory": inventory, "ingest": report, "domains": domains, "team": team, "ready": ready })).into_response()
        }
        Ok(None) => {
            Json(json!({ "ok": true, "inventory": null, "ingest": null, "domains": null, "team": null, "ready": null })).into_response()
        }
        Err(e) => fail(StatusCode::INTERNAL_SERVER_ERROR, &format!("the last dry run could not be read: {e}")),
    }
}
