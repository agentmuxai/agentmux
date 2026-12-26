// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Full undo (§16): one click takes back exactly what the plan's manifest names — its memory passes (reverted),
//! the created agents and folders (or keeps the agents stopped), the tabs it opened, the seeded board and its
//! cards, the imported session files, the Vault requests it opened (never an entry the person saved) and the
//! ongoing watcher if it watched this plan. Sources are never touched. A second undo finds nothing to do.

use std::collections::{BTreeSet, HashSet};
use std::path::Path;

use serde_json::{json, Value};

use crate::backend::move_in::{create, dream, manifest, ongoing, plan, vault_store};
use crate::backend::storage::dreams::state as dstate;
use crate::backend::transcript::provider_end::{FsZone, Zone};

use super::AppState;

/// Take back everything the plan's manifest names. Returns the undo answer the panel and the MCP action read.
pub(crate) async fn undo_plan(
    state: &AppState,
    data_dir: &Path,
    plan_id: &str,
    keep_agents: bool,
    keep_record: bool,
) -> Result<Value, String> {
    // Undo names and removes a plan's imports as one step; an import or ongoing poll waits until it ends, and
    // a poll already running finishes before the manifest is built, so nothing imported during undo is missed.
    let _import = crate::server::move_in_handlers::IMPORT_LOCK.lock().await;
    // Undo rewrites the memory-pass record, as its other writers do under this lock. Taken after IMPORT_LOCK,
    // the order an import takes the two in.
    let _dreaming = crate::server::move_in_handlers::DREAMING_LOCK.lock().await;
    let ready = plan::read_ready(data_dir, plan_id)?;
    let mut manifest = current_manifest(data_dir, plan_id);
    let already = manifest.undone_ms.is_some() || ready.as_ref().is_some_and(|r| r.undone_ms.is_some());
    if already && !keep_agents {
        if let Some(answer) = remove_kept_imports(state, data_dir, &manifest, ready.as_ref(), keep_record).await {
            return Ok(answer);
        }
    }
    let has_dreams = plan::read_dreaming(data_dir, plan_id)
        .ok()
        .flatten()
        .is_some_and(|dreaming| dreaming.jobs.iter().any(|job| job.latest_dream_id().is_some()));
    if already
        || (!manifest::has_items(&manifest)
            && ready.as_ref().is_none_or(|r| r.agents.is_empty())
            && !has_dreams)
    {
        return Ok(nothing_to_undo(plan_id, ready.as_ref()));
    }
    let mut notes = Vec::new();
    let mut failed = false;
    let (mut dream_notes, dreams_failed) = undo_dreams(state, data_dir, plan_id);
    notes.append(&mut dream_notes);
    failed |= dreams_failed;
    let (removed, workspaces, failed_proposed, agents_failed) =
        undo_agents_and_folders(state, ready.as_ref(), keep_agents, &mut notes).await;
    failed |= agents_failed;
    let mut tabs_closed: Vec<String> = Vec::new();
    let mut imported_removed = 0usize;
    let mut board_tasks_removed = 0usize;
    let mut vault_removed = 0usize;
    let (closed, mut tab_notes, tabs_failed) = close_tabs(state, &manifest, &failed_proposed).await;
    tabs_closed.extend(closed);
    notes.append(&mut tab_notes);
    failed |= tabs_failed;
    let (board_count, mut board_notes, board_failed) = remove_seeded_board(state, &manifest);
    board_tasks_removed += board_count;
    notes.append(&mut board_notes);
    failed |= board_failed;
    if !keep_agents && !manifest.imported.is_empty() {
        let (count, mut import_notes, import_failed) = remove_imports(state, data_dir, plan_id, &manifest).await;
        imported_removed += count;
        notes.append(&mut import_notes);
        failed |= import_failed;
    }
    let (vault_count, mut vault_notes, vault_failed) = undo_vault_requests(state, data_dir, plan_id).await;
    vault_removed += vault_count;
    notes.append(&mut vault_notes);
    failed |= vault_failed;
    if stop_ongoing_for(state, data_dir, plan_id) {
        notes.push("ongoing importing was turned off".to_string());
    }
    let now = agentmux_common::time::now_ms();
    let undone_ready = ready.as_ref().map(|r| create::undone(r, now));
    // If it could not finish, the agents it did remove stop being listed.
    let left = ready.as_ref().filter(|_| !keep_agents).map(|r| create::part_undone(r, &failed_proposed));
    let mut answer = json!({
        "ok": true,
        "planId": plan_id,
        "ready": ready.clone(),
        "removed": removed,
        "workspaces": workspaces,
        "tabs": tabs_closed,
        "imported": imported_removed,
        "boardTasks": board_tasks_removed,
        "vaultRequests": vault_removed,
        "notes": notes,
        "undone": false,
    });
    // Imports kept with their agents stay named in the plan's record, or nothing could remove them later.
    let imports_kept = if keep_agents { manifest.imported.len() } else { 0 };
    let sealed = seal_undo(data_dir, plan_id, &mut manifest, &undone_ready, keep_record || imports_kept > 0, failed, now)?;
    if !sealed {
        if let Some(left) = left {
            record_part_undo(data_dir, plan_id, &left)?;
            answer["ready"] = json!(left);
        }
        return Ok(answer);
    }
    answer["ready"] = json!(undone_ready);
    answer["undone"] = json!(true);
    answer["importsKept"] = json!(imports_kept);
    Ok(answer)
}

/// The plan's manifest, rebuilt from its current records: ongoing-mode imports after the ready step are in the
/// checkpoint, not in an older undo.json, and must be named here so undo removes them too. Anything an earlier
/// manifest named that a partial undo or a lost record no longer holds is kept for the retry.
fn current_manifest(data_dir: &Path, plan_id: &str) -> manifest::Manifest {
    let mut manifest = manifest::build(data_dir, plan_id, agentmux_common::time::now_ms());
    if let Some(old) = manifest::read(data_dir, plan_id).ok().flatten() {
        manifest::merge_missing(&mut manifest, old);
    }
    manifest
}

/// The answer when the plan has nothing left to take back.
fn nothing_to_undo(plan_id: &str, ready: Option<&create::ReadyState>) -> Value {
    json!({
        "ok": true, "planId": plan_id, "ready": ready, "removed": [], "workspaces": [],
        "tabs": [], "imported": 0, "boardTasks": 0, "vaultRequests": 0,
        "notes": ["there is nothing to undo"], "undone": false,
    })
}

/// Write down what an unfinished Undo did remove, in the ready record and in the memory-pass record.
fn record_part_undo(data_dir: &Path, plan_id: &str, left: &create::ReadyState) -> Result<(), String> {
    let failed = |e: String| format!("what was removed could not be recorded: {e}");
    plan::write_ready(data_dir, left).map_err(|e| failed(e.to_string()))?;
    if let Some(dreaming) = plan::read_dreaming(data_dir, plan_id)? {
        plan::write_dreaming(data_dir, &dream::without_removed(&dreaming, left)).map_err(|e| failed(e.to_string()))?;
    }
    Ok(())
}

/// An earlier undo kept the agents, and their imported sessions with them: this takes those out. `None` when the plan
/// holds none.
async fn remove_kept_imports(
    state: &AppState,
    data_dir: &Path,
    manifest: &manifest::Manifest,
    ready: Option<&create::ReadyState>,
    keep_record: bool,
) -> Option<Value> {
    let plan_id = manifest.plan_id.as_str();
    if crate::backend::move_in::ingest::written(data_dir, plan_id).is_empty() {
        return None;
    }
    let (count, notes, failed) = remove_imports(state, data_dir, plan_id, manifest).await;
    if !failed && !keep_record {
        remove_plan_record(data_dir, plan_id);
    }
    Some(json!({
        "ok": true, "planId": plan_id, "ready": ready, "removed": [], "workspaces": [],
        "tabs": [], "imported": count, "boardTasks": 0, "vaultRequests": 0,
        "notes": notes, "undone": !failed,
    }))
}

/// Record the outcome: a failed step keeps the manifest retryable; a clean undo marks it undone and
/// writes the undone ready record (or drops the plan record when nothing is kept).
fn seal_undo(
    data_dir: &Path,
    plan_id: &str,
    manifest: &mut manifest::Manifest,
    undone_ready: &Option<create::ReadyState>,
    keep_record: bool,
    failed: bool,
    now: i64,
) -> Result<bool, String> {
    if failed {
        manifest.updated_ms = now;
        let _ = manifest::write(data_dir, manifest);
        return Ok(false);
    }
    manifest.undone_ms = Some(now);
    manifest.updated_ms = now;
    if let Some(ready_state) = undone_ready {
        plan::write_ready(data_dir, ready_state).map_err(|e| format!("what was made was removed but the record could not be written: {e}"))?;
    }
    if keep_record {
        manifest::write(data_dir, manifest)?;
    } else {
        remove_plan_record(data_dir, plan_id);
    }
    Ok(true)
}

/// Stop the kept agents, or remove the created ones and the folders Move in made. Returns what went, the
/// proposals that failed, and whether any failed.
async fn undo_agents_and_folders(
    state: &AppState,
    ready: Option<&create::ReadyState>,
    keep_agents: bool,
    notes: &mut Vec<String>,
) -> (Vec<String>, Vec<String>, BTreeSet<String>, bool) {
    let mut removed = Vec::new();
    let mut workspaces = Vec::new();
    let mut failed_proposed = BTreeSet::new();
    let mut failed = false;
    let Some(ready_state) = ready else { return (removed, workspaces, failed_proposed, failed) };
    if keep_agents {
        notes.push("the agents it made are kept, stopped".to_string());
        for agent in &ready_state.agents {
            if let Err(e) = stop_kept_agent(state, agent).await {
                failed = true;
                failed_proposed.insert(agent.proposed_id.clone());
                notes.push(format!("{} could not be stopped: {e}", agent.name));
            }
        }
        return (removed, workspaces, failed_proposed, failed);
    }
    for agent in &ready_state.agents {
        match remove_agent(state, agent).await {
            Ok(()) => removed.push(agent.name.clone()),
            Err(e) => {
                failed = true;
                failed_proposed.insert(agent.proposed_id.clone());
                notes.push(format!("{} was left: {e}", agent.name));
            }
        }
    }
    take_back_written(state, ready_state, &failed_proposed, notes).await;
    if failed_proposed.is_empty() {
        let made = ready_state.clone();
        match tokio::task::spawn_blocking(move || created_folders(&made)).await {
            Ok((folders, mut folder_notes)) => {
                workspaces.extend(folders);
                notes.append(&mut folder_notes);
            }
            Err(e) => notes.push(format!("the folders could not be checked: {e}")),
        }
    }
    (removed, workspaces, failed_proposed, failed)
}

/// The memory passes this plan ran: applied ones reverted, a ready one rejected, a queued one held.
/// The second value is whether any pass was not undone, so the caller keeps the plan retryable instead
/// of marking it undone while imported memory is still active.
fn undo_dreams(state: &AppState, data_dir: &Path, plan_id: &str) -> (Vec<String>, bool) {
    let Ok(Some(dreaming)) = plan::read_dreaming(data_dir, plan_id) else { return (Vec::new(), false) };
    let mut notes = Vec::new();
    let mut failed = false;
    let now = agentmux_common::time::now_ms();
    for job in &dreaming.jobs {
        // Newest pass first: a later pass may have read what an earlier one wrote, so it comes off first, and
        // every pass goes, not only the latest — an applied pass followed by another passed the same checks
        // here and must be reverted too (#50157).
        for id in job.pass_ids().iter().rev() {
            let Ok(Some(dream)) = state.id_store.dream_get(id) else { continue };
            match dream.state.as_str() {
                dstate::APPLIED | dstate::PARTLY => {
                    let ran = super::app_api::dream_exec::dream_revert_impl(state, id, "person", now);
                    let (note, undone) = revert_outcome(&job.agent_name, ran);
                    failed |= !undone;
                    notes.push(note);
                }
                // A pass whose apply stopped part way has changed memory: it is undone, not rejected.
                dstate::READY if super::app_api::dream_exec::stopped_part_way(&dream, &state.id_store.dream_ops(id).unwrap_or_default()) => {
                    let ran = super::app_api::dream_exec::dream_revert_impl(state, id, "person", now);
                    let (note, undone) = revert_outcome(&job.agent_name, ran);
                    failed |= !undone;
                    notes.push(note);
                }
                dstate::READY => {
                    let _ = super::app_api::dream_exec::dream_reject_impl(state, id, "person", now);
                }
                dstate::QUEUED => {
                    let _ = state.id_store.dream_move(id, dstate::QUEUED, dstate::HELD, "the move-in was undone", "", now);
                }
                dstate::RUNNING | dstate::CHECKING => {
                    failed = true;
                    notes.push(format!("{}'s memory pass was still running; undo it in Memory when it ends", job.agent_name));
                }
                _ => {}
            }
        }
    }
    (notes, failed)
}

/// Read one revert attempt as its note and whether the pass was actually undone. Only `Ran::Done` counts:
/// a stale pass changed nothing and left the dream where it was, so it is a failure the caller must surface.
fn revert_outcome(agent_name: &str, ran: Result<super::app_api::dream_exec::Ran, String>) -> (String, bool) {
    use super::app_api::dream_exec::Ran;
    match ran {
        Ok(Ran::Done { .. }) => (format!("{agent_name}'s memory pass was undone"), true),
        Ok(Ran::Stale(files)) => (
            format!(
                "{agent_name}'s memory pass could not be undone: files changed since the pass read them: {}",
                files.join(", ")
            ),
            false,
        ),
        Err(e) => (format!("{agent_name}'s memory pass could not be undone: {e}"), false),
    }
}

/// Stop an agent the person chose to keep: its process ends and it stays wanted stopped.
pub(crate) async fn stop_kept_agent(state: &AppState, agent: &create::CreatedAgent) -> Result<(), String> {
    let blocks = crate::server::app_api::agent_block::agent_blocks_by_uid(&state.mstore, &agent.definition_id)
        .map_err(|e| format!("its panes could not be read: {e}"))?;
    let mut first_error = None;
    for found in blocks {
        match crate::sagas::agent_teardown::stop(state, &found.block.oid, true, None).await {
            Ok(_) => {}
            Err(e) if e.starts_with("NOT_RUNNING") => {
                crate::server::app_api::agent_attach::set_desired(
                    &state.mstore,
                    &found.block.oid,
                    crate::server::app_api::agent_attach::DESIRED_STOPPED,
                );
            }
            Err(e) => {
                if first_error.is_none() {
                    first_error = Some(e);
                }
            }
        }
    }
    first_error.map_or(Ok(()), Err)
}

/// Remove one made agent: its panes first, then the definition itself.
pub(crate) async fn remove_agent(state: &AppState, agent: &create::CreatedAgent) -> Result<(), String> {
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

async fn close_tabs(state: &AppState, manifest: &manifest::Manifest, skip: &BTreeSet<String>) -> (Vec<String>, Vec<String>, bool) {
    let mut closed = Vec::new();
    let mut notes = Vec::new();
    let mut failed = false;
    for tab in &manifest.tabs {
        if skip.contains(&tab.proposed_id) {
            continue;
        }
        let Some(found) = state.mstore.get::<crate::backend::obj::Tab>(&tab.tab_id).ok().flatten() else {
            continue;
        };
        // Only what Move in opened is closed: a pane the person added stays, and its tab with it.
        let done = if found.blockids.iter().all(|id| *id == tab.block_id) {
            crate::sagas::delete_tab::run(state, tab.workspace_id.clone(), tab.tab_id.clone())
                .await
                .map(|_| closed.push(tab.tab_id.clone()))
        } else {
            notes.push(format!("the tab {} was kept: it holds panes Move in did not open", tab.tab_id));
            if !found.blockids.contains(&tab.block_id) {
                continue;
            }
            crate::sagas::delete_block::run(state, tab.tab_id.clone(), tab.block_id.clone()).await.map(|_| ())
        };
        if let Err(e) = done {
            failed = true;
            notes.push(format!("the tab {} was left: {e}", tab.tab_id));
        }
    }
    (closed, notes, failed)
}

fn remove_seeded_board(state: &AppState, manifest: &manifest::Manifest) -> (usize, Vec<String>, bool) {
    let Some(board) = &manifest.board else { return (0, Vec::new(), false) };
    match state.work_store.work_board_remove_seeded(&board.board_id, &board.task_ids) {
        Ok(count) => {
            crate::server::work_queue::publish_changed(state);
            (count, Vec::new(), false)
        }
        Err(e) => (0, vec![format!("the Move in board could not be removed: {e}")], true),
    }
}

async fn remove_imports(
    state: &AppState,
    data_dir: &Path,
    plan_id: &str,
    manifest: &manifest::Manifest,
) -> (usize, Vec<String>, bool) {
    let fs = state.global_transcript_store.clone().unwrap_or_else(|| state.filestore.clone());
    let items = manifest.imported.clone();
    let data_dir = data_dir.to_path_buf();
    let plan_id = plan_id.to_string();
    let result = tokio::task::spawn_blocking(move || -> Result<(usize, Vec<String>, bool), String> {
        // Imported copies are named by session and hash, not by plan: another plan may still reference the same
        // file in its checkpoint. Keep a file another plan uses; undoing one plan never removes another's history.
        let referenced = other_plan_imports(&data_dir, &plan_id);
        let names = items.iter().map(|item| (item.zone.clone(), item.name.clone()));
        let (removed, notes, left) = delete_listed(names, &referenced, |zone, name| {
            FsZone { fs: fs.as_ref(), zone }.delete(name).map_err(|e| e.to_string())
        });
        let _ = ingest_checkpoint_keep(&data_dir, &plan_id, &left);
        Ok((removed, notes, !left.is_empty()))
    })
    .await;
    match result {
        Ok(Ok((count, notes, failed))) => (count, notes, failed),
        Ok(Err(e)) => (0, vec![e], true),
        Err(e) => (0, vec![format!("the imported sessions could not be removed: {e}")], true),
    }
}

/// Removes each `(zone, name)` file through `delete`, leaving those another plan references. Returns how many went,
/// what to tell the person, and the ones that could not be removed.
fn delete_listed(
    files: impl Iterator<Item = (String, String)>,
    referenced: &HashSet<(String, String)>,
    delete: impl Fn(&str, &str) -> Result<(), String>,
) -> (usize, Vec<String>, HashSet<(String, String)>) {
    let (mut removed, mut notes, mut left) = (0usize, Vec::new(), HashSet::new());
    for file in files {
        if referenced.contains(&file) {
            notes.push(format!("the imported session {} is kept because another move-in still references it", file.1));
            continue;
        }
        match delete(&file.0, &file.1) {
            Ok(()) => removed += 1,
            Err(e) => {
                notes.push(format!("an imported session {} was left: {e}", file.1));
                left.insert(file);
            }
        }
    }
    (removed, notes, left)
}

/// The (zone, name) files other plans' checkpoints still reference.
fn other_plan_imports(data_dir: &Path, plan_id: &str) -> HashSet<(String, String)> {
    let mut referenced = HashSet::new();
    let Ok(entries) = std::fs::read_dir(data_dir.join(plan::PLAN_ROOT)) else { return referenced };
    for entry in entries.flatten() {
        let Some(other) = entry.file_name().to_str().map(str::to_string) else { continue };
        if other == plan_id || !plan::valid_plan_id(&other) {
            continue;
        }
        for item in crate::backend::move_in::ingest::written(data_dir, &other) {
            referenced.insert((item.zone, item.name));
        }
    }
    referenced
}

/// The checkpoint is what an ongoing or a later run reads, and what says there is still something to remove: only the
/// files in `left` stay in it.
fn ingest_checkpoint_keep(data_dir: &Path, plan_id: &str, left: &HashSet<(String, String)>) -> Result<(), String> {
    use crate::backend::move_in::ingest;
    let mut book = ingest::read_checkpoint(data_dir, plan_id)?;
    let stays = |e: &ingest::Entry| left.contains(&(e.zone.clone(), e.name.clone()));
    // A file begun and never saved into the checkpoint is only in the import's notes, which the write below removes.
    let unsaved: Vec<ingest::Entry> = ingest::written(data_dir, plan_id)
        .into_iter()
        .filter(|e| stays(e) && !book.stored().any(|s| s.zone == e.zone && s.name == e.name))
        .collect();
    book.entries.retain(stays);
    book.replaced.retain(stays);
    book.entries.extend(unsaved);
    ingest::write_checkpoint(data_dir, &book)
}

async fn undo_vault_requests(state: &AppState, data_dir: &Path, plan_id: &str) -> (usize, Vec<String>, bool) {
    let dir = data_dir.to_path_buf();
    let pid = plan_id.to_string();
    let outcome = tokio::task::spawn_blocking(move || -> Result<(usize, Vec<String>, bool), String> {
        let now = agentmux_common::time::now_ms();
        let mut notes = Vec::new();
        let count = vault_store::mark_all_undone(&dir, &pid, now)?;
        if count > 0 {
            if let Err(e) = vault_store::sync_plan(&dir, &pid) {
                notes.push(format!("the Vault requests could not be synced: {e}"));
            }
        }
        if let Err(e) = vault_store::clear_secrets(&dir, &pid) {
            notes.push(e);
        }
        let failed = !notes.is_empty();
        Ok((count, notes, failed))
    })
    .await;
    match outcome {
        Ok(Ok((count, notes, failed))) => {
            if count > 0 {
                crate::server::vault_handlers::publish(state);
            }
            (count, notes, failed)
        }
        Ok(Err(e)) => (0, vec![format!("the Vault requests could not be removed: {e}")], true),
        Err(e) => (0, vec![format!("the Vault requests could not be removed: {e}")], true),
    }
}

fn stop_ongoing_for(app: &AppState, data_dir: &Path, plan_id: &str) -> bool {
    let _state = ongoing::lock_state();
    let Ok(Some(mut state)) = ongoing::read(data_dir) else { return false };
    if state.plan_id != plan_id {
        return false;
    }
    // Noted for the other installed versions even when this one's record is already off.
    let shared = app.global_transcript_store.as_ref().unwrap_or(&app.filestore);
    if let Err(e) = ongoing::note_off(shared) {
        tracing::warn!(plan = plan_id, error = %e, "move-in: undo could not note that ongoing importing is off");
    }
    if !state.enabled {
        return false;
    }
    ongoing::stop_polling(&mut state);
    ongoing::write(data_dir, &state).is_ok()
}

fn remove_plan_record(data_dir: &Path, plan_id: &str) {
    let dir = plan::plan_dir(data_dir, plan_id);
    let _ = std::fs::remove_dir_all(dir);
    if plan::last_plan_id(data_dir).as_deref() == Some(plan_id) {
        let _ = std::fs::remove_file(data_dir.join(plan::PLAN_ROOT).join(plan::LAST_JSON));
    }
}

/// A folder as one key, however it is written: `~` expanded, separators and letter case alike.
fn folder_key(path: &str) -> String {
    let full = crate::backend::base::expand_home_dir_safe(path);
    full.to_string_lossy().replace('\\', "/").trim_end_matches('/').to_lowercase()
}

/// Removes what AgentMux wrote into each removed agent's folder (its instructions and skills), which would otherwise
/// be read by whatever is run there next. A folder another agent works in is left alone.
async fn take_back_written(state: &AppState, ready: &create::ReadyState, failed: &BTreeSet<String>, notes: &mut Vec<String>) {
    let in_use: BTreeSet<String> = match state.mstore.agent_def_list() {
        Ok(agents) => agents.iter().map(|a| folder_key(&a.working_directory)).collect(),
        Err(e) => return notes.push(format!("the agents' files were left in their folders: the agents could not be listed: {e}")),
    };
    let folders: BTreeSet<String> = ready
        .agents
        .iter()
        .filter(|agent| !failed.contains(&agent.proposed_id))
        .map(|agent| agent.workspace.clone())
        .filter(|folder| !folder.trim().is_empty() && !in_use.contains(&folder_key(folder)))
        .collect();
    let taken = tokio::task::spawn_blocking(move || {
        folders.into_iter().map(|folder| (crate::backend::agent_config::remove_written(Path::new(&folder)), folder)).collect::<Vec<_>>()
    })
    .await;
    let Ok(taken) = taken else { return notes.push("the agents' files were left in their folders".to_string()) };
    for ((removed, kept), folder) in taken {
        if !removed.is_empty() {
            notes.push(format!("removed what AgentMux wrote in {folder}: {}", removed.join(", ")));
        }
        if !kept.is_empty() {
            notes.push(format!("kept {} in {folder}: it holds your changes", kept.join(", ")));
        }
    }
}

/// Take back the folders the step made, when they are empty, and say which ones still hold files.
fn created_folders(ready: &create::ReadyState) -> (Vec<String>, Vec<String>) {
    let mut removed = Vec::new();
    let mut notes = Vec::new();
    for agent in ready.agents.iter().chain(&ready.removed) {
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

#[cfg(test)]
mod tests {
    use super::*;

    use crate::server::app_api::dream_exec::Ran;

    /// A workspace with two tabs, and the manifest of the one Move in opened: its pane, plus `added` of the person's.
    async fn a_move_in_tab(state: &AppState, added: usize) -> (manifest::Manifest, String, Vec<String>) {
        use crate::server::tests::{dispatch_apply, seed_block, seed_tab};
        use agentmux_common::ipc::{Command, Event};
        let events = dispatch_apply(state, Command::CreateWorkspace { name: "w".into() }).await;
        let workspace_id = events
            .iter()
            .find_map(|e| match e {
                Event::WorkspaceCreated { workspace_id, .. } => Some(workspace_id.clone()),
                _ => None,
            })
            .unwrap();
        seed_tab(state, &workspace_id, "the person's").await;
        let tab_id = seed_tab(state, &workspace_id, "move in").await;
        let made = seed_block(state, &tab_id, json!({ "view": "term" })).await;
        let mut theirs = Vec::new();
        for _ in 0..added {
            theirs.push(seed_block(state, &tab_id, json!({ "view": "editor" })).await);
        }
        let manifest = manifest::Manifest {
            version: 1,
            plan_id: UNDO_PLAN.to_string(),
            updated_ms: UNDO_NOW,
            undone_ms: None,
            imported: Vec::new(),
            agents: Vec::new(),
            tabs: vec![manifest::ManifestTab {
                proposed_id: "p1".to_string(),
                workspace_id,
                tab_id: tab_id.clone(),
                block_id: made,
            }],
            board: None,
            vault_requests: Vec::new(),
        };
        (manifest, tab_id, theirs)
    }

    #[tokio::test]
    async fn undo_closes_its_own_pane_and_keeps_the_ones_the_person_added() {
        let state = crate::server::tests::test_state();
        let (manifest, tab_id, theirs) = a_move_in_tab(&state, 2).await;

        let (closed, _notes, failed) = close_tabs(&state, &manifest, &BTreeSet::new()).await;

        assert!(!failed);
        assert!(closed.is_empty(), "the tab holds the person's panes");
        let tab = state.mstore.get::<crate::backend::obj::Tab>(&tab_id).unwrap().unwrap();
        assert_eq!(tab.blockids, theirs);
    }

    #[tokio::test]
    async fn undo_closes_a_tab_that_holds_only_what_move_in_opened() {
        let state = crate::server::tests::test_state();
        let (manifest, tab_id, _) = a_move_in_tab(&state, 0).await;

        let (closed, _notes, failed) = close_tabs(&state, &manifest, &BTreeSet::new()).await;

        assert!(!failed);
        assert_eq!(closed, [tab_id.clone()]);
        assert!(state.mstore.get::<crate::backend::obj::Tab>(&tab_id).unwrap().is_none());
    }

    #[test]
    fn a_done_revert_is_undone() {
        let (note, undone) = revert_outcome("Ada", Ok(Ran::Done { steps: 3 }));
        assert!(undone);
        assert_eq!(note, "Ada's memory pass was undone");
    }

    #[test]
    fn a_stale_revert_is_not_undone() {
        let (note, undone) = revert_outcome("Ada", Ok(Ran::Stale(vec!["a.md".to_string(), "b.md".to_string()])));
        assert!(!undone);
        assert_eq!(
            note,
            "Ada's memory pass could not be undone: files changed since the pass read them: a.md, b.md"
        );
    }

    #[test]
    fn a_failed_revert_is_not_undone() {
        let (note, undone) = revert_outcome("Ada", Err("store unavailable".to_string()));
        assert!(!undone);
        assert_eq!(note, "Ada's memory pass could not be undone: store unavailable");
    }

    use crate::backend::move_in::dream;
    use crate::backend::storage::agent_native_memory_versions::content_hash;
    use crate::backend::storage::dreams::{memory_kind, op, trigger, Dream, DreamOp};
    use crate::server::app_api::dream_exec::{dream_apply_impl, dream_reject_impl};
    use crate::server::app_api::dream_target::target_of;
    use crate::server::app_api::{memory_read_impl, memory_write_impl};

    const UNDO_AGENT: &str = "agent-undo-1";
    const UNDO_NOW: i64 = 1_800_000_000_000;
    const UNDO_PLAN: &str = "plan-undo";

    fn undo_state(tmp: &std::path::Path) -> AppState {
        let state = crate::server::tests::test_state();
        let mut def = crate::backend::storage::AgentDefinition {
            working_directory: tmp.to_string_lossy().to_string(),
            ..crate::backend::storage::agents::test_agent_def(UNDO_AGENT, "Ada", "claude", "host", 0, "")
        };
        state.mstore.agent_def_insert(&mut def).unwrap();
        state
            .mstore
            .agent_content_set(&crate::backend::storage::AgentContent {
                agent_id: UNDO_AGENT.to_string(),
                content_type: "env".to_string(),
                content: format!("CLAUDE_CONFIG_DIR={}\n", tmp.display()),
                updated_at: 0,
            })
            .unwrap();
        state
    }

    fn rewrite_op(dream_id: &str, old: &str, new: &str) -> DreamOp {
        DreamOp {
            id: format!("{dream_id}-op0"),
            dream_id: dream_id.to_string(),
            seq: 0,
            op: op::REWRITE.to_string(),
            filename: "a.md".to_string(),
            merged_from: "[]".to_string(),
            base_hash: content_hash(old),
            base_text: old.to_string(),
            new_text: new.to_string(),
            reason: String::new(),
            evidence: "[]".to_string(),
            flags: "[]".to_string(),
            applied_version_id: String::new(),
            merged_bases: "[]".to_string(),
        }
    }

    fn ready_pass(state: &AppState, id: &str, old: &str, new: &str) {
        let d = Dream::queued(id, memory_kind::PERSONAL, UNDO_AGENT, trigger::PERSON, UNDO_NOW);
        state.id_store.dream_insert(&d).unwrap();
        for (from, to) in [(dstate::QUEUED, dstate::RUNNING), (dstate::RUNNING, dstate::READY)] {
            assert!(state.id_store.dream_move(id, from, to, "", "", UNDO_NOW).unwrap());
        }
        state.id_store.dream_ops_insert(id, &[rewrite_op(id, old, new)]).unwrap();
    }

    fn write_dreaming_with_passes(data_dir: &Path, pass_ids: &[&str]) {
        let mut dreaming = dream::State::new(UNDO_PLAN, UNDO_NOW);
        dreaming.jobs.push(dream::Job {
            proposed_id: "p1".to_string(),
            domain_id: "dom-1".to_string(),
            agent_name: "Ada".to_string(),
            agent_id: UNDO_AGENT.to_string(),
            workspace: String::new(),
            private: false,
            sessions: Vec::new(),
            missing_sessions: 0,
            all_left_out: false,
            estimate: dream::Estimate::default(),
            dream_ids: pass_ids.iter().map(|id| id.to_string()).collect(),
            legacy_dream_id: None,
            updated_ms: UNDO_NOW,
            agent_removed: false,
        });
        plan::write_dreaming(data_dir, &dreaming).unwrap();
    }

    fn a_text(state: &AppState) -> Option<String> {
        memory_read_impl(state, UNDO_AGENT, "a.md").ok().map(|r| r.content)
    }

    #[test]
    fn a_folder_written_with_a_tilde_is_the_same_folder() {
        let full = crate::backend::base::expand_home_dir_safe("~/work/site");
        assert_eq!(folder_key("~/work/site/"), folder_key(&full.to_string_lossy()));
    }

    fn pass_state(state: &AppState, id: &str) -> String {
        state.id_store.dream_get(id).unwrap().unwrap().state
    }

    // #51609: "keep the agents" keeps their imported sessions, which must still be removable afterwards.
    #[tokio::test]
    async fn sessions_kept_with_the_agents_can_be_removed_afterwards() {
        use crate::backend::move_in::ingest::{self, CheckpointBook, Entry};
        use crate::backend::storage::filestore::{FileMeta, FileOpts};

        let tmp = tempfile::tempdir().unwrap();
        let state = undo_state(tmp.path());
        let (zone, name) = ("move-in:claude_code", "import/s1/abcd1234/transcript.jsonl");
        let fs = state.global_transcript_store.clone().unwrap_or_else(|| state.filestore.clone());
        fs.make_file(zone, name, FileMeta::default(), FileOpts::default()).unwrap();
        let entry: Entry = serde_json::from_value(json!({
            "tool": "claude_code", "sessionId": "s1", "contentHash": "abcd1234", "zone": zone, "name": name, "bytes": 0,
        }))
        .unwrap();
        let book = CheckpointBook { plan_id: UNDO_PLAN.to_string(), entries: vec![entry], ..Default::default() };
        ingest::write_checkpoint(tmp.path(), &book).unwrap();

        let kept = undo_plan(&state, tmp.path(), UNDO_PLAN, true, false).await.unwrap();
        assert_eq!((kept["undone"].clone(), kept["importsKept"].clone()), (json!(true), json!(1)), "{kept}");
        assert_eq!(ingest::written(tmp.path(), UNDO_PLAN).len(), 1, "the record stays while it names sessions");

        let removed = undo_plan(&state, tmp.path(), UNDO_PLAN, false, false).await.unwrap();
        assert_eq!(removed["imported"], json!(1), "{removed}");
        assert!(fs.stat(zone, name).unwrap().is_none());
    }

    // Another installed version has its own ongoing record: undo's turn off reaches it through the store.
    #[tokio::test]
    async fn undo_turns_ongoing_importing_off_for_other_versions_too() {
        use crate::backend::move_in::ingest::{self, CheckpointBook, Entry};
        use crate::backend::move_in::stores::Home;

        let tmp = tempfile::tempdir().unwrap();
        let state = undo_state(tmp.path());
        let entry: Entry = serde_json::from_value(json!({
            "tool": "claude_code", "sessionId": "s1", "contentHash": "abcd1234", "zone": "move-in:claude_code",
            "name": "import/s1/abcd1234/transcript.jsonl", "bytes": 0,
        }))
        .unwrap();
        let book = CheckpointBook { plan_id: UNDO_PLAN.to_string(), entries: vec![entry], ..Default::default() };
        ingest::write_checkpoint(tmp.path(), &book).unwrap();
        ongoing::start(tmp.path(), UNDO_PLAN, UNDO_NOW, Vec::new()).unwrap();
        undo_plan(&state, tmp.path(), UNDO_PLAN, false, false).await.unwrap();

        let other = tempfile::tempdir().unwrap();
        ongoing::start(other.path(), UNDO_PLAN, UNDO_NOW, Vec::new()).unwrap();
        let fs = state.global_transcript_store.clone().unwrap_or_else(|| state.filestore.clone());
        ongoing::poll(&fs, other.path(), Home::current(), UNDO_NOW + 1).unwrap();
        assert!(!ongoing::read(other.path()).unwrap().unwrap().enabled);
    }

    #[test]
    fn a_session_that_could_not_be_removed_stays_recorded_for_the_next_try() {
        use crate::backend::move_in::ingest::{self, CheckpointBook, Entry};

        let tmp = tempfile::tempdir().unwrap();
        let entry = |name: &str| -> Entry {
            serde_json::from_value(json!({
                "tool": "claude_code", "sessionId": name, "contentHash": name, "zone": "z", "name": name, "bytes": 0,
            }))
            .unwrap()
        };
        let entries = vec![entry("goes"), entry("stays")];
        let replaced = vec![entry("old-goes"), entry("old-stays")];
        let book = CheckpointBook { plan_id: UNDO_PLAN.to_string(), entries, replaced, ..Default::default() };
        ingest::write_checkpoint(tmp.path(), &book).unwrap();
        // Begun by a run that ended before it saved the checkpoint.
        let note = serde_json::to_string(&entry("begun-stays")).unwrap();
        std::fs::write(plan::plan_dir(tmp.path(), UNDO_PLAN).join("writing.jsonl"), format!("{note}\n")).unwrap();

        let files = ["goes", "stays", "old-goes", "old-stays", "begun-stays"].into_iter().map(|name| ("z".to_string(), name.to_string()));
        let (removed, _notes, left) = delete_listed(files, &HashSet::new(), |_, name| {
            if name.ends_with("stays") { Err("the store is busy".to_string()) } else { Ok(()) }
        });
        ingest_checkpoint_keep(tmp.path(), UNDO_PLAN, &left).unwrap();

        assert_eq!(removed, 2);
        let written: Vec<String> = ingest::written(tmp.path(), UNDO_PLAN).into_iter().map(|e| e.name).collect();
        assert_eq!(written, ["stays", "begun-stays", "old-stays"]);
    }

    // #50157: a job can run a second pass after the first was applied. Undo must revert both, newest first —
    // reverting only the latest left the earlier pass's change (here the whole chain back to "A") in place.
    #[tokio::test]
    async fn undo_reverts_every_applied_pass_newest_first() {
        let tmp = tempfile::tempdir().unwrap();
        let state = undo_state(tmp.path());
        memory_write_impl(&state, UNDO_AGENT, "a.md", "A", None).unwrap();
        ready_pass(&state, "d1", "A", "A2");
        assert_eq!(dream_apply_impl(&state, "d1", "person", UNDO_NOW).unwrap(), Ran::Done { steps: 1 });
        ready_pass(&state, "d2", "A2", "A3");
        assert_eq!(dream_apply_impl(&state, "d2", "person", UNDO_NOW).unwrap(), Ran::Done { steps: 1 });
        assert_eq!(a_text(&state).as_deref(), Some("A3"));
        write_dreaming_with_passes(tmp.path(), &["d1", "d2"]);

        let (notes, failed) = undo_dreams(&state, tmp.path(), UNDO_PLAN);

        assert!(!failed, "notes: {notes:?}");
        assert_eq!(notes.len(), 2, "both passes were reverted: {notes:?}");
        assert_eq!(a_text(&state).as_deref(), Some("A"), "the chain reverts back to the pre-pass text");
        assert_eq!(pass_state(&state, "d1"), dstate::REVERTED);
        assert_eq!(pass_state(&state, "d2"), dstate::REVERTED);
    }

    // #50157: the latest pass being undecided (rejected by undo) must not spare an earlier applied pass.
    #[tokio::test]
    async fn undo_reverts_an_applied_pass_when_the_latest_is_rejected() {
        let tmp = tempfile::tempdir().unwrap();
        let state = undo_state(tmp.path());
        memory_write_impl(&state, UNDO_AGENT, "a.md", "A", None).unwrap();
        ready_pass(&state, "d1", "A", "A2");
        assert_eq!(dream_apply_impl(&state, "d1", "person", UNDO_NOW).unwrap(), Ran::Done { steps: 1 });
        ready_pass(&state, "d2", "A2", "A3");
        dream_reject_impl(&state, "d2", "person", UNDO_NOW).unwrap();
        write_dreaming_with_passes(tmp.path(), &["d1", "d2"]);

        let (notes, failed) = undo_dreams(&state, tmp.path(), UNDO_PLAN);

        assert!(!failed, "notes: {notes:?}");
        assert_eq!(a_text(&state).as_deref(), Some("A"), "the applied earlier pass is still reverted");
        assert_eq!(pass_state(&state, "d1"), dstate::REVERTED);
        assert_eq!(pass_state(&state, "d2"), dstate::REJECTED);
    }

    #[tokio::test]
    async fn undo_takes_back_a_pass_whose_apply_stopped_part_way() {
        let tmp = tempfile::tempdir().unwrap();
        let state = undo_state(tmp.path());
        memory_write_impl(&state, UNDO_AGENT, "a.md", "A", None).unwrap();
        ready_pass(&state, "d1", "A", "A2");
        // The apply wrote its file and stopped before noting it. It writes as the dream, which is what says the text is its own.
        assert!(state.id_store.dream_mark_applying("d1").unwrap());
        let dream = state.id_store.dream_get("d1").unwrap().unwrap();
        let detail = json!({ "dream_id": "d1", "op_id": "d1-op0" }).to_string();
        target_of(&state, &dream, "test").unwrap().write("a.md", "A2", "dream", &detail).unwrap();
        write_dreaming_with_passes(tmp.path(), &["d1"]);

        let (notes, failed) = undo_dreams(&state, tmp.path(), UNDO_PLAN);

        assert!(!failed, "notes: {notes:?}");
        assert_eq!(a_text(&state).as_deref(), Some("A"));
        assert_eq!(pass_state(&state, "d1"), dstate::REVERTED);
    }

    #[tokio::test]
    async fn undo_leaves_a_file_the_agent_gave_the_proposed_text_of_a_stopped_apply() {
        let tmp = tempfile::tempdir().unwrap();
        let state = undo_state(tmp.path());
        memory_write_impl(&state, UNDO_AGENT, "a.md", "A", None).unwrap();
        ready_pass(&state, "d1", "A", "A2");
        // The apply began and stopped before writing; the agent then wrote the same text itself.
        assert!(state.id_store.dream_mark_applying("d1").unwrap());
        memory_write_impl(&state, UNDO_AGENT, "a.md", "A2", None).unwrap();
        write_dreaming_with_passes(tmp.path(), &["d1"]);

        let (notes, failed) = undo_dreams(&state, tmp.path(), UNDO_PLAN);

        assert!(!failed, "notes: {notes:?}");
        assert_eq!(a_text(&state).as_deref(), Some("A2"));
    }
}
