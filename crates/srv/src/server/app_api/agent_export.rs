// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `Agents export` (`POST /api/v1/agent/export`): one agent saved as a portable archive file (`.abf`, kind `agent`):
//! its definition, Personal Memory and conversation in the history store's compact form (SPEC_MOVE_AN_AGENT_TO_ANOTHER_COMPUTER
//! section 4, step A of the build). The file is written as a stream, never held in memory and never base64.
//!
//! **Who may ask:** the agent itself, or the agent that leads it (its seat's lead). Another agent's conversation is
//! its own to share (`conversation_visibility`), so no other agent is let read it through here. **Where the file goes:**
//! under the caller's own working folder, never over an existing file, and never outside it by `..` or a link. A
//! container agent has no host folder to write to; its export arrives with the container step of the build.
//! Each export, and each refusal, is recorded in the audit log under the calling agent.

use std::io::BufWriter;
use std::path::{Component, Path, PathBuf};

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde::Deserialize;
use serde_json::{json, Value};

use super::agent_lifecycle::{actor_of, refuse, Actor, Refusal};
use crate::backend::agent_archive::build::{self, Inputs, Options};
use crate::backend::agent_archive::Limits;
use crate::server::caller::Caller;
use crate::server::quit_holds::QUIT_HOLDS;
use crate::server::state::AppState;

/// The audit entry's action.
pub(crate) const AUDIT_ACTION: &str = "agent.export";
/// The extension of an agent archive.
const EXTENSION: &str = "abf";

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct ExportRequest {
    /// The agent's id, slug or name (default: the caller's own).
    #[serde(default)]
    agent: Option<String>,
    /// What to put in: `memory`, `history` (default: both).
    #[serde(default)]
    include: Option<Vec<String>>,
    /// Also withhold anything shaped like a key or token. A saved file does by default; a move (`hand_over`) does not, and
    /// carries memory and history as they are: only the values AgentMux holds are withheld from it.
    #[serde(default)]
    scrub: Option<bool>,
    /// Where to write it, under the caller's working folder (default: `exports/<slug>-<time>.abf` there).
    #[serde(default)]
    to: Option<String>,
    /// A move by file: mark the agent handed over, stop it here and write the file, so it starts nowhere here until
    /// `Agents bring_back` (the file is then imported on the other computer, as a move). Not for an agent's own export:
    /// it would keep running; its leader or a person does it. A failed export puts the mark back as it was.
    #[serde(default)]
    hand_over: bool,
    /// Where the agent is going, for the mark (`Agents move`: the computer's name; default `a file`). Not an argument of
    /// the tool: only the move sets it.
    #[serde(skip)]
    hand_over_to: Option<String>,
    /// The file is a move's own, kept in AgentMux's data folder for the owner alone and not in any agent's folder. Not an
    /// argument of the tool: only the move sets it.
    #[serde(skip)]
    kept_by_move: bool,
}

impl ExportRequest {
    /// The export a move makes: the agent stopped, marked handed over to the computer `to`, and written to a file.
    pub(super) fn for_move(agent: &str, to: &str) -> Self {
        Self { agent: Some(agent.to_string()), include: None, scrub: Some(false), to: None, hand_over: true, hand_over_to: Some(to.to_string()), kept_by_move: true }
    }

    /// Whether the key-shape pass runs: on for a saved file, off for a move, unless the request says.
    fn scrubs(&self) -> bool {
        self.scrub.unwrap_or(!self.hand_over)
    }
}

pub(crate) async fn handle_agent_export(State(state): State<AppState>, caller: Option<Extension<Caller>>, Json(req): Json<ExportRequest>) -> Response {
    let caller = caller.map(|Extension(c)| c);
    match run(&state, caller.as_ref(), req).await {
        Ok(body) => Json(body).into_response(),
        Err(r) => (r.status, Json(json!({ "error": r.message }))).into_response(),
    }
}

async fn run(state: &AppState, caller: Option<&Caller>, req: ExportRequest) -> Result<Value, Refusal> {
    let actor = actor_of(state, caller, "export")?;
    let named = req.agent.clone().unwrap_or_else(|| actor.uid().to_string());
    match run_as(state, &actor, req).await {
        Ok(mut body) => {
            audit(state, &actor, &named, true, None, &format!("wrote {}", body["path"].as_str().unwrap_or("")));
            // A container agent reads the file where its container sees its working folder, not where the host keeps it.
            if !actor.is_person() {
                let def = state.mstore.agent_def_get(actor.uid()).ok().flatten();
                if let Some(def) = def.filter(|d| d.runtime().is_container()) {
                    let base = PathBuf::from(crate::backend::project_instructions::effective_working_dir(&def.working_directory, &def.name));
                    if let Some(inside) = body["path"].as_str().and_then(|host| container_path_for(&base, host)) {
                        body["path"] = json!(inside);
                    }
                }
            }
            Ok(body)
        }
        Err(r) => {
            audit(state, &actor, &named, false, Some(&r.message), "refused");
            Err(r)
        }
    }
}

fn audit(state: &AppState, actor: &Actor, target: &str, ok: bool, error: Option<&str>, note: &str) {
    let request_id = uuid::Uuid::new_v4().to_string();
    let block_id = state.reactive_handler.block_for_uid(actor.uid()).unwrap_or_default();
    let reason = format!("{} (uid {}): {note}", actor.slug(), actor.uid());
    state.reactive_handler.log_fleet_action_audit(Some(actor.slug()), target, &block_id, AUDIT_ACTION, ok, error, &request_id, Some(&reason));
}

pub(super) async fn run_as(state: &AppState, actor: &Actor, req: ExportRequest) -> Result<Value, Refusal> {
    let internal = |e: String| refuse(StatusCode::INTERNAL_SERVER_ERROR, format!("Agents export: {e}"));
    let (memory, history) = parse_include(req.include.as_deref())?;
    let scrub_shape = req.scrubs();

    let mstore = state.mstore.clone();
    let asked = req.agent.clone().unwrap_or_else(|| actor.uid().to_string());
    let (target, caller_def) = {
        let (mstore, actor_uid) = (mstore.clone(), actor.uid().to_string());
        tokio::task::spawn_blocking(move || {
            let uid = crate::backend::agent_resolve::resolve_agent_named(&mstore, asked.trim()).map_err(|e| refuse(StatusCode::NOT_FOUND, format!("no agent '{}' on this machine: {e}", asked.trim())))?;
            let target = mstore.agent_def_get(&uid).map_err(|e| refuse(StatusCode::INTERNAL_SERVER_ERROR, format!("Agents export: {e}")))?;
            let caller_def = mstore.agent_def_get(&actor_uid).map_err(|e| refuse(StatusCode::INTERNAL_SERVER_ERROR, format!("Agents export: {e}")))?;
            Ok::<_, Refusal>((target, caller_def))
        })
        .await
        .map_err(|e| internal(e.to_string()))??
    };
    let target = target.ok_or_else(|| refuse(StatusCode::NOT_FOUND, "no such agent on this machine"))?;
    let caller_def = caller_def.ok_or_else(|| refuse(StatusCode::UNAUTHORIZED, "the agent token names no agent on this machine"))?;

    if !actor.is_person() && target.id != caller_def.id && !crate::backend::agent_seat::lead_relation(&state.mstore, &caller_def.id, &target.id).is_primary() {
        return Err(refuse(
            StatusCode::FORBIDDEN,
            format!("Agents export saves your own conversation, or that of an agent you lead; {} is neither. Its conversation is shared through its own visibility setting.", target.name),
        ));
    }
    // The file is written on this computer for the agent the person named, not for the agent that signs for them.
    let writer = if actor.is_person() { &target } else { &caller_def };
    if req.hand_over && !actor.is_person() && target.id == actor.uid() {
        return Err(refuse(
            StatusCode::CONFLICT,
            "an agent cannot hand itself over: it keeps running and receiving messages until it is stopped, so it would still be alive here when the file is imported elsewhere. Ask the agent that leads it, or the person in My Agents, to export it with hand_over: true.",
        ));
    }
    // Before anything is stopped or marked.
    route_to_copy(state, &target, "export or move it")?;
    // A quit waits for it: a cut move would leave the agent marked as handed over with no file.
    let _quit = QUIT_HOLDS.hold("agent export");
    // The mark goes on before the agent is stopped and the file is built, so no start or message can bring it back to life in between.
    let _one_at_a_time = if req.hand_over { Some(claim_hand_over(&target)?) } else { None };
    let prior = if req.hand_over { Some(raise_fence(state, actor, &target).await?) } else { None };
    let kept_in = req.kept_by_move.then(super::agent_move_archive::dir);
    let hand_over_to = req.hand_over.then(|| req.hand_over_to.clone().unwrap_or_else(|| "a file".to_string()));
    let written = write_archive(state, &target, writer, req.to.as_deref(), (memory, history, scrub_shape), kept_in.as_deref(), hand_over_to).await;
    let (file, report, bytes) = match written {
        Ok(w) => w,
        Err(r) => {
            if let Some(prior) = prior {
                let _ = state.mstore.agent_handover_set(&target.id, prior.as_ref());
            }
            return Err(r);
        }
    };

    let signed = report.manifest.signature.is_some();
    let manifest_hash = crate::backend::memory::record::sha256_hex(&report.manifest.signed_bytes());
    let handed_over = if req.hand_over {
        super::agent_handover::mark_handed_over(state, &target, req.hand_over_to.as_deref().unwrap_or("a file"), &manifest_hash)
            .map_err(|e| internal(format!("the file is written, but the agent could not be marked as handed over: {e}")))?;
        true
    } else {
        false
    };
    Ok(json!({
        "handed_over": handed_over,
        "manifest_hash": manifest_hash,
        "path": file.to_string_lossy().replace('\\', "/"),
        "bytes": bytes,
        "agent": { "uid": report.manifest.agent.uid, "name": report.manifest.agent.name },
        "parts": report.manifest.parts.iter().map(|p| json!({ "path": p.path, "bytes": p.size })).collect::<Vec<_>>(),
        "memory_files": report.memory_files,
        "sessions": report.sessions,
        "signed": signed,
        "key_shapes_withheld": scrub_shape,
        "warnings": report.warnings,
        "not_in_it": "Vault values and grants, API keys and account sign-ins, skills and picked instruction sets, the agent's keys, its browser sign-ins, Global Memory, other agents, its working folder's files and the provider's own session file. The history is carried as it is: a secret someone pasted into the conversation that is not a value AgentMux holds is in the file.",
    }))
}

/// The model route a copy of `target` carries. One that is saved and can't be read refuses the export or the move: the copy
/// would arrive with none, on its harness's own sign-in, and nothing would say so. `then` is what the caller does once a model
/// is picked, for the refusal to say.
pub(super) fn route_to_copy(state: &AppState, target: &crate::backend::storage::AgentDefinition, then: &str) -> Result<Option<crate::backend::model_gateway::launch::Choice>, Refusal> {
    crate::backend::model_gateway::launch::saved_choice(&state.mstore, &target.id)
        .map_err(|e| refuse(StatusCode::CONFLICT, format!("{}'s saved model route can't be read ({e}). Pick a model for it, then {then}.", target.name)))
}

/// Builds and writes the file from a frozen read of the agent's stores: under the caller's working folder, or, for a move,
/// in `kept_in` (AgentMux's own folder for move archives, readable by this user alone).
async fn write_archive(
    state: &AppState,
    target: &crate::backend::storage::AgentDefinition,
    caller_def: &crate::backend::storage::AgentDefinition,
    to: Option<&str>,
    (memory, history, scrub_shape): (bool, bool, bool),
    kept_in: Option<&Path>,
    hand_over_to: Option<String>,
) -> Result<(PathBuf, build::Report, u64), Refusal> {
    let stamp = agentmux_common::time::now_ms();
    if let Some(dir) = kept_in {
        let private = |e: String| refuse(StatusCode::INTERNAL_SERVER_ERROR, format!("Agents export: {e}"));
        super::agent_move_archive::make_dir_private(dir).map_err(private)?;
        let file = super::agent_move_archive::file_in(dir, &target.slug, stamp);
        let (report, bytes) = write_archive_file(state, target, &file, (memory, history, scrub_shape), hand_over_to).await?;
        if let Err(e) = super::agent_move_archive::make_file_private(&file) {
            let _ = std::fs::remove_file(&file);
            return Err(private(e));
        }
        return Ok((file, report, bytes));
    }
    let base = PathBuf::from(crate::backend::project_instructions::effective_working_dir(&caller_def.working_directory, &caller_def.name));
    let to = to.map(|t| host_path_for(caller_def, &base, t));
    let file = resolve_output(&base, to.as_deref(), &format!("{}-{stamp}.{EXTENSION}", target.slug))?;
    let (report, bytes) = write_archive_file(state, target, &file, (memory, history, scrub_shape), hand_over_to).await?;
    Ok((file, report, bytes))
}

/// How the name of a file still being written ends.
const PART_END: &str = ".amux-export.part";
/// A part younger than this may be between its writer's steps: made and not locked yet, or closed and not renamed yet.
const PART_SETTLED: std::time::Duration = std::time::Duration::from_secs(60);

/// Whether `name` is one `write_new_whole` gives a file it is writing: `.<name>.<32 hex>.amux-export.part`.
fn is_export_part(name: &str) -> bool {
    name.strip_prefix('.')
        .and_then(|n| n.strip_suffix(PART_END))
        .and_then(|n| n.rsplit_once('.'))
        .is_some_and(|(_, id)| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// Removes what a cut export left in `folder`: it holds an agent's memory and conversation. A part that is being written
/// is locked by its writer, here or in another AgentMux, and stays.
fn remove_cut_exports(folder: &Path) {
    let Ok(entries) = std::fs::read_dir(folder) else { return };
    for entry in entries.flatten() {
        if !is_export_part(&entry.file_name().to_string_lossy()) {
            continue;
        }
        // Not following a link: only a file of our own making is removed.
        let Ok(meta) = entry.metadata() else { continue };
        let age = meta.modified().ok().and_then(|at| at.elapsed().ok());
        if !meta.is_file() || age.is_none_or(|age| age < PART_SETTLED) {
            continue;
        }
        let Ok(file) = std::fs::OpenOptions::new().write(true).open(entry.path()) else { continue };
        if file.try_lock().is_ok() {
            if let Err(e) = std::fs::remove_file(entry.path()) {
                tracing::warn!(path = %entry.path().display(), error = %e, "agent export: an unfinished file could not be removed");
            }
        }
    }
}

/// Makes a new file at `path`, whole or not at all: `fill` writes it under a temporary name beside it, and it takes its
/// own name only once it is on disk. Never over a file that is there. Returns what `fill` returned and the file's size.
fn write_new_whole<T>(path: &Path, fill: impl FnOnce(std::fs::File) -> Result<(T, std::fs::File), String>) -> Result<(T, u64), String> {
    let cannot = |e: std::io::Error| format!("cannot create {}: {e}", path.display());
    let name: String = path.file_name().map(|n| n.to_string_lossy().chars().take(60).collect()).unwrap_or_default();
    if let Some(folder) = path.parent() {
        remove_cut_exports(folder);
    }
    let part = path.with_file_name(format!(".{name}.{}{PART_END}", uuid::Uuid::new_v4().simple()));
    let handle = std::fs::OpenOptions::new().write(true).create_new(true).open(&part).map_err(cannot)?;
    // Held until the file is closed. A disk without locks refuses the sweep's too, so nothing is removed there.
    let _ = handle.try_lock();
    let placed = fill(handle).and_then(|(value, file)| {
        file.sync_all().map_err(cannot)?;
        let bytes = file.metadata().map(|m| m.len()).unwrap_or(0);
        drop(file);
        crate::backend::fs_ops::platform::rename_no_replace(&part, path).map_err(cannot)?;
        Ok((value, bytes))
    });
    if placed.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    placed
}

/// Builds the archive of `target` into `file` (a new file: never over one) from a frozen read of its stores. The place is the
/// caller's to choose and check: an agent's export writes under its own working folder, a retirement into the retired store.
pub(super) async fn write_archive_file(
    state: &AppState,
    target: &crate::backend::storage::AgentDefinition,
    file: &Path,
    (memory, history, scrub_shape): (bool, bool, bool),
    hand_over_to: Option<String>,
) -> Result<(build::Report, u64), Refusal> {
    let internal = |e: String| refuse(StatusCode::INTERNAL_SERVER_ERROR, format!("Agents export: {e}"));
    let (instance_id, host_hint, key) = match state.mstore.wan_identity().or_else(crate::backend::storage::wan_identity::global).and_then(|w| w.instance_ensure(&crate::backend::reactive::registry::local_host_label()).ok()) {
        Some(i) => (i.instance_id, i.host_hint, Some(i.private_key)),
        None => (String::new(), String::new(), None),
    };
    let opts = Options { memory, history, scrub_shape, hand_over_to, app_version: env!("CARGO_PKG_VERSION").to_string(), instance_id, host_hint };
    let mstore = state.mstore.clone();
    let id_store = state.id_store.clone();
    let transcripts = state.global_transcript_store.clone();
    let out_path = file.to_path_buf();
    let build_target = target.clone();
    // Held by the job itself too: the retirement comes here without `run_as`, and a caller may stop waiting.
    let quit = QUIT_HOLDS.hold("agent export");
    let (report, bytes) = tokio::task::spawn_blocking(move || -> Result<_, String> {
        let _quit = quit;
        let inputs = Inputs { mstore: &mstore, id_store: &id_store, transcripts: transcripts.as_deref() };
        let sign = move |bytes: &[u8]| -> Option<([u8; 32], [u8; 64])> {
            let seed = key?;
            let signing = ed25519_dalek::SigningKey::from_bytes(&seed);
            Some((signing.verifying_key().to_bytes(), ed25519_dalek::Signer::sign(&signing, bytes).to_bytes()))
        };
        let signer: Option<&dyn Fn(&[u8]) -> Option<([u8; 32], [u8; 64])>> = Some(&sign);
        write_new_whole(&out_path, |handle| {
            let (report, out) = build::build(BufWriter::new(handle), &build_target, &inputs, &opts, Limits::default(), signer).map_err(|e| e.to_string())?;
            Ok((report, out.into_inner().map_err(|e| e.to_string())?))
        })
    })
    .await
    .map_err(|e| internal(e.to_string()))?
    .map_err(internal)?;
    Ok((report, bytes))
}

/// A move by file marks the agent handed over first, then stops it through the normal stop path, so nothing can start it or
/// reach a live process between the stop and the file, and nothing writes to its conversation after the file is made.
/// Returns the mark it had before, to put back if the export fails. A refusal puts it back too.
pub(super) async fn raise_fence(state: &AppState, actor: &Actor, target: &crate::backend::storage::AgentDefinition) -> Result<Option<crate::registry::Handover>, Refusal> {
    refuse_if_shutdown_unconfirmable(state, target)?;
    let prior = state.mstore.agent_handover_get(&target.id).map_err(|e| refuse(StatusCode::INTERNAL_SERVER_ERROR, format!("Agents export: {e}")))?;
    if prior.as_ref().is_some_and(|m| m.state == crate::registry::Handover::MOVED) {
        return Err(refuse(
            StatusCode::CONFLICT,
            format!("{} already moved to another computer and may be running there. Bring it back first (Agents bring_back with force: true, only if it is not running there), then hand it over again.", target.name),
        ));
    }
    super::agent_handover::mark_handed_over(state, target, "a file", "").map_err(|e| refuse(StatusCode::INTERNAL_SERVER_ERROR, format!("Agents export: the agent could not be marked as handed over: {e}")))?;
    if let Err(r) = quiesce(state, actor, target).await {
        let _ = state.mstore.agent_handover_set(&target.id, prior.as_ref());
        return Err(r);
    }
    Ok(prior)
}

/// The agents a hand-over is under way for in this srv: a second one for the same agent would put back a mark the first
/// had already settled, so it is refused while the first runs.
static HAND_OVERS_IN_FLIGHT: std::sync::LazyLock<std::sync::Mutex<std::collections::HashSet<String>>> = std::sync::LazyLock::new(Default::default);

/// Held for the length of one hand-over; dropping it lets the next begin.
pub(super) struct HandOverClaim(String);

impl Drop for HandOverClaim {
    fn drop(&mut self) {
        HAND_OVERS_IN_FLIGHT.lock().unwrap_or_else(|e| e.into_inner()).remove(&self.0);
    }
}

/// Whether a hand-over of agent `uid` is under way in this srv: `bring_back` waits for it rather than clear the mark under it.
pub(super) fn hand_over_in_flight(uid: &str) -> bool {
    HAND_OVERS_IN_FLIGHT.lock().unwrap_or_else(|e| e.into_inner()).contains(uid)
}

pub(super) fn claim_hand_over(target: &crate::backend::storage::AgentDefinition) -> Result<HandOverClaim, Refusal> {
    if !HAND_OVERS_IN_FLIGHT.lock().unwrap_or_else(|e| e.into_inner()).insert(target.id.clone()) {
        return Err(refuse(StatusCode::CONFLICT, format!("{} is already being handed over: wait for that to finish.", target.name)));
    }
    Ok(HandOverClaim(target.id.clone()))
}

/// This build can confirm that a stopped agent has finished shutting down only for the controller most agents run on. An
/// agent in a pane with another kind of controller (ACP, App Server, a plain subprocess) stops asynchronously with nothing
/// to wait on, so a file made right after could lack its last output: refused until those controllers report it.
pub(super) fn refuse_if_shutdown_unconfirmable(state: &AppState, target: &crate::backend::storage::AgentDefinition) -> Result<(), Refusal> {
    let Some(ctrl) = state.reactive_handler.block_for_uid(&target.id).and_then(|b| crate::backend::blockcontroller::get_controller(&b)) else {
        return Ok(()); // no pane: nothing of it is running here
    };
    if ctrl.as_any().downcast_ref::<crate::backend::blockcontroller::persistent::PersistentSubprocessController>().is_some() {
        return Ok(());
    }
    Err(refuse(
        StatusCode::CONFLICT,
        format!("{} runs on a provider whose shutdown this build cannot yet confirm, so a file made right after stopping it could miss its last output. Nothing was changed. Moving it arrives with the transfer step of the move build.", target.name),
    ))
}

/// How long a stopped agent is given to finish shutting down before the export is refused.
const TEARDOWN_WAIT: std::time::Duration = std::time::Duration::from_secs(20);

/// Waits until no pane of this process holds agent `uid`'s lease, which its process releases as the last step of its teardown.
pub(super) async fn wait_for_teardown(uid: &str, limit: std::time::Duration) -> Result<(), ()> {
    let deadline = std::time::Instant::now() + limit;
    while crate::backend::blockcontroller::persistent::lifecycle::local_holder_of(uid, "").is_some() {
        if std::time::Instant::now() >= deadline {
            return Err(());
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    Ok(())
}

pub(super) async fn quiesce(state: &AppState, actor: &Actor, target: &crate::backend::storage::AgentDefinition) -> Result<(), Refusal> {
    let stopped = super::agent_lifecycle::stop(state, actor, &super::agent_lifecycle::LifecycleRequest::of(&target.id)).await?;
    if stopped.get("pending").is_some_and(|p| !p.is_null()) {
        return Err(refuse(
            StatusCode::CONFLICT,
            format!("{} has not stopped yet: its user has {} seconds to keep it running. Try again once it has stopped; nothing was written.", target.name, crate::sagas::pending_shutdown::OVERRIDE_WINDOW.as_secs()),
        ));
    }
    // The stop returns when the kill is sent. The pane lets go of the agent's lease only once the process is gone, its output
    // read to the end and the conversation's last segment closed, so the file is not built before then.
    wait_for_teardown(&target.id, TEARDOWN_WAIT).await.map_err(|_| {
        refuse(StatusCode::CONFLICT, format!("{} is still shutting down. Nothing was written; try again in a few seconds.", target.name))
    })?;
    // The stop above reaches this AgentMux's own panes only. An agent that runs in another AgentMux on this computer holds
    // the host-wide lease; a file made now would leave it running there, so the export waits until it has stopped there.
    crate::backend::agent_admission::check_before_spawn(
        crate::backend::agent_admission::lease_store_for(state.mstore.shared_agent_registry()),
        &target.id,
        &target.name,
        &state.boot_id,
    )
    .await
    .map_err(|why| {
        refuse(StatusCode::CONFLICT, match crate::backend::agent_admission::is_admission_refusal(&why) {
            true => format!("{} is running in another AgentMux on this computer, so it cannot be handed over from here: stop it there first. Nothing was written. ({why})", target.name),
            false => format!("{why} Nothing was written."),
        })
    })?;
    Ok(())
}

fn parse_include(include: Option<&[String]>) -> Result<(bool, bool), Refusal> {
    let Some(list) = include else { return Ok((true, true)) };
    let (mut memory, mut history) = (false, false);
    for item in list {
        match item.as_str() {
            "memory" => memory = true,
            "history" => history = true,
            other => return Err(refuse(StatusCode::BAD_REQUEST, format!("INVALID_ARG: include {other:?}: this build carries memory and history (the working folder's files and the provider's session file come with later steps)"))),
        }
    }
    Ok((memory, history))
}

/// The file to write: `to` under `base` (relative, or absolute inside it), or `exports/<default_name>` there.
/// Never an existing file, never a name with `..`, never through a link that leaves `base`.
pub(crate) fn resolve_output(base: &Path, to: Option<&str>, default_name: &str) -> Result<PathBuf, Refusal> {
    let bad = |m: String| refuse(StatusCode::BAD_REQUEST, format!("INVALID_ARG: to: {m}"));
    std::fs::create_dir_all(base).map_err(|e| refuse(StatusCode::INTERNAL_SERVER_ERROR, format!("Agents export: your working folder {} is not usable: {e}", base.display())))?;
    let root = base.canonicalize().map_err(|e| refuse(StatusCode::INTERNAL_SERVER_ERROR, format!("Agents export: {e}")))?;
    let wanted = match to.map(str::trim).filter(|t| !t.is_empty()) {
        Some(t) => {
            let p = Path::new(t);
            if p.components().any(|c| matches!(c, Component::ParentDir)) {
                return Err(bad("a path with .. is not allowed".to_string()));
            }
            if p.is_absolute() { p.to_path_buf() } else { root.join(p) }
        }
        None => root.join("exports").join(default_name),
    };
    if wanted.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).as_deref() != Some(EXTENSION) {
        return Err(bad(format!("the file ends in .{EXTENSION}")));
    }
    let Some(parent) = wanted.parent() else { return Err(bad("no folder to write in".to_string())) };
    // The folder is made under the root only after the lexical check that it is under it.
    let lexical_parent: PathBuf = parent.components().collect();
    // The folder is named in any of its spellings: canonical (`\?\` on Windows), plain, or as it was given.
    if !lexical_parent.starts_with(&root) && !lexical_parent.starts_with(plain(root.clone())) && !lexical_parent.starts_with(base) {
        return Err(bad(format!("the file goes under your working folder, {}", root.display())));
    }
    // Nothing is made before the deepest folder that exists is known to be inside the root: a link in the working
    // folder that leads out would otherwise get a folder made beyond it before the request was refused.
    let mut existing = parent;
    while std::fs::symlink_metadata(existing).is_err() {
        match existing.parent() {
            Some(up) => existing = up,
            None => break,
        }
    }
    let real_existing = existing.canonicalize().map_err(|_| bad(format!("{} is not a folder that can be written in", existing.display())))?;
    if !real_existing.starts_with(&root) {
        return Err(bad(format!("that folder leads outside your working folder, {}", root.display())));
    }
    std::fs::create_dir_all(parent).map_err(|e| refuse(StatusCode::INTERNAL_SERVER_ERROR, format!("Agents export: cannot make {}: {e}", parent.display())))?;
    let real_parent = parent.canonicalize().map_err(|e| refuse(StatusCode::INTERNAL_SERVER_ERROR, format!("Agents export: {e}")))?;
    if !real_parent.starts_with(&root) {
        return Err(bad(format!("that folder leads outside your working folder, {}", root.display())));
    }
    let name = wanted.file_name().ok_or_else(|| bad("no file name".to_string()))?;
    let file = plain(real_parent.join(name));
    if file.exists() {
        return Err(refuse(StatusCode::CONFLICT, format!("{} exists; Agents export never overwrites: choose another name", file.display())));
    }
    Ok(file)
}

/// Where a container agent's working folder appears in its container. The folder is bound there, so a path under it is the
/// same file on both sides.
const IN_CONTAINER: &str = crate::backend::container::CONTAINER_WORKSPACE_DIR;

/// `path` as the caller wrote it, as the host sees it: a container agent names its files as its container does (`/workspace/...`),
/// and the same file is under its working folder on the host. Any other path, and any path of a host agent, is unchanged.
pub(crate) fn host_path_for(caller: &crate::backend::storage::AgentDefinition, base: &Path, path: &str) -> String {
    if !caller.runtime().is_container() {
        return path.to_string();
    }
    let path = path.trim();
    match path.strip_prefix(IN_CONTAINER) {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => base.join(rest.trim_start_matches('/')).to_string_lossy().into_owned(),
        _ => path.to_string(),
    }
}

/// The reverse: the file at host path `host` under `base`, as the container names it. `None` when it is not under `base`.
/// `host` comes from `resolve_output`, which builds it from the canonical form of the working folder, so `base` is tried as
/// written and in its canonical spelling (a link in it, or a Windows short name like `RUNNER~1`, makes the two differ).
pub(crate) fn container_path_for(base: &Path, host: &str) -> Option<String> {
    let host = Path::new(host);
    let canonical = base.canonicalize().ok().map(plain);
    let rest = host.strip_prefix(base).ok().or_else(|| canonical.as_deref().and_then(|c| host.strip_prefix(c).ok()))?;
    let rest: Vec<String> = rest.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
    Some(format!("{IN_CONTAINER}/{}", rest.join("/")))
}

/// The archive to read: `file` under `base` (relative, or absolute inside it), an existing regular `.abf` file, reached by
/// no `..` and no link that leaves `base`. The same folder `Agents export` writes to, so a file an agent or the person put
/// there is the one it imports.
pub(crate) fn resolve_input(base: &Path, file: &str) -> Result<PathBuf, (StatusCode, String)> {
    let bad = |m: String| (StatusCode::BAD_REQUEST, format!("INVALID_ARG: file: {m}"));
    let file = file.trim();
    if file.is_empty() {
        return Err(bad("give the archive: a name or path ending .abf under your working folder".to_string()));
    }
    let root = base.canonicalize().map_err(|_| bad(format!("your working folder {} does not exist yet, so there is no file in it", base.display())))?;
    let p = Path::new(file);
    if p.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(bad("a path with .. is not allowed".to_string()));
    }
    let wanted = if p.is_absolute() { p.to_path_buf() } else { root.join(p) };
    if wanted.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).as_deref() != Some(EXTENSION) {
        return Err(bad(format!("the file ends in .{EXTENSION}")));
    }
    let real = wanted.canonicalize().map_err(|_| (StatusCode::NOT_FOUND, format!("no file {}", wanted.display())))?;
    if !real.starts_with(&root) {
        return Err(bad(format!("the file is read from under your working folder, {}", root.display())));
    }
    if !real.is_file() {
        return Err(bad(format!("{} is not a file", real.display())));
    }
    Ok(plain(real))
}

/// The path without the `\?\` prefix a canonical Windows path carries, which nothing a person reads should show.
fn plain(path: PathBuf) -> PathBuf {
    let text = path.to_string_lossy();
    match text.strip_prefix(r"\\?\") {
        Some(rest) if !rest.starts_with("UNC\\") => PathBuf::from(rest.to_string()),
        _ => path,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_next_export_removes_what_a_cut_one_left() {
        let dir = tempfile::tempdir().unwrap();
        let ago = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
        let file = |name: &str| {
            let path = dir.path().join(name);
            std::fs::write(&path, b"memory and conversation").unwrap();
            path
        };
        let aged = |name: &str| {
            let path = file(name);
            std::fs::OpenOptions::new().write(true).open(&path).unwrap().set_modified(ago).unwrap();
            path
        };
        let id = "0123456789abcdef0123456789abcdef";
        let cut = aged(&format!(".a.abf.{id}.amux-export.part"));
        // Another export is writing this one: it holds the file's lock.
        let held = aged(&format!(".b.abf.{id}.amux-export.part"));
        let writer = std::fs::OpenOptions::new().write(true).open(&held).unwrap();
        writer.try_lock().unwrap();
        // Too young to tell, and files that are not an export's.
        let young = file(&format!(".c.abf.{id}.amux-export.part"));
        let others = [aged("notes.part"), aged(".notes.part"), aged(&format!(".d.abf.{id}.part")), aged(".e.abf.0123.amux-export.part")];

        write_new_whole(&dir.path().join("new.abf"), |file| Ok(((), file))).unwrap();

        assert!(!cut.exists(), "a cut export's file is removed");
        assert!(held.exists(), "a running export's file stays");
        assert!(young.exists());
        for other in others {
            assert!(other.exists(), "{}", other.display());
        }
    }

    #[test]
    fn a_new_file_has_its_name_only_once_it_is_whole() {
        use std::io::Write;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.abf");
        let names = || std::fs::read_dir(dir.path()).unwrap().count();

        let written = write_new_whole(&path, |mut file| {
            file.write_all(b"half").unwrap();
            assert!(!path.exists(), "a quit here must leave nothing under the file's own name");
            file.write_all(b" and whole").unwrap();
            Ok(((), file))
        });
        assert_eq!(written.unwrap().1, 14);
        assert_eq!(std::fs::read(&path).unwrap(), b"half and whole");
        assert_eq!(names(), 1);

        // Never over a file that is there, and a failure leaves nothing of its own.
        assert!(write_new_whole(&path, |file| Ok(((), file))).is_err());
        let failed: Result<((), u64), String> = write_new_whole(&dir.path().join("b.abf"), |_file| Err("no".to_string()));
        assert!(failed.is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"half and whole");
        assert_eq!(names(), 1);
    }

    #[test]
    fn a_container_names_the_file_by_where_its_working_folder_is_bound_however_the_folder_is_spelled() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("work").join("exports")).unwrap();
        let canonical = plain(dir.path().join("work").canonicalize().unwrap());
        let file = canonical.join("exports").join("a.abf");
        // As written, and spelled another way that is the same folder (`..` is not folded by the path comparison).
        let respelled = dir.path().join("work").join("exports").join("..");
        for base in [canonical.clone(), respelled] {
            assert_eq!(container_path_for(&base, file.to_str().unwrap()).as_deref(), Some("/workspace/exports/a.abf"), "{base:?}");
        }
        let elsewhere = tempfile::tempdir().unwrap();
        assert_eq!(container_path_for(&canonical, elsewhere.path().join("a.abf").to_str().unwrap()), None);
    }

    #[test]
    fn the_file_goes_under_the_working_folder_and_nowhere_else() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().join("work");
        let ok = resolve_output(&base, None, "a-1.abf").map_err(|r| r.message).unwrap();
        assert!(ok.ends_with("exports/a-1.abf") || ok.ends_with("exports\\a-1.abf"), "{ok:?}");
        assert!(resolve_output(&base, Some("keep/me.abf"), "x.abf").is_ok());
        // The path a first export answered with (the plain spelling of the canonical folder) names a file in it too.
        let named = plain(base.canonicalize().unwrap()).join("again.abf");
        assert!(resolve_output(&base, Some(named.to_str().unwrap()), "x.abf").is_ok(), "{named:?}");
        for bad in ["../out.abf", "a/../../out.abf", "notes.txt", "x.abf.exe", ""] {
            let r = resolve_output(&base, Some(bad), "d.abf");
            assert!(bad.is_empty() && r.is_ok() || r.is_err(), "{bad}");
        }
        let outside = dir.path().join("elsewhere").join("x.abf");
        let err = resolve_output(&base, Some(outside.to_str().unwrap()), "d.abf").unwrap_err();
        assert_eq!(err.status, StatusCode::BAD_REQUEST, "{}", err.message);
    }

    #[test]
    fn an_existing_file_is_never_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let first = resolve_output(dir.path(), Some("a.abf"), "d.abf").map_err(|r| r.message).unwrap();
        std::fs::write(&first, b"x").unwrap();
        let err = resolve_output(dir.path(), Some("a.abf"), "d.abf").unwrap_err();
        assert_eq!(err.status, StatusCode::CONFLICT);
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_that_is_a_link_out_of_the_working_folder_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().join("work");
        std::fs::create_dir_all(&base).unwrap();
        let outside = dir.path().join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, base.join("link")).unwrap();
        assert!(resolve_output(&base, Some("link/x.abf"), "d.abf").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn a_new_folder_under_a_link_that_leaves_the_working_folder_is_not_made() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().join("work");
        std::fs::create_dir_all(&base).unwrap();
        let outside = dir.path().join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, base.join("link")).unwrap();
        assert!(resolve_output(&base, Some("link/newdir/x.abf"), "d.abf").is_err());
        assert!(!outside.join("newdir").exists(), "refused before anything was made beyond the link");
        // A link to nowhere is refused as well, and makes nothing.
        std::os::unix::fs::symlink(dir.path().join("nowhere"), base.join("dangling")).unwrap();
        assert!(resolve_output(&base, Some("dangling/x.abf"), "d.abf").is_err());
        assert!(!dir.path().join("nowhere").exists());
    }

    #[test]
    fn an_archive_is_read_only_from_under_the_working_folder() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().join("work");
        std::fs::create_dir_all(base.join("in")).unwrap();
        std::fs::write(base.join("in/a.abf"), b"x").unwrap();
        std::fs::write(base.join("in/a.txt"), b"x").unwrap();
        std::fs::write(dir.path().join("outside.abf"), b"x").unwrap();
        assert!(resolve_input(&base, "in/a.abf").is_ok());
        assert!(resolve_input(&base, base.join("in/a.abf").to_str().unwrap()).is_ok());
        for (bad, status) in [
            ("../outside.abf", StatusCode::BAD_REQUEST),
            ("in/a.txt", StatusCode::BAD_REQUEST),
            ("in", StatusCode::BAD_REQUEST),
            ("in/none.abf", StatusCode::NOT_FOUND),
            ("", StatusCode::BAD_REQUEST),
        ] {
            let err = resolve_input(&base, bad).unwrap_err();
            assert_eq!(err.0, status, "{bad}: {}", err.1);
        }
        let outside = dir.path().join("outside.abf");
        assert_eq!(resolve_input(&base, outside.to_str().unwrap()).unwrap_err().0, StatusCode::BAD_REQUEST);
    }

    #[test]
    fn a_move_carries_memory_and_history_as_they_are_and_a_saved_file_withholds_key_shapes() {
        let ask = |scrub: Option<bool>, hand_over: bool| ExportRequest { agent: None, include: None, scrub, to: None, hand_over, hand_over_to: None, kept_by_move: false };
        assert!(!ExportRequest::for_move("a", "niche").scrubs(), "a move runs no key-shape pass");
        assert!(!ask(None, true).scrubs(), "a move by file runs none either");
        assert!(ask(None, false).scrubs(), "an ordinary export keeps its default");
        assert!(ask(Some(true), true).scrubs(), "a request that asks for it gets it");
        assert!(!ask(Some(false), false).scrubs());
    }

    #[test]
    fn include_takes_memory_and_history_and_nothing_else() {
        assert_eq!(parse_include(None).map_err(|r| r.message).unwrap(), (true, true));
        assert_eq!(parse_include(Some(&["history".to_string()])).map_err(|r| r.message).unwrap(), (false, true));
        assert!(parse_include(Some(&["workspace".to_string()])).is_err());
    }
}

#[cfg(test)]
#[path = "tests/agent_export_tests.rs"]
mod handler_tests;
