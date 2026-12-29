// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `POST /agentmux/reactive/register`: a pane says which agent it runs.

use axum::{
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Json, Response},
};
use serde_json::json;

use crate::backend::blockcontroller;
use crate::backend::reactive::registry as agent_registry;
use crate::backend::{base, subagent_watcher};
use crate::server::AppState;

#[derive(serde::Deserialize)]
pub(in crate::server) struct RegisterRequest {
    agent_id: String,
    block_id: String,
    tab_id: Option<String>,
}

pub(in crate::server) async fn handle_reactive_register(
    State(state): State<AppState>,
    caller: Option<axum::Extension<crate::server::caller::Caller>>,
    Json(mut req): Json<RegisterRequest>,
) -> Response {
    let sent_name = req.agent_id.clone();
    req.agent_id = crate::backend::reactive::sanitize::route_name(&sent_name).unwrap_or_default();
    tracing::info!(agent_id = %req.agent_id, block_id = %req.block_id, "reactive register request");
    let uid = block_uid(&state, &req.block_id).await;
    if let Some(refusal) = crate::server::pane_binding::register_refusal(&state, caller.as_deref(), &req.block_id, uid.as_deref(), &sent_name, &req.agent_id).await {
        return refusal;
    }
    // Not an agent of this computer: registered, it would be announced to the others as one of its own, and a
    // message for that name would be sent to the view.
    if shows_another_computers_agent(&state, &req.block_id) {
        return Json(json!({ "success": true, "registered": false })).into_response();
    }
    if let Some(refusal) = live_in_another_instance(&state, &req, uid.as_deref()).await {
        return refusal;
    }
    match state.reactive_handler.register_agent_full(
        &req.agent_id,
        &req.block_id,
        req.tab_id.as_deref(),
        0,
        None,
        uid.as_deref(),
        "registration.no_uid.http_register",
    ) {
        Ok(()) => {
            announce_registration(&state, &req);
            Json(json!({"success": true})).into_response()
        }
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": e})),
        )
            .into_response(),
    }
}

/// Whether the pane `block_id` is a view of an agent that runs on another computer (a remote pane).
fn shows_another_computers_agent(state: &AppState, block_id: &str) -> bool {
    let block = state.mstore.get::<crate::backend::obj::Block>(block_id).ok().flatten();
    block.is_some_and(|block| !crate::backend::obj::meta_get_string(&block.meta, "remote:computer", "").is_empty())
}

/// Identity M2 (spec §4.4.1 row 3): a presence signal keyed by block. The sent name, as its
/// route name, becomes the display binding and the cross-instance registries' name, but
/// identity is NOT taken from it (it may be a stale meta value or an id the agent emitted over
/// OSC). The UID comes from the row the server made for this block, read on `spawn_blocking`
/// like every async-handler store read (#1782).
async fn block_uid(state: &AppState, block_id: &str) -> Option<String> {
    let mstore = state.mstore.clone();
    let block_id = block_id.to_string();
    tokio::task::spawn_blocking(move || crate::backend::agent_resolve::uid_for_block(&mstore, &block_id))
        .await
        .unwrap_or_else(|e| {
            tracing::warn!(error = %e, "reactive register: uid lookup task failed — registering by name");
            None
        })
}

/// One live instance per agent (SPEC_AGENT_SINGLE_LIVE_INSTANCE_2026_09_24 Phase 1, I9): a pane
/// whose agent runs in another instance on this host must not register it. The cross-instance
/// registries written below send this agent's jekts to the freshest entry, so registering here
/// would pull the live instance's messages to a pane refused its turns. The frontend only logs a
/// failed registration; it doesn't retry.
async fn live_in_another_instance(state: &AppState, req: &RegisterRequest, uid: Option<&str>) -> Option<Response> {
    let uid = uid?;
    let refusal = crate::backend::agent_admission::check_before_spawn(
        crate::backend::agent_admission::lease_store_for(state.mstore.shared_agent_registry()),
        uid,
        &req.agent_id,
        &state.boot_id,
    )
    .await
    .err()?;
    tracing::warn!(
        agent_id = %req.agent_id,
        block_id = %req.block_id,
        uid,
        why = %refusal,
        "reactive register refused: the agent may not run here now"
    );
    Some((StatusCode::CONFLICT, Json(json!({ "success": false, "error": refusal }))).into_response())
}

/// What a registration that went through sets going: the block's controller, the registries other
/// instances read, the subagent watch, the cloud subscription and the Swarm's event.
fn announce_registration(state: &AppState, req: &RegisterRequest) {
    // Refresh the block's own captured identity too (#2697): this path can re-register a
    // block_id under a different agent_id (a rename, a changed cmd:env), and a stale
    // controller `agent_id()` would make `inject_message_inner`'s recipient check (#2695)
    // reject the agent's own correctly-addressed messages. `None` (untracked block, or a
    // controller without `agent_id()`/`set_agent_id()`) is a no-op.
    if let Some(ctrl) = blockcontroller::get_controller(&req.block_id) {
        ctrl.set_agent_id(Some(req.agent_id.clone()));
    }

    // Also write to the cross-instance file registry so other AgentMux instances can
    // forward inject requests here.
    let data_dir = base::get_mux_data_dir();
    agent_registry::write(&data_dir, &req.agent_id, &state.local_web_url, &req.block_id);

    // And to the host-global shared registry (Tier 2b), so instances in OTHER channels
    // reach this agent too (#1916).
    agent_registry::write_shared_from_env(&req.agent_id, &state.local_web_url, &req.block_id);

    watch_subagents(state, req);

    // A new agent that nothing starts a first turn for is given one, with its introduction (`server::agent_intro_start`).
    crate::server::agent_intro_start::watch(state, &req.block_id);

    // Subscribe the display and stable names; cloud senders address the stable one.
    if let Some(sub) = crate::muxbus::cloud_subscriber::get_global_subscriber() {
        state.reactive_handler.names_for_block(&req.block_id).iter().for_each(|n| sub.add_agent(n));
    }

    // Notify the Swarm view so it calls AgentTrackedBlocksCommand and shows this pane. A
    // dedicated event name, because `useProcessCount` (on agent:process-added/-exited)
    // would take this for a phantom OS process and show a spurious ⚙ N badge or the
    // kill-tree modal on pane close.
    state.broker.publish_event::<crate::backend::mps_events::AgentReactiveRegistered>(&crate::backend::mps_events::BlockRefEvent { block_id: req.block_id.clone() }, vec![format!("block:{}", req.block_id)], 0);
}

/// Auto-watch this agent's Claude Code config dir for subagent JSONL files. `block_id`
/// stamps subagent events with the owning pane so the frontend routes ⚡ panels to it
/// only. The dir comes from the block's own `cmd:env` (see `resolve_claude_config_dir`).
fn watch_subagents(state: &AppState, req: &RegisterRequest) {
    let block = state.mstore.get::<crate::backend::obj::Block>(&req.block_id).ok().flatten();
    let empty_meta = crate::backend::obj::MetaMapType::new();
    let meta = || block.as_ref().map(|b| &b.meta).unwrap_or(&empty_meta);
    let bound_dir_now = || {
        crate::identity::resolver::resolve_bound_oauth_config_dir(&state.mstore, &state.id_store, &state.identity_store, &req.block_id)
    };
    // An identity-bound agent's real CLAUDE_CONFIG_DIR is never the stale `cmd:env`
    // snapshot (`resolve_claude_config_dir`,
    // SPEC_SUBAGENT_WATCHER_IDENTITY_BOUND_CONFIG_DIR_2026_08_22.md).
    let bound_dir = bound_dir_now();
    crate::identity::foreign_dir::heal_block_config_dir_env(&state.mstore, block.as_ref(), bound_dir.as_deref());
    let run_dir = |bound| subagent_watcher::resolve_run_config_dir(&state.mstore, &req.block_id, meta(), &req.agent_id, bound);
    let Some(config_dir) = run_dir(bound_dir) else { return };
    state.subagent_watcher.watch_agent(&req.agent_id, &req.block_id, config_dir.clone());

    // Re-resolve now that the watch is installed (#2980): an `agent_identity_link`
    // write on another thread can commit between resolving `config_dir` and
    // `watch_agent`, and the bind's own `recheck_all_watched_agents` then finds nothing
    // to correct, with no later bind guaranteed to retrigger it. `recheck_config_dir`
    // is a no-op when nothing changed. Here, not in `watch_agent`, because this is the
    // one site that derives `config_dir` from identity binding (baking it into
    // `watch_agent` broke its other callers).
    if let Some(fresh_dir) = run_dir(bound_dir_now()) {
        state.subagent_watcher.recheck_config_dir(&req.agent_id, fresh_dir);
    }

    // A block with a persisted session id is resuming: backfill only THAT session's
    // subagents, so a reopened pane shows what it had without flooding in every other
    // session of this identity. A new session has nothing to backfill; the live watcher
    // picks up subagents as the Task tool spawns them.
    let session_id = block
        .as_ref()
        .map(|b| crate::backend::obj::meta_get_string(&b.meta, crate::backend::blockcontroller::core::META_SESSION_ID, ""))
        .unwrap_or_default();
    if !session_id.is_empty() {
        state.subagent_watcher.scan_session_subagents(&req.agent_id, &req.block_id, &config_dir, &session_id);
    }
}
