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

use crate::backend::agent_folders;
use crate::backend::base::get_mux_data_dir;
use crate::backend::move_in::{
    create, domains, dream, environment, ingest, inventory, manifest, never_read, plan, stores, team, vault_store,
};
use crate::backend::storage::dreams::{state as dstate, verdict, Dream};
use crate::server::app_api::dream_run;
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
    /// The workspace the person's tabs go in, when the panel names it.
    #[serde(default)]
    workspace_id: Option<String>,
}

/// What the panel sends to undo the move-in: the plan, whether the person keeps the agents, and whether the
/// record is kept as a report.
#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UndoBody {
    #[serde(default)]
    plan_id: String,
    #[serde(default)]
    keep_agents: bool,
    #[serde(default)]
    keep_record: bool,
}

/// What the panel sends to read or build the dreaming state: the plan, or nothing for the last dry run.
#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DreamsBody {
    #[serde(default)]
    plan_id: String,
}

/// What a caller sends to read a plan's progress: the plan, or nothing for the last dry run.
#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StatusBody {
    #[serde(default)]
    plan_id: String,
}

/// What the panel sends to start memory passes: the plan, and one proposed agent or all.
#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DreamBody {
    #[serde(default)]
    plan_id: String,
    #[serde(default)]
    proposed_id: String,
}

/// What the panel sends to decide about a pass: apply, reject, or undo (revert) it.
#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DreamActionBody {
    #[serde(default)]
    plan_id: String,
    #[serde(default)]
    proposed_id: String,
    #[serde(default)]
    action: String,
}

fn fail(status: StatusCode, why: &str) -> Response {
    (status, Json(json!({ "ok": false, "error": why }))).into_response()
}

/// One lock for the domain map's read-modify-write: the first build and every edit take it, so a build that
/// started before an edit cannot overwrite the edited map with fresh defaults.
static DOMAINS_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// One lock for the team proposal's read-modify-write: a rebuild and an edit must not overwrite each other.
static TEAM_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// One ready step at a time: a double click must not make two agents for one proposal, and an undo must not run
/// while a create is still making them.
static READY_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// One dreaming record at a time: estimating, queueing and deciding a pass read and write the plan's record.
pub(crate) static DREAMING_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// The plan a call is about, checked as one this build wrote.
pub(crate) fn plan_id_of(data_dir: &Path, asked: &str) -> Result<String, String> {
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
    if let Some(entry) = never_read::unreadable(&body.exclusions) {
        return fail(StatusCode::BAD_REQUEST, &format!("never read: {entry:?} can't be read as a pattern; use a path, or *, ** and ?"));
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

/// One import at a time per host: a manual import, an ongoing-mode poll and undo all take this lock, so they
/// cannot interleave their reads and writes of a plan's checkpoint, withheld secrets or Vault request list.
pub(crate) static IMPORT_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Run `work` off the async runtime with `held` locked until the work itself ends: a caller that hangs up drops
/// the handler, not the thread the work runs on. The lock comes back with the result, for what the handler does
/// next under it.
async fn run_holding<T: Send + 'static>(
    held: tokio::sync::MutexGuard<'static, ()>,
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<(T, tokio::sync::MutexGuard<'static, ()>), tokio::task::JoinError> {
    tokio::task::spawn_blocking(move || (work(), held)).await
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
    let import = IMPORT_LOCK.lock().await;
    // The import runs off the async runtime on its own copy of the path: `data_dir` stays for the
    // dreaming refresh after it (below), which runs in this handler under DREAMING_LOCK.
    let import_dir = data_dir.clone();
    let joined = run_holding(import, move || -> Result<Value, String> {
        let plan_id = if body.plan_id.trim().is_empty() {
            plan::last_plan_id(&import_dir).ok_or("there is no dry run to import; run one first")?
        } else {
            body.plan_id.trim().to_string()
        };
        let inventory = plan::read(&import_dir, &plan_id).ok_or("the plan could not be read")?;
        // An undone plan stays marked undone, so a second Undo would not take back what was imported now. An
        // import with no agents made has its mark only in the undo manifest.
        let undone = plan::read_ready(&import_dir, &plan_id).ok().flatten().is_some_and(|r| r.undone_ms.is_some())
            || manifest::read(&import_dir, &plan_id).ok().flatten().is_some_and(|m| m.undone_ms.is_some());
        if undone {
            return Err("this move-in was undone; run a new dry run to move in again".to_string());
        }
        let report = ingest::run(&fs, &inventory, &import_dir)?;
        plan::write_ingest_report(&import_dir, &plan_id, &report)
            .map_err(|e| format!("the import report could not be written: {e}"))?;
        let _ = manifest::refresh(&import_dir, &plan_id, agentmux_common::time::now_ms());
        let _ = vault_store::sync_plan(&import_dir, &plan_id);
        Ok(json!({ "ok": true, "planId": plan_id, "report": report }))
    })
    .await;
    // Still locked until the handler ends: the dreaming refresh below relies on it.
    let (joined, _import) = match joined {
        Ok((done, held)) => (Ok(done), Some(held)),
        Err(e) => (Err(e), None),
    };
    match joined {
        Ok(Ok(value)) => {
            // Agents created before this import have dreaming jobs built against the old checkpoint: rebuild
            // the record so they pick up the newly imported sessions and their estimate without a reload. The
            // import itself already succeeded, so a failed refresh is warned about, not reported as its failure.
            if let Some(plan_id) = value.get("planId").and_then(Value::as_str) {
                let ready_live = matches!(plan::read_ready(&data_dir, plan_id), Ok(Some(ready)) if ready.undone_ms.is_none());
                if ready_live {
                    // Under DREAMING_LOCK, like every other ensure_dreaming caller: the rebuild reads the
                    // existing record and overwrites it, so it must not race a queued or decided pass writing
                    // the same record. (IMPORT_LOCK is already held; no DREAMING_LOCK holder takes it.)
                    let _dreaming = DREAMING_LOCK.lock().await;
                    if let Err(e) = ensure_dreaming(&state, &data_dir, plan_id).await {
                        tracing::warn!(plan = plan_id, error = %e, "move-in: the dreaming record was not refreshed after the import");
                    }
                }
            }
            Json(value).into_response()
        }
        Ok(Err(e)) => fail(StatusCode::BAD_REQUEST, &e),
        Err(e) => fail(StatusCode::INTERNAL_SERVER_ERROR, &format!("the import failed: {e}")),
    }
}

/// The plan's domains (§8): built once from the dry run's folders, then read back with the person's edits.
pub(crate) async fn handle_domains(_state: State<AppState>, Json(body): Json<DomainsBody>) -> Response {
    let data_dir = get_mux_data_dir();
    let joined = tokio::task::spawn_blocking(move || -> Result<Value, String> {
        // A first build and an edit take the same lock: two panes grouping the plan at once must not both
        // read an absent map, one write its map, then the other overwrite an edit with fresh defaults.
        let _map = DOMAINS_LOCK.lock().map_err(|_| "the map is busy; try again".to_string())?;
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
        #[cfg(test)]
        domains_test_gate::pause(&plan_id);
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
    edit_domains(body, crate::backend::move_in::privacy::Editor::Person).await
}

/// One edit of the map: the person's, from the panel, or an agent's, from its `plan` action.
pub(crate) async fn edit_domains(body: DomainsEditBody, editor: crate::backend::move_in::privacy::Editor) -> Response {
    let data_dir = get_mux_data_dir();
    let Some(edit) = body.edit else {
        return fail(StatusCode::BAD_REQUEST, "an edit is needed");
    };
    let joined = tokio::task::spawn_blocking(move || -> Result<Value, String> {
        // Read, apply and write as one step under the same lock the first build takes: a rename on Enter and
        // on blur, or a click during another edit, must not race and lose one of them, and a first-time build
        // must not overwrite the edit with fresh defaults.
        let _map = DOMAINS_LOCK.lock().map_err(|_| "the map is busy; try again".to_string())?;
        let plan_id = if body.plan_id.trim().is_empty() {
            plan::last_plan_id(&data_dir).ok_or("there is no dry run to group")?
        } else {
            body.plan_id.trim().to_string()
        };
        if !plan::valid_plan_id(&plan_id) {
            return Err("that is not a plan id this build wrote".to_string());
        }
        let mut state = plan::read_domains(&data_dir, &plan_id)?.ok_or("build the map first")?;
        crate::backend::move_in::privacy::apply_as(&mut state, &edit, editor).map_err(|e| format!("that change could not be applied: {e}"))?;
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
        let agents_root = agent_folders::agents_root(&data_dir);
        let moved_in = agents_root.join(team::MOVED_IN);
        if let Some(existing) = &previous {
            // A proposal built before the map changed describes the old grouping: rebuild it below, and only
            // the person's choices are carried over.
            if existing.domains_ms == domains.updated_ms {
                let mut shown = existing.clone();
                team::place_new_folders(&mut shown, &moved_in);
                return Ok(json!({ "ok": true, "planId": plan_id, "team": shown }));
            }
        }
        let lines = team::instruction_lines_for(&domains);
        let taken: Vec<String> = mstore
            .agent_def_list()
            .map_err(|e| format!("the agents could not be listed: {e}"))?
            .into_iter()
            .map(|agent| agent.name)
            .collect();
        let root = agents_root.to_string_lossy().into_owned();
        let mut proposal = team::build(&domains, &root, &taken, &lines, agentmux_common::time::now_ms());
        if let Some(previously) = &previous {
            team::carry_choices(&mut proposal, previously);
        }
        team::place_new_folders(&mut proposal, &moved_in);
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
        team::place_new_folders(&mut state, &agent_folders::agents_root(&data_dir).join(team::MOVED_IN));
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
    let moved_in = agent_folders::agents_root(&data_dir).join(team::MOVED_IN);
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
    let now = agentmux_common::time::now_ms();
    let (environment, mut environment_notes) =
        super::move_in_ready::build(&state, &data_dir, &plan_id, &ready, body.workspace_id.as_deref()).await;
    if let Err(e) = plan::write_create_failures(&data_dir, &plan_id, &failed) {
        environment_notes.push(format!("the list of agents that were not created could not be saved: {e}"));
    }
    let _ = manifest::refresh(&data_dir, &plan_id, now);
    let _ = vault_store::sync_plan(&data_dir, &plan_id);
    Json(json!({
        "ok": true,
        "planId": plan_id,
        "ready": ready,
        "created": created,
        "failed": failed,
        "environment": environment,
        "environmentNotes": environment_notes,
    }))
    .into_response()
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
        return match super::move_in_undo::remove_agent(state, &agent).await {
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
    let store = state.mstore.clone();
    let prepared = tokio::task::spawn_blocking(move || -> Result<create::Prepared, String> {
        let taken = agent_folders::all(&store).ok_or("the agents' folders could not be read")?;
        create::prepare(&agent, &root, &taken)
    })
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

/// What an estimate was made with: the plan's dreaming state, the Dreams route settings and whether the plan allowed
/// a model pass.
struct DreamSetup {
    state: dream::State,
    settings: dream_run::Settings,
    priced: bool,
    consent_model: bool,
}

/// The dreaming record for a plan, built or rebuilt from its created agents and the imported store, and written.
async fn ensure_dreaming(state: &AppState, data_dir: &Path, plan_id: &str) -> Result<DreamSetup, String> {
    let inventory = plan::read(data_dir, plan_id).ok_or("the plan could not be read")?;
    let ready = plan::read_ready(data_dir, plan_id)?.ok_or("create the approved agents first")?;
    let domains = plan::read_domains(data_dir, plan_id)?;
    let checkpoint = ingest::read_checkpoint(data_dir, plan_id)?;
    let existing = plan::read_dreaming(data_dir, plan_id)?;
    let settings = dream_run::settings(state);
    let price = dream_run::price_for(&settings);
    let priced = price.is_some();
    let max_input_tokens = settings.max_tokens;
    let fs = state.global_transcript_store.clone().unwrap_or_else(|| state.filestore.clone());
    let pid = plan_id.to_string();
    let now = agentmux_common::time::now_ms();
    let built = tokio::task::spawn_blocking(move || {
        dream::build_state(&pid, &ready, domains.as_ref(), &checkpoint, &fs, price, max_input_tokens, now, existing.as_ref())
    })
    .await
    .map_err(|e| format!("the dreaming estimate failed: {e}"))?;
    plan::write_dreaming(data_dir, &built).map_err(|e| format!("the dreaming record could not be written: {e}"))?;
    Ok(DreamSetup { state: built, settings, priced, consent_model: inventory.consent.model })
}

fn route_json(settings: &dream_run::Settings, priced: bool) -> Value {
    let via = match settings.via {
        dream_run::Via::Bedrock => "bedrock",
        dream_run::Via::Cli => "cli",
    };
    json!({ "via": via, "model": settings.model, "priced": priced })
}

/// Why a job may not start a pass now, as the panel shows it.
fn job_block_reason(state: &AppState, plan_id: &str, job: &dream::Job) -> Option<String> {
    if job.agent_removed {
        return Some("Undo removed this agent: its memory pass can only be undone".to_string());
    }
    if job.private {
        return Some("this domain is private: its memory runs only on a local model, and this build has none".to_string());
    }
    if job.all_left_out {
        return Some("this agent's work is marked private or skipped, or could not be checked".to_string());
    }
    if job.sessions.is_empty() {
        return Some("none of this agent's sessions are in the import yet".to_string());
    }
    if matches!(next_cursor(state, plan_id, job), NextCursor::Exhausted) {
        return Some("the applied passes have read this history to its oldest session; there is nothing new to dream until new sessions arrive".to_string());
    }
    let id = job.latest_dream_id()?;
    let dream = state.id_store.dream_get(&id).ok().flatten()?;
    match dream.state.as_str() {
        dstate::QUEUED | dstate::RUNNING | dstate::CHECKING => Some(format!("a pass is already {}", dream.state)),
        dstate::READY => Some("this pass is waiting for review; apply or reject it first".to_string()),
        _ => None,
    }
}

/// One pass's operations and check counts, for the panel's "view memory".
fn dream_detail(state: &AppState, dream: &Dream) -> (Vec<Value>, Value) {
    let undone = state.id_store.dream_undone(&dream.id).unwrap_or_default();
    let ops: Vec<Value> = state
        .id_store
        .dream_ops(&dream.id)
        .unwrap_or_default()
        .into_iter()
        .map(|op| {
            let flags: Vec<String> = serde_json::from_str(&op.flags).unwrap_or_default();
            let applied = !op.applied_version_id.is_empty() && !undone.contains(&op.id);
            json!({ "op": op.op, "file": op.filename, "reason": op.reason, "flags": flags, "applied": applied })
        })
        .collect();
    let checks = state.id_store.dream_checks(&dream.id).unwrap_or_default();
    // A line srv wrote itself was checked by nobody.
    let count = |wanted: &str| checks.iter().filter(|check| check.outcome == wanted && !check.srv_wrote()).count();
    (ops, json!({ "approved": count(verdict::APPROVED), "refused": count(verdict::REFUSED), "unchecked": count(verdict::UNCHECKED) }))
}

/// One job with its latest pass, as the panel reads it.
fn job_json(state: &AppState, plan_id: &str, job: &dream::Job, consent_model: bool) -> Value {
    // The panel decides about the latest pass; earlier passes stay recorded on the job for undo (#50157).
    let latest = job.latest_dream_id();
    let dream = latest.as_ref().and_then(|id| state.id_store.dream_get(id).ok().flatten());
    let status = dream.as_ref().map(|d| d.state.as_str()).unwrap_or("idle");
    let block = job_block_reason(state, plan_id, job);
    let no_consent = !consent_model && !job.private && !job.sessions.is_empty();
    let reason = if no_consent {
        Some("model use was not turned on for this dry run; run the dry run again with it on".to_string())
    } else {
        block.clone()
    };
    let (ops, checks) = dream.as_ref().map(|d| dream_detail(state, d)).unwrap_or((Vec::new(), json!({})));
    json!({
        "proposedId": job.proposed_id,
        "domainId": job.domain_id,
        "agentName": job.agent_name,
        "agentId": job.agent_id,
        "workspace": job.workspace,
        "private": job.private,
        "sessions": job.sessions.len(),
        "missingSessions": job.missing_sessions,
        "estimate": job.estimate,
        "dreamId": latest,
        "state": status,
        "holdReason": dream.as_ref().map(|d| d.hold_reason.clone()).unwrap_or_default(),
        "error": dream.as_ref().map(|d| d.error.clone()).unwrap_or_default(),
        "model": dream.as_ref().map(|d| d.model.clone()).unwrap_or_default(),
        "inputTokens": dream.as_ref().map(|d| d.input_tokens).unwrap_or(0),
        "outputTokens": dream.as_ref().map(|d| d.output_tokens).unwrap_or(0),
        "costUsd": dream.as_ref().filter(|d| d.cost_known).map(|d| d.cost_usd),
        "capsHit": dream.as_ref().and_then(|d| serde_json::from_str::<Value>(&d.caps_hit).ok()).unwrap_or_else(|| json!([])),
        "ops": ops,
        "checks": checks,
        "reason": reason,
        "canRun": consent_model && block.is_none(),
        "canApply": !job.agent_removed && dream.as_ref().is_some_and(|d| d.state == dstate::READY),
        "canRevert": dream.as_ref().is_some_and(|d| {
            dstate::is_applied(&d.state) || super::app_api::dream_exec::stopped_part_way(d, &state.id_store.dream_ops(&d.id).unwrap_or_default())
        }),
    })
}

fn live_dreaming_json(state: &AppState, data: &dream::State, consent_model: bool, settings: &dream_run::Settings, priced: bool) -> Value {
    let jobs: Vec<Value> = data.jobs.iter().map(|job| job_json(state, &data.plan_id, job, consent_model)).collect();
    json!({
        "version": data.version,
        "planId": data.plan_id,
        "updatedMs": data.updated_ms,
        "route": route_json(settings, priced),
        "jobs": jobs,
    })
}

/// The dreaming state for the plan (§10): built or refreshed from its created agents, with the estimate for each pass
/// and the latest pass's outcome. Reads the imported store to estimate, so it runs off the async runtime.
pub(crate) async fn handle_dreams(state: State<AppState>, Json(body): Json<DreamsBody>) -> Response {
    let _dreaming = DREAMING_LOCK.lock().await;
    let data_dir = get_mux_data_dir();
    let plan_id = match plan_id_of(&data_dir, &body.plan_id) {
        Ok(id) => id,
        Err(e) => return fail(StatusCode::BAD_REQUEST, &e),
    };
    match plan::read_ready(&data_dir, &plan_id) {
        Ok(Some(ready)) if ready.undone_ms.is_some() => {
            return Json(json!({ "ok": true, "planId": plan_id, "dreaming": null })).into_response();
        }
        Ok(Some(_)) => {}
        Ok(None) => return fail(StatusCode::BAD_REQUEST, "create the approved agents first"),
        Err(e) => return fail(StatusCode::BAD_REQUEST, &e),
    }
    match ensure_dreaming(&state, &data_dir, &plan_id).await {
        Ok(setup) => {
            if dream_run::has_queued_move_in(&state) {
                let st: AppState = (*state).clone();
                tokio::spawn(async move { dream_run::run_move_in_queue(&st).await });
            }
            let dreaming = live_dreaming_json(&state, &setup.state, setup.consent_model, &setup.settings, setup.priced);
            Json(json!({ "ok": true, "planId": plan_id, "dreaming": dreaming })).into_response()
        }
        Err(e) => fail(StatusCode::BAD_REQUEST, &e),
    }
}

/// Queue a memory pass for one created agent or all of them (§10), then run the queued passes in the background so
/// the panel can watch them. Nothing is sent unless the plan's dry run allowed model use; a private domain is
/// refused with its reason.
pub(crate) async fn handle_dream(state: State<AppState>, Json(body): Json<DreamBody>) -> Response {
    let _dreaming = DREAMING_LOCK.lock().await;
    let data_dir = get_mux_data_dir();
    let plan_id = match plan_id_of(&data_dir, &body.plan_id) {
        Ok(id) => id,
        Err(e) => return fail(StatusCode::BAD_REQUEST, &e),
    };
    match plan::read_ready(&data_dir, &plan_id) {
        Ok(Some(ready)) if ready.undone_ms.is_none() => {}
        Ok(Some(_)) => return fail(StatusCode::BAD_REQUEST, "this move-in was undone; run a new dry run to move in again"),
        Ok(None) => return fail(StatusCode::BAD_REQUEST, "create the approved agents first"),
        Err(e) => return fail(StatusCode::BAD_REQUEST, &e),
    }
    let mut setup = match ensure_dreaming(&state, &data_dir, &plan_id).await {
        Ok(setup) => setup,
        Err(e) => return fail(StatusCode::BAD_REQUEST, &e),
    };
    if !setup.consent_model {
        return fail(StatusCode::BAD_REQUEST, "model use was not turned on for this dry run; run the dry run again with it on");
    }
    let wanted = body.proposed_id.trim().to_string();
    if !wanted.is_empty() && !setup.state.jobs.iter().any(|job| job.proposed_id == wanted) {
        return fail(StatusCode::BAD_REQUEST, &format!("no proposed agent {wanted} for this plan"));
    }
    let plan_id = setup.state.plan_id.clone();
    let now = agentmux_common::time::now_ms();
    let mut started = Vec::new();
    let mut skipped = Vec::new();
    let mut touched = false;
    for job in &mut setup.state.jobs {
        if !wanted.is_empty() && job.proposed_id != wanted {
            continue;
        }
        if let Some(reason) = job_block_reason(&state, &plan_id, job) {
            if wanted.is_empty() {
                skipped.push(json!({ "proposedId": job.proposed_id, "name": job.agent_name, "reason": reason }));
                continue;
            }
            return fail(StatusCode::BAD_REQUEST, &reason);
        }
        let mut scope = dream::scope_of(&plan_id, job);
        scope.before_source = match next_cursor(&state, &plan_id, job) {
            NextCursor::Before(name) => Some(name),
            // Fresh starts at the newest text; Exhausted never queues (job_block_reason held it above).
            NextCursor::Fresh | NextCursor::Exhausted => None,
        };
        let scope_json = match serde_json::to_string(&scope) {
            Ok(text) => text,
            Err(e) => return fail(StatusCode::INTERNAL_SERVER_ERROR, &format!("the pass scope could not be written: {e}")),
        };
        match dream_run::queue_dream_scoped(
            &state,
            &job.agent_id,
            crate::backend::storage::dreams::trigger::PERSON,
            &scope_json,
            now,
        ) {
            Ok(id) => {
                started.push(json!({ "proposedId": job.proposed_id, "name": job.agent_name, "dreamId": id }));
                job.record_pass(id);
                job.updated_ms = now;
                touched = true;
            }
            Err(e) => {
                if wanted.is_empty() {
                    skipped.push(json!({ "proposedId": job.proposed_id, "name": job.agent_name, "reason": e }));
                } else {
                    return fail(StatusCode::BAD_REQUEST, &e);
                }
            }
        }
    }
    if started.is_empty() && skipped.is_empty() {
        return fail(StatusCode::BAD_REQUEST, "there are no created agents to dream for");
    }
    if touched {
        if let Err(e) = plan::write_dreaming(&data_dir, &setup.state) {
            return fail(StatusCode::INTERNAL_SERVER_ERROR, &format!("the passes were queued but the record could not be written: {e}"));
        }
        let st: AppState = (*state).clone();
        tokio::spawn(async move { dream_run::run_move_in_queue(&st).await });
    }
    let dreaming = live_dreaming_json(&state, &setup.state, setup.consent_model, &setup.settings, setup.priced);
    Json(json!({ "ok": true, "planId": plan_id, "started": started, "skipped": skipped, "dreaming": dreaming })).into_response()
}

/// The changed files when an apply or revert ran stale, or none when it ran to completion.
fn ran_stale(ran: super::app_api::dream_exec::Ran) -> Option<Vec<String>> {
    match ran {
        super::app_api::dream_exec::Ran::Done { .. } => None,
        super::app_api::dream_exec::Ran::Stale(files) => Some(files),
    }
}

/// The answer for a stale decision: not ok, the changed files named in the message a person reads and
/// as structured `stale` files for a caller that wants them. The pass keeps its state, so the same
/// action stays available once the person has resolved the changed files.
fn stale_answer(files: &[String]) -> Value {
    json!({
        "ok": false,
        "error": format!("files changed since the pass read them: {}", files.join(", ")),
        "stale": files,
    })
}

/// Where a job's next pass starts in its history: fresh over the whole scope, before the oldest source the
/// last applied pass read (what that pass omitted, §10.3), or nowhere — the applied passes already read to
/// the oldest source and the scope gained no sessions since, so there is nothing new to dream. Derived at
/// queue time from the latest applied pass for this job, however it was applied (this panel, the Memory
/// pane, or the runner itself in autonomous mode): a pass that was rejected, failed or reverted is not
/// applied, so its text is dreamed from again.
#[derive(Debug, PartialEq, Eq)]
enum NextCursor {
    Fresh,
    Before(String),
    Exhausted,
}

fn next_cursor(state: &AppState, plan_id: &str, job: &dream::Job) -> NextCursor {
    let Some(pass) = latest_applied_pass(state, plan_id, job) else { return NextCursor::Fresh };
    let Ok(scope) = serde_json::from_str::<dream::Scope>(&pass.scope) else { return NextCursor::Fresh };
    // New sessions, or new text in an old one, are the newest text, which a cursor would skip: start fresh and
    // read them first.
    if !dream::same_text(&scope.sessions, &job.sessions) {
        return NextCursor::Fresh;
    }
    let rows: Vec<Value> = serde_json::from_str(&pass.read_set).unwrap_or_default();
    let caps: Vec<String> = serde_json::from_str(&pass.caps_hit).unwrap_or_default();
    let (cursor, exhausted) = dream::cursor_after_pass(&rows, &caps);
    resolve_cursor(cursor, exhausted)
}

fn resolve_cursor(cursor: Option<String>, exhausted: bool) -> NextCursor {
    if exhausted {
        NextCursor::Exhausted
    } else {
        match cursor {
            Some(name) => NextCursor::Before(name),
            None => NextCursor::Fresh,
        }
    }
}

/// The newest applied pass scoped to this job (plan and proposed agent), if any. The agent's passes are
/// walked newest first until one matches, at most five pages: a job's own passes are few (one per Dream
/// press) and recent, and a job with none applied must not page through the agent's whole dream history on
/// every panel load — missing the cursor only means the next pass starts fresh, as before.
fn latest_applied_pass(state: &AppState, plan_id: &str, job: &dream::Job) -> Option<Dream> {
    let mut before: Option<(i64, String)> = None;
    for _ in 0..5 {
        let page = state
            .id_store
            .dream_list(None, Some(&job.agent_id), before.as_ref().map(|(ms, id)| (*ms, id.as_str())), 100)
            .ok()?;
        if page.is_empty() {
            return None;
        }
        for pass in &page {
            if dstate::is_applied(&pass.state) && !nothing_left(pass) && dream_belongs(pass, plan_id, &job.proposed_id) {
                return Some(pass.clone());
            }
        }
        let last = page.last()?;
        before = Some((last.created_at_ms, last.id.clone()));
        if page.len() < 100 {
            return None;
        }
    }
    None
}

/// A pass whose every change a rule dropped ends applied, but nothing it read reached memory: the next one does not go on from it.
fn nothing_left(pass: &Dream) -> bool {
    serde_json::from_str::<Vec<String>>(&pass.caps_hit).is_ok_and(|notes| notes.iter().any(|n| n == crate::backend::memory::dream_runner::NOTHING_LEFT))
}

fn dream_belongs(dream: &Dream, plan_id: &str, proposed_id: &str) -> bool {
    serde_json::from_str::<dream::Scope>(&dream.scope)
        .is_ok_and(|scope| scope.plan_id == plan_id && scope.proposed_id == proposed_id)
}

/// Apply, reject or undo a Move in memory pass from the panel. Only a pass scoped to this plan and agent is decided
/// this way; the decision is recorded as the person's, as in the Memory pane.
pub(crate) async fn handle_dream_action(state: State<AppState>, Json(body): Json<DreamActionBody>) -> Response {
    let _dreaming = DREAMING_LOCK.lock().await;
    let data_dir = get_mux_data_dir();
    let plan_id = match plan_id_of(&data_dir, &body.plan_id) {
        Ok(id) => id,
        Err(e) => return fail(StatusCode::BAD_REQUEST, &e),
    };
    let dreaming = match plan::read_dreaming(&data_dir, &plan_id) {
        Ok(Some(dreaming)) => dreaming,
        Ok(None) => return fail(StatusCode::BAD_REQUEST, "there are no memory passes for this plan"),
        Err(e) => return fail(StatusCode::BAD_REQUEST, &e),
    };
    let wanted = body.proposed_id.trim().to_string();
    let Some(job) = dreaming.jobs.iter().find(|job| job.proposed_id == wanted) else {
        return fail(StatusCode::BAD_REQUEST, &format!("no proposed agent {wanted} for this plan"));
    };
    let Some(dream_id) = job.latest_dream_id() else {
        return fail(StatusCode::BAD_REQUEST, "there is no pass to decide about");
    };
    let dream = match state.id_store.dream_get(&dream_id) {
        Ok(Some(dream)) => dream,
        Ok(None) => return fail(StatusCode::BAD_REQUEST, "the pass is no longer in the record"),
        Err(e) => return fail(StatusCode::INTERNAL_SERVER_ERROR, &format!("the pass could not be read: {e}")),
    };
    if !dream_belongs(&dream, &plan_id, &wanted) {
        return fail(StatusCode::BAD_REQUEST, "that pass is not this move-in's");
    }
    let now = agentmux_common::time::now_ms();
    // A stale apply/revert changed nothing and left the pass where it was: report it as unsuccessful,
    // naming the changed files, instead of answering ok for a decision that did not happen.
    let stale = match body.action.trim() {
        "apply" if job.agent_removed => return fail(StatusCode::BAD_REQUEST, "Undo removed this agent, so its pass is not applied"),
        "apply" => match super::app_api::dream_exec::dream_apply_impl(&state, &dream_id, "person", now) {
            Ok(ran) => ran_stale(ran),
            Err(e) => return fail(StatusCode::BAD_REQUEST, &e),
        },
        "reject" => match super::app_api::dream_exec::dream_reject_impl(&state, &dream_id, "person", now) {
            Ok(()) => None,
            Err(e) => return fail(StatusCode::BAD_REQUEST, &e),
        },
        "revert" => match super::app_api::dream_exec::dream_revert_impl(&state, &dream_id, "person", now) {
            Ok(ran) => ran_stale(ran),
            Err(e) => return fail(StatusCode::BAD_REQUEST, &e),
        },
        other => return fail(StatusCode::BAD_REQUEST, &format!("unknown action {other:?}; apply, reject or revert")),
    };
    if let Some(files) = stale {
        return (StatusCode::BAD_REQUEST, Json(stale_answer(&files))).into_response();
    }
    let consent_model = plan::read(&data_dir, &plan_id).map(|inv| inv.consent.model).unwrap_or(false);
    let settings = dream_run::settings(&state);
    let priced = dream_run::price_for(&settings).is_some();
    let live = live_dreaming_json(&state, &dreaming, consent_model, &settings, priced);
    Json(json!({ "ok": true, "planId": plan_id, "dreaming": live })).into_response()
}

/// Undo the move-in (§16): take back what the plan's manifest names, from the memory passes through the
/// imported sessions, tabs, seeded board and Vault requests; see `move_in_undo` for the details.
pub(crate) async fn handle_undo(state: State<AppState>, Json(body): Json<UndoBody>) -> Response {
    let _ready = READY_LOCK.lock().await;
    let data_dir = get_mux_data_dir();
    let plan_id = match plan_id_of(&data_dir, &body.plan_id) {
        Ok(id) => id,
        Err(e) => return fail(StatusCode::BAD_REQUEST, &e),
    };
    match super::move_in_undo::undo_plan(&state, &data_dir, &plan_id, body.keep_agents, body.keep_record).await {
        Ok(value) => Json(value).into_response(),
        Err(e) => fail(StatusCode::BAD_REQUEST, &e),
    }
}

/// The pieces of one plan's progress that status reports.
type PlanStatus = (
    inventory::Inventory,
    Option<ingest::Report>,
    Option<domains::DomainState>,
    Option<team::TeamState>,
    Option<create::ReadyState>,
    Option<dream::State>,
    Vec<plan::Approval>,
    Option<environment::Environment>,
    Vec<vault_store::VaultRequestRecord>,
    Value,
    Vec<plan::EarlierPlan>,
    Option<Value>,
    Vec<create::CreateFailure>,
);

/// What status read: a plan's progress, or, with no current plan, only the earlier ones with agents.
type StatusRead = Result<PlanStatus, Vec<plan::EarlierPlan>>;

/// The last dry run's inventory, or the named plan's, for a panel that opens after one ran and for the
/// MuxAPI `status` action (§15).
pub(crate) async fn handle_status(state: State<AppState>, Json(body): Json<StatusBody>) -> Response {
    let data_dir = get_mux_data_dir();
    let asked = body.plan_id.trim().to_string();
    if !asked.is_empty() && !plan::valid_plan_id(&asked) {
        return fail(StatusCode::BAD_REQUEST, "that is not a plan id this build wrote");
    }
    let joined = tokio::task::spawn_blocking(move || -> Result<StatusRead, String> {
        let inventory = if asked.is_empty() {
            match plan::read_last(&data_dir) {
                Some(inventory) => inventory,
                None => return Ok(Err(plan::plans_with_agents(&data_dir, ""))),
            }
        } else {
            plan::read(&data_dir, &asked).ok_or_else(|| "that plan could not be read".to_string())?
        };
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
        // The dreaming record as written: status only reads it, the dreams route builds it.
        let dreaming = plan::read_dreaming(&data_dir, &inventory.plan_id).ok().flatten();
        let approvals = plan::read_approvals(&data_dir, &inventory.plan_id).unwrap_or_default();
        let environment = environment::read(&data_dir, &inventory.plan_id).ok().flatten();
        let vault_requests = super::move_in_vault::requests_for(&data_dir, &inventory.plan_id);
        let ongoing = super::move_in_ongoing::status_json(&data_dir);
        let earlier = plan::plans_with_agents(&data_dir, &inventory.plan_id);
        // An undone plan says how many imported sessions it still holds (kept with their agents).
        let undone = manifest::read(&data_dir, &inventory.plan_id).ok().flatten().and_then(|m| m.undone_ms);
        // The approved agents that were not made, and why. An undone plan has none left to make.
        let failed = if undone.is_some() || ready.as_ref().is_some_and(|ready| ready.undone_ms.is_some()) {
            Vec::new()
        } else {
            let chosen = plan::read_team(&data_dir, &inventory.plan_id).ok().flatten();
            create::still_failed(plan::read_create_failures(&data_dir, &inventory.plan_id), ready.as_ref(), chosen.as_ref())
        };
        let import_undone = undone.map(|_| json!({ "kept": ingest::written(&data_dir, &inventory.plan_id).len() }));
        Ok(Ok((inventory, report, domains, team, ready, dreaming, approvals, environment, vault_requests, ongoing, earlier, import_undone, failed)))
    })
    .await;
    match joined {
        Ok(Ok(Ok((inventory, report, domains, team, ready, dreaming, approvals, environment_now, vault_requests, ongoing, earlier, import_undone, failed)))) => {
            let dreaming_json = dreaming.map(|data| {
                let settings = dream_run::settings(&state);
                let priced = dream_run::price_for(&settings).is_some();
                live_dreaming_json(&state, &data, inventory.consent.model, &settings, priced)
            });
            Json(json!({
                "ok": true,
                "inventory": inventory,
                "ingest": report,
                "domains": domains,
                "team": team,
                "ready": ready,
                "failed": failed,
                "dreaming": dreaming_json,
                "approvals": approvals,
                "environment": environment_now,
                "vaultRequests": vault_requests,
                "ongoing": ongoing,
                "earlier": earlier,
                "importUndone": import_undone,
            }))
            .into_response()
        }
        Ok(Ok(Err(earlier))) => {
            Json(json!({
                "ok": true,
                "inventory": null,
                "ingest": null,
                "domains": null,
                "team": null,
                "ready": null,
                "dreaming": null,
                "approvals": [],
                "environment": null,
                "vaultRequests": [],
                "ongoing": null,
                "earlier": earlier,
            }))
            .into_response()
        }
        Ok(Err(e)) => fail(StatusCode::BAD_REQUEST, &e),
        Err(e) => fail(StatusCode::INTERNAL_SERVER_ERROR, &format!("the plan could not be read: {e}")),
    }
}

#[cfg(test)]
mod domains_test_gate {
    use std::sync::mpsc::{channel, Receiver, Sender};
    use std::sync::Mutex;

    type Gate = (String, Sender<()>, Receiver<()>);
    static GATE: Mutex<Option<Gate>> = Mutex::new(None);

    /// Pause the next first-time build of `plan_id` after it finds no map, before it builds and writes one.
    /// Returns the ends a test uses to wait for that build and to let it go.
    pub(super) fn arm(plan_id: &str) -> (Receiver<()>, Sender<()>) {
        let (reached_tx, reached_rx) = channel();
        let (release_tx, release_rx) = channel();
        *GATE.lock().unwrap_or_else(|e| e.into_inner()) = Some((plan_id.to_string(), reached_tx, release_rx));
        (reached_rx, release_tx)
    }

    pub(super) fn pause(plan_id: &str) {
        let gate = {
            let mut slot = GATE.lock().unwrap_or_else(|e| e.into_inner());
            match slot.as_ref() {
                Some((wanted, _, _)) if wanted == plan_id => slot.take(),
                _ => None,
            }
        };
        if let Some((_, reached_tx, release_rx)) = gate {
            let _ = reached_tx.send(());
            let _ = release_rx.recv();
        }
    }
}

#[cfg(test)]
mod tests {
    #[tokio::test]
    async fn work_whose_caller_hung_up_keeps_the_lock_until_it_ends() {
        static LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
        let (release, wait) = std::sync::mpsc::channel::<()>();
        let (started, has_started) = tokio::sync::oneshot::channel::<()>();
        let held = LOCK.lock().await;
        let call = tokio::spawn(super::run_holding(held, move || {
            let _ = started.send(());
            let _ = wait.recv();
        }));
        has_started.await.unwrap();
        call.abort();
        let _ = call.await;

        assert!(LOCK.try_lock().is_err(), "the work is still running");
        release.send(()).unwrap();
        let freed = tokio::time::timeout(std::time::Duration::from_secs(5), LOCK.lock()).await;
        assert!(freed.is_ok(), "free once the work ends");
    }

    use super::*;
    use std::time::Duration;

    use crate::backend::move_in::inventory::{Inventory, RowState, SessionRow};

    fn inventory(plan_id: &str) -> Inventory {
        Inventory {
            plan_id: plan_id.to_string(),
            created_ms: 1,
            os: "linux".to_string(),
            consent: Default::default(),
            tools: Vec::new(),
            sessions: vec![SessionRow {
                tool: "claude_code".to_string(),
                session_id: "s1".to_string(),
                path: "/h/s1.jsonl".to_string(),
                cwd: Some("/work/site".to_string()),
                started_ms: Some(10),
                ended_ms: Some(20),
                messages: 3,
                bytes: 10,
                state: RowState::Parsed,
                content_hash: Some("h1".to_string()),
                reason: None,
            }],
            problems: Vec::new(),
            summary: Default::default(),
        }
    }

    async fn ok_json(response: Response, what: &str) -> Value {
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let value: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        assert!(status.is_success(), "{what} failed ({status}): {value}");
        value
    }

    /// Two panes grouping a plan for the first time, with an edit landing while the slower build is still
    /// pending: the edit must survive, not be overwritten by the slower request's freshly built defaults.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_concurrent_first_build_does_not_overwrite_an_edit() {
        let _env = crate::test_support::ISOLATED_AUTH_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _data = crate::data_env_tests::DataEnv::new();
        let state = crate::server::tests::test_state();
        let data_dir = get_mux_data_dir();
        let plan_id = "p-domains-concurrent-build";
        let inv = inventory(plan_id);
        plan::write(&data_dir, &inv).unwrap();
        let domain_id = domains::build(&inv, 0)
            .domains
            .iter()
            .find(|domain| domain.key == "/work/site")
            .expect("the test inventory has a site domain")
            .id
            .clone();

        let (reached_rx, release_tx) = domains_test_gate::arm(plan_id);
        let first = tokio::spawn({
            let state = state.clone();
            let plan_id = plan_id.to_string();
            async move { handle_domains(State(state), Json(DomainsBody { plan_id })).await }
        });
        // Wait until the first request is past its absent-map read, paused before it builds and writes.
        tokio::task::spawn_blocking(move || reached_rx.recv_timeout(Duration::from_secs(5)).expect("the first group request never reached its build"))
            .await
            .unwrap();

        let mut second = tokio::spawn({
            let state = state.clone();
            let plan_id = plan_id.to_string();
            async move { handle_domains(State(state), Json(DomainsBody { plan_id })).await }
        });
        let edit_body = DomainsEditBody {
            plan_id: plan_id.to_string(),
            edit: Some(domains::Edit::Rename { id: domain_id.clone(), name: "Edited".to_string() }),
        };
        // With one lock, the second request waits on the first build, so it is still pending here. Without it,
        // the second finishes and writes the map while the first is paused.
        let second_now = match tokio::time::timeout(Duration::from_millis(500), &mut second).await {
            Ok(result) => Some(result.unwrap()),
            Err(_) => None,
        };
        match second_now {
            Some(second) => {
                // Without the shared lock: the edit lands before the first build writes its fresh map, and
                // that write must not erase it.
                ok_json(second, "second group request").await;
                let edit = handle_domains_edit(State(state.clone()), Json(edit_body)).await;
                ok_json(edit, "edit").await;
                release_tx.send(()).unwrap();
                let first = first.await.unwrap();
                ok_json(first, "first group request").await;
            }
            None => {
                // With the shared lock: the second request and the edit both wait for the first build.
                let edit = tokio::spawn({
                    let state = state.clone();
                    async move { handle_domains_edit(State(state), Json(edit_body)).await }
                });
                release_tx.send(()).unwrap();
                let first = first.await.unwrap();
                ok_json(first, "first group request").await;
                let second = second.await.unwrap();
                ok_json(second, "second group request").await;
                let edit = edit.await.unwrap();
                ok_json(edit, "edit").await;
            }
        }
        let saved = plan::read_domains(&data_dir, plan_id).unwrap().expect("the map was written");
        let domain = saved.domains.iter().find(|domain| domain.id == domain_id).expect("the renamed domain is gone");
        assert_eq!(domain.name, "Edited", "a concurrent first build overwrote the edit");
    }

    #[test]
    fn a_done_decision_is_not_stale() {
        use crate::server::app_api::dream_exec::Ran;
        assert_eq!(ran_stale(Ran::Done { steps: 2 }), None);
    }

    #[test]
    fn a_stale_decision_answers_not_ok_and_names_the_files() {
        use crate::server::app_api::dream_exec::Ran;
        let files = ran_stale(Ran::Stale(vec!["a.md".to_string(), "b.md".to_string()])).expect("a stale pass reports its files");
        let answer = stale_answer(&files);
        assert_eq!(answer["ok"], json!(false));
        assert_eq!(answer["error"], json!("files changed since the pass read them: a.md, b.md"));
        assert_eq!(answer["stale"], json!(["a.md", "b.md"]));
    }

    /// Agents created before an import keep dreaming jobs built against the old checkpoint until the panel
    /// reloads: the import itself rebuilds the record, so the job finds its sessions and can run.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_import_after_create_refreshes_the_dreaming_jobs() {
        let _env = crate::test_support::ISOLATED_AUTH_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _data = crate::data_env_tests::DataEnv::new();
        let state = crate::server::tests::test_state();
        let data_dir = get_mux_data_dir();
        let plan_id = "p-import-refresh";
        // One real Claude Code session file, as a dry run would have inventoried it.
        let home = tempfile::tempdir().unwrap();
        let projects = home.path().join(".claude").join("projects").join("-work-site");
        std::fs::create_dir_all(&projects).unwrap();
        let line = r#"{"type":"user","sessionId":"s1","cwd":"/work/site","timestamp":"2026-12-01T10:00:00.000Z","uuid":"a","message":{"role":"user","content":"hello"}}"#;
        let source = projects.join("s1.jsonl");
        std::fs::write(&source, format!("{line}\n")).unwrap();
        let mut inv = inventory(plan_id);
        inv.consent.model = true;
        inv.sessions[0].path = source.to_string_lossy().into_owned();
        plan::write(&data_dir, &inv).unwrap();
        let ready = create::ReadyState {
            version: create::READY_VERSION,
            plan_id: plan_id.to_string(),
            created_ms: 1,
            undone_ms: None,
            agents: vec![create::CreatedAgent {
                proposed_id: "a-1".into(),
                domain_id: "d-1".into(),
                domain_name: "Site".into(),
                definition_id: "def-1".into(),
                slug: "webby".into(),
                name: "Webby".into(),
                provider: "claude_code".into(),
                workspace: "/w/site".into(),
                workspace_created: false,
                instance_stub_id: None,
                sessions: vec![domains::SessionRef {
                    tool: "claude_code".into(),
                    session_id: "s1".into(),
                    path: source.to_string_lossy().into_owned(),
                    cwd: Some("/work/site".into()),
                    started_ms: Some(10),
                    ended_ms: Some(20),
                    messages: 1,
                }],
                created_ms: 1,
            }],
            removed: Vec::new(),
        };
        plan::write_ready(&data_dir, &ready).unwrap();

        // Before the import the job has no sessions in the store and Dream now is held.
        let before = ok_json(handle_dreams(State(state.clone()), Json(DreamsBody { plan_id: plan_id.into() })).await, "dreams before").await;
        let job = &before["dreaming"]["jobs"][0];
        assert_eq!(job["estimate"]["sessionsFound"], json!(0));
        assert_eq!(job["canRun"], json!(false));

        // The import rebuilds the dreaming record itself.
        let imported = ok_json(handle_ingest(State(state.clone()), Json(IngestBody { plan_id: plan_id.into() })).await, "import").await;
        assert_eq!(imported["ok"], json!(true));
        let record = plan::read_dreaming(&data_dir, plan_id).unwrap().expect("the dreaming record was written");
        assert_eq!(record.jobs[0].estimate.sessions_found, 1, "the job picked up the imported session");

        let after = ok_json(handle_dreams(State(state.clone()), Json(DreamsBody { plan_id: plan_id.into() })).await, "dreams after").await;
        let job = &after["dreaming"]["jobs"][0];
        assert_eq!(job["estimate"]["sessionsFound"], json!(1));
        assert_eq!(job["canRun"], json!(true));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_undone_plan_is_not_imported_again() {
        let _env = crate::test_support::ISOLATED_AUTH_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _data = crate::data_env_tests::DataEnv::new();
        let state = crate::server::tests::test_state();
        let data_dir = get_mux_data_dir();

        // Undone after its agents were made: the ready record says so.
        let made = "p-ingest-undone-ready";
        plan::write(&data_dir, &inventory(made)).unwrap();
        plan::write_ready(&data_dir, &create::undone(&create::new_ready(made, 1), 2)).unwrap();
        // Undone with only an import: the undo manifest says so.
        let imported = "p-ingest-undone-manifest";
        plan::write(&data_dir, &inventory(imported)).unwrap();
        let mut record = manifest::build(&data_dir, imported, 1);
        record.undone_ms = Some(2);
        manifest::write(&data_dir, &record).unwrap();

        for plan_id in [made, imported] {
            let response = handle_ingest(State(state.clone()), Json(IngestBody { plan_id: plan_id.into() })).await;
            assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{plan_id}");
        }
    }

    /// An Undo that keeps no record leaves no current plan, while earlier plans still have their agents.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn with_no_current_plan_the_earlier_ones_are_still_listed() {
        let _env = crate::test_support::ISOLATED_AUTH_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _data = crate::data_env_tests::DataEnv::new();
        let state = crate::server::tests::test_state();
        let data_dir = get_mux_data_dir();
        let mut ready = create::new_ready("p-earlier", 7);
        ready.agents.push(create::CreatedAgent {
            proposed_id: "a-1".into(),
            domain_id: "d-1".into(),
            domain_name: "Site".into(),
            definition_id: "def-1".into(),
            slug: "webby".into(),
            name: "Webby".into(),
            provider: "claude_code".into(),
            workspace: "/w/site".into(),
            workspace_created: false,
            instance_stub_id: None,
            sessions: Vec::new(),
            created_ms: 7,
        });
        plan::write_ready(&data_dir, &ready).unwrap();

        let response = handle_status(State(state), Json(StatusBody { plan_id: String::new() })).await;
        let answer = ok_json(response, "status").await;

        assert_eq!(answer["inventory"], Value::Null);
        assert_eq!(answer["earlier"], json!([{ "planId": "p-earlier", "createdMs": 7, "agents": 1 }]));
    }

    #[tokio::test]
    async fn a_pass_with_every_change_dropped_leaves_its_sessions_unread() {
        use crate::backend::memory::dream_runner::NOTHING_LEFT;
        use crate::backend::storage::dreams::{memory_kind, trigger};
        let state = crate::server::tests::test_state();
        let job: dream::Job = serde_json::from_value(json!({
            "proposedId": "a-1", "domainId": "d-1", "agentName": "Builder", "agentId": "agent-a", "workspace": "", "private": false,
            "sessions": [], "missingSessions": 0, "estimate": dream::Estimate::default(), "updatedMs": 0,
        }))
        .unwrap();
        let scope = json!({ "planId": "p", "proposedId": "a-1", "domainId": "d-1", "agentId": "agent-a", "private": false, "sessions": [] });
        for (id, at) in [("read", 1), ("dropped", 2)] {
            let mut pass = Dream::queued(id, memory_kind::PERSONAL, "agent-a", trigger::NIGHTLY, at);
            pass.scope = scope.to_string();
            state.id_store.dream_insert(&pass).unwrap();
            for (from, to) in [(dstate::QUEUED, dstate::RUNNING), (dstate::RUNNING, dstate::CHECKING), (dstate::CHECKING, dstate::APPLIED)] {
                assert!(state.id_store.dream_move(id, from, to, "", "auto", at).unwrap());
            }
        }
        state.id_store.dream_note("dropped", NOTHING_LEFT).unwrap();
        assert_eq!(latest_applied_pass(&state, "p", &job).map(|d| d.id).as_deref(), Some("read"));
    }

    #[test]
    fn the_next_cursor_comes_from_the_latest_applied_pass() {
        // Derived at queue time from the latest applied pass (see next_cursor), however that pass was
        // applied; a rejected, failed or reverted pass is not applied, so the cursor stays with the pass
        // before it and that pass's text is dreamed from again.
        assert_eq!(resolve_cursor(Some("s:4".to_string()), false), NextCursor::Before("s:4".to_string()));
        // The applied passes read the scope to its oldest source: nothing new to dream.
        assert_eq!(resolve_cursor(Some("s:1".to_string()), true), NextCursor::Exhausted);
        // No applied pass read any session text: a fresh pass over the whole scope.
        assert_eq!(resolve_cursor(None, false), NextCursor::Fresh);
    }
}
