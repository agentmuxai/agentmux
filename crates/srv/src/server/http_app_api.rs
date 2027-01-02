// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! HTTP adapters over app_api: memory, global memory, fleet stop and stop forwarding.
//! Split out of server/mod.rs unchanged (SPEC_LARGE_FILE_MODULE_ANALYSIS_2026_09_30.md §4.1).

use super::*;

// ---------------------------------------------------------------------------
// MuxAPI REST handlers (identity / preset / memory).
//
// `agent_id` is the agent slug, supplied by agentmux-mcp from its trusted
// AGENTMUX_AGENT_ID env. Each handler answers a 4xx for caller/validation errors
// and a 5xx otherwise, by the error's kind (`api_error::ApiError`), then delegates
// to the shared `app_api::*_impl`.
// ---------------------------------------------------------------------------

/// A MuxAPI result as its HTTP answer: the value, or the error under the status of its kind
/// (`api_error::ApiError`). An error that is still a plain `String` gets its kind from its text.
pub(super) fn app_api_response<T: serde::Serialize>(result: Result<T, impl Into<ApiError>>) -> axum::response::Response {
    match result {
        Ok(v) => (StatusCode::OK, Json(v)).into_response(),
        Err(e) => e.into().into_response(),
    }
}

#[derive(serde::Deserialize)]
pub(super) struct AgentMemoryListQuery {
    pub(super) agent_id: String,
    /// Case-insensitive substring of a file's filename.
    pub(super) query: Option<String>,
    /// Only files modified after this unix time in milliseconds (the unit `modified_at` uses).
    pub(super) changed_since: Option<i64>,
}

/// `GET /api/v1/agent/memory/list?agent_id=<slug>` — list the agent's own
/// native-memory markdown files (metadata only, no content), narrowed by
/// `query`/`changed_since` when given. Backs the `MemoryList` MCP tool.
pub(super) async fn handle_agent_memory_list(
    State(state): State<AppState>,
    caller: Option<Extension<caller::Caller>>,
    Query(q): Query<AgentMemoryListQuery>,
) -> impl IntoResponse {
    if let Err(e) = actor::require_token(&state, caller.as_deref(), actor::ActorSite::MemoryList, &q.agent_id) {
        return app_api_response::<()>(Err(e));
    }
    let filter = app_api::MemoryListFilter { query: q.query.as_deref().filter(|s| !s.is_empty()), changed_since: q.changed_since };
    app_api_response(app_api::memory_list_filtered_impl(
        &state,
        app_api::SelfOwner::of(caller.as_deref(), &q.agent_id, "m4c.memory_owner_by_name"),
        &filter,
    ))
}

#[derive(serde::Deserialize)]
pub(super) struct AgentMemoryScoreQuery {
    pub(super) agent_id: String,
}

/// `GET /api/v1/agent/memory/score?agent_id=<slug>` — the caller's own memory score. The token proves the caller.
pub(super) async fn handle_agent_memory_score(
    State(state): State<AppState>,
    caller: Option<Extension<caller::Caller>>,
    Query(q): Query<AgentMemoryScoreQuery>,
) -> impl IntoResponse {
    if let Err(e) = actor::require_token(&state, caller.as_deref(), actor::ActorSite::MemoryScore, &q.agent_id) {
        return app_api_response::<()>(Err(e));
    }
    app_api_response(app_api::memory_score_impl(&state, app_api::SelfOwner::of(caller.as_deref(), &q.agent_id, "m4c.memory_owner_by_name")))
}

#[derive(serde::Deserialize)]
pub(super) struct AgentMemoryReadQuery {
    pub(super) agent_id: String,
    pub(super) filename: String,
}

/// `GET /api/v1/agent/memory/read?agent_id=<slug>&filename=<f>` — read one of
/// the agent's own memory files. Backs the `MemoryRead` MCP tool.
pub(super) async fn handle_agent_memory_read(
    State(state): State<AppState>,
    caller: Option<Extension<caller::Caller>>,
    Query(q): Query<AgentMemoryReadQuery>,
) -> impl IntoResponse {
    if let Err(e) = actor::require_token(&state, caller.as_deref(), actor::ActorSite::MemoryRead, &q.agent_id) {
        return app_api_response::<()>(Err(e));
    }
    app_api_response(app_api::memory_read_impl(&state, app_api::SelfOwner::of(caller.as_deref(), &q.agent_id, "m4c.memory_owner_by_name"), &q.filename))
}

#[derive(serde::Deserialize)]
pub(super) struct AgentMemoryWriteRequest {
    pub(super) agent_id: String,
    pub(super) filename: String,
    pub(super) content: String,
    /// Same wire shape as the WebSocket RPC's provenance, including a missing
    /// `detail` defaulting to `{}` rather than `null`.
    #[serde(default)]
    pub(super) provenance: Option<crate::backend::rpc_types::NativeMemoryWriteProvenance>,
}

/// `POST /api/v1/agent/memory/write` — create/overwrite one of the agent's own
/// memory files (atomic tmp→rename). Backs the `MemoryWrite` MCP tool — the
/// primary write path an agent actually uses, so `provenance` (optional,
/// see docs/specs/SPEC_MEMORY_VERSION_CONTROL_AND_ARMORY_AUDIT_2026_08_19.md
/// §4.1) threads through to the version history here, not just on the
/// WebSocket RPC's `agent:memory:write_file`.
pub(super) async fn handle_agent_memory_write(
    State(state): State<AppState>,
    caller: Option<Extension<caller::Caller>>,
    Json(req): Json<AgentMemoryWriteRequest>,
) -> impl IntoResponse {
    if let Err(e) = actor::require_token(&state, caller.as_deref(), actor::ActorSite::MemoryWrite, &req.agent_id) {
        return app_api_response::<()>(Err(e));
    }
    let detail_str;
    let provenance = if let Some(p) = req.provenance.as_ref() {
        detail_str = p.detail.to_string();
        Some(app_api::MemoryWriteProvenance { source: &p.source, detail: &detail_str })
    } else {
        None
    };
    match app_api::memory_write_impl(&state, app_api::SelfOwner::of(caller.as_deref(), &req.agent_id, "m4c.memory_owner_by_name"), &req.filename, &req.content, provenance) {
        Ok(()) => (StatusCode::OK, Json(json!({ "ok": true }))).into_response(),
        Err(e) => e.into_response(),
    }
}

/// `POST /api/v1/fleet/bulk-stop` — `Stop agents`: close each named agent's tab
/// (docs/specs/SPEC_STOP_AN_AGENT_ONE_WAY_AND_SHUTDOWN_TOAST_2026_10_23.md).
/// Backs the `Stop` tool's `agents` action. Infallible per target (never a
/// single bool): `{ succeeded, failed }`.
///
/// Every running agent waits for its user's override (§6.5 of
/// SPEC_AGENT_SELF_QUIT_2026_09_24.md): 202 with a request per target, or 200
/// when nothing had to wait (everything refused or already gone). The request
/// must carry the asking agent's token, which names that agent on the banner
/// and in the audit log; the optional signed `auth` only identifies the
/// caller's own block, so that it is refused.
pub(super) async fn handle_fleet_bulk_stop(
    State(state): State<AppState>,
    caller: Option<axum::Extension<crate::server::caller::Caller>>,
    Json(body): Json<serde_json::Value>,
) -> impl IntoResponse {
    let req: crate::backend::rpc_types::CommandFleetBulkStopData = match serde_json::from_value(body.clone()) {
        Ok(r) => r,
        Err(e) => return (StatusCode::UNPROCESSABLE_ENTITY, Json(json!({ "error": e.to_string() }))).into_response(),
    };
    // An agent stops agents, and is named as the one who did: the window stops them over its own socket.
    let Some(uid) = caller.as_deref().and_then(crate::server::caller::Caller::uid).map(str::to_string) else {
        let error = "FORBIDDEN: Stop agents is an agent's tool, so the request must carry that agent's token (AGENTMUX_AGENT_TOKEN)";
        return (StatusCode::FORBIDDEN, Json(json!({ "error": error }))).into_response();
    };
    let by = {
        let mstore = state.mstore.clone();
        let uid = uid.clone();
        tokio::task::spawn_blocking(move || mstore.agent_names_by_id(&uid).ok().flatten().map(|row| row.slug)).await.ok().flatten()
    };
    let Some(by) = by.filter(|slug| !slug.is_empty()) else {
        return (StatusCode::FORBIDDEN, Json(json!({ "error": "FORBIDDEN: the token's agent is unknown" }))).into_response();
    };
    let caller_block = body
        .get("auth")
        .and_then(|a| serde_json::from_value::<agentmux_common::api_types::UiAutomationAuth>(a.clone()).ok())
        .and_then(|a| ui_handlers::verified_block_id(&state, caller.as_deref(), &a).ok());
    // `signal` and `staged` no longer mean anything: a close ends the agent
    // gracefully and force-kills at its own deadline.
    let mut notes: Vec<String> = Vec::new();
    if req.signal.is_some() || req.staged.is_some() {
        notes.push("signal and staged no longer apply: Stop agents closes the agent's tab".to_string());
    }
    let (result, pending, left_open) =
        app_api::fleet::fleet_close_agents_as(&state, &by, &app_api::stop_rule::Asker::new([uid, by.clone()], caller_block.as_deref()), req.targets).await;
    // An older AgentMux on this machine that predates the override only stopped
    // these at once. Said here for those; the MCP layer says it for a target
    // whose window an older instance opened (`effect: stop`).
    if !left_open.is_empty() {
        notes.push(format!(
            "{} run on an older AgentMux on this machine: stopped, but the pane was left open; the user has to close it",
            left_open.join(", ")
        ));
    }
    let mut out = json!({ "succeeded": result.succeeded, "failed": result.failed });
    if !notes.is_empty() {
        out["note"] = json!(notes.join("; "));
    }
    if pending.is_empty() {
        return (StatusCode::OK, Json(out)).into_response();
    }
    out["status"] = json!("pending_user_override");
    out["deadline_ms"] = json!(pending.iter().map(|p| p.deadline_ms).max());
    out["wait_at_least_ms"] = json!(crate::sagas::pending_shutdown::wait_at_least_ms(pending.iter().map(|p| p.deadline_ms).max().unwrap_or(0)));
    out["pending"] = json!(pending
        .iter()
        .map(|p| json!({ "block_id": p.block_id, "request_id": p.request_id, "effect": p.effect, "deadline_ms": p.deadline_ms }))
        .collect::<Vec<_>>());
    (StatusCode::ACCEPTED, Json(out)).into_response()
}

#[derive(serde::Deserialize)]
pub(super) struct AgentStopForwardRequest {
    pub(super) block_id: String,
    pub(super) signal: Option<String>,
    /// The asker's name, when the forwarding instance sends one; shown on the banner as a claim.
    #[serde(default)]
    pub(super) by: String,
}

#[derive(serde::Deserialize)]
pub(super) struct AgentBroadcastForwardRequest {
    pub(super) block_id: String,
    pub(super) body: String,
    pub(super) msg_id: String,
    pub(super) recipients: usize,
}

/// A forwarded broadcast as a confirmation names it: the body by its SHA-256, never the words.
#[derive(serde::Deserialize)]
pub(super) struct AgentBroadcastConfirmRequest {
    pub(super) block_id: String,
    pub(super) body_sha256: String,
    pub(super) msg_id: String,
    pub(super) recipients: usize,
}

/// `POST /agentmux/agent/broadcast`: another channel on this machine asks this
/// one to deliver a Swarm broadcast to one of its agent panes (same trust model
/// as the stop forward above: loopback, this instance's own auth key). The
/// header is built here; the caller supplies only the body.
pub(super) async fn handle_agent_broadcast_forward(
    State(state): State<AppState>,
    caller: Option<axum::Extension<super::caller::Caller>>,
    Json(req): Json<AgentBroadcastForwardRequest>,
) -> impl IntoResponse {
    // The forwarding instance is a server, not an agent: a request that carries an agent's token is that agent asking.
    if caller.as_deref().and_then(super::caller::Caller::uid).is_some() {
        return (StatusCode::FORBIDDEN, Json(serde_json::json!({ "success": false, "error": "FORBIDDEN: a Fleet broadcast arrives as the operator's own words and comes from the AgentMux window; an agent broadcasts as itself with the Message tool" }))).into_response();
    }
    match app_api::fleet::deliver_forwarded_broadcast(&state, &req.block_id, &req.body, &req.msg_id, req.recipients).await {
        Ok(()) => (StatusCode::OK, Json(serde_json::json!({ "success": true }))).into_response(),
        Err(e) => (StatusCode::OK, Json(serde_json::json!({ "success": false, "error": e }))).into_response(),
    }
}

/// `POST /agentmux/agent/broadcast/confirm`: another instance on this machine asks whether this
/// one sent that forward from the operator's window. Answers yes once, and only for a forward this
/// instance sent; a request that carries an agent's token is refused.
pub(super) async fn handle_agent_broadcast_confirm(
    caller: Option<axum::Extension<super::caller::Caller>>,
    Json(req): Json<AgentBroadcastConfirmRequest>,
) -> impl IntoResponse {
    if caller.as_deref().and_then(super::caller::Caller::uid).is_some() {
        return (StatusCode::FORBIDDEN, Json(serde_json::json!({ "confirmed": false, "error": "FORBIDDEN: only an AgentMux instance confirms a forwarded broadcast" }))).into_response();
    }
    let confirmed = app_api::fleet::confirm_forward(&req.msg_id, &req.block_id, &req.body_sha256, req.recipients);
    (StatusCode::OK, Json(serde_json::json!({ "confirmed": confirmed }))).into_response()
}

#[derive(serde::Deserialize)]
pub(super) struct AgentStopPendingForwardRequest {
    pub(super) block_id: String,
    pub(super) signal: Option<String>,
    /// The asking agent, as the forwarding instance verified it. Shown on the
    /// banner; this instance takes it as claimed.
    #[serde(default)]
    pub(super) by: String,
    /// `close`: close its tab, as `Stop agents` does. Absent (an instance that
    /// predates it) or `stop`: stop it and keep its pane.
    #[serde(default)]
    pub(super) mode: String,
}

/// `POST /agentmux/agent/stop-pending` — another instance on this machine
/// forwards an agent's `FleetBulkStop` for a block running HERE: open this
/// instance's own override window (banner, chime, Keep running) rather than
/// stopping at once. The caller polls `/api/v1/agent/shutdown/{request_id}`
/// here. Same trust model and gate as `/agentmux/agent/stop`.
pub(super) async fn handle_agent_stop_pending_forward(
    State(state): State<AppState>,
    caller: Option<axum::Extension<super::caller::Caller>>,
    Json(req): Json<AgentStopPendingForwardRequest>,
) -> impl IntoResponse {
    let close = req.mode == "close";
    let by = forwarded_asker(&state, caller.as_deref(), &req.by).await;
    let by = by.as_str();
    if close {
        // A close needs the block and an agent in it, not a running controller:
        // a stopped agent's pane is closed too.
        let here = state.srv_state.lock().await.blocks.contains_key(&req.block_id);
        if !here {
            let error = format!("block not found: {}", req.block_id);
            return (StatusCode::OK, Json(json!({ "success": false, "error": error }))).into_response();
        }
        if !crate::sagas::orphan_reaper::is_agent_block(&state, &req.block_id) {
            let error = "not an agent pane: close it with Stop with action \"pane\"".to_string();
            return (StatusCode::OK, Json(json!({ "success": false, "error": error }))).into_response();
        }
    } else if crate::backend::blockcontroller::get_controller(&req.block_id).is_none() {
        let error = format!("NOT_RUNNING: no controller for block {}", req.block_id);
        return (StatusCode::OK, Json(json!({ "success": false, "error": error }))).into_response();
    }
    open_forwarded_window(&state, &req.block_id, req.signal, close, by)
}

/// Who a request from another instance says is asking: the token's agent when it carries one, else the name the
/// forwarding instance sent, shown as a claim.
async fn forwarded_asker(state: &AppState, caller: Option<&super::caller::Caller>, claimed_by: &str) -> String {
    let token_agent = match caller.and_then(super::caller::Caller::uid).map(str::to_string) {
        Some(uid) => {
            let mstore = state.mstore.clone();
            tokio::task::spawn_blocking(move || mstore.agent_names_by_id(&uid).ok().flatten().map(|row| row.slug))
                .await
                .ok()
                .flatten()
                .filter(|slug| !slug.is_empty())
        }
        None => None,
    };
    match (token_agent, claimed_by.trim().is_empty()) {
        (Some(slug), _) => slug,
        (None, true) => "an agent on another AgentMux".to_string(),
        (None, false) => format!("{} (as claimed by another AgentMux)", claimed_by.trim()),
    }
}

/// Opens this instance's own override window for a stop or close another instance asked for, and answers with it.
fn open_forwarded_window(state: &AppState, block_id: &str, signal: Option<String>, close: bool, by: &str) -> axum::response::Response {
    let action = if close {
        crate::sagas::pending_shutdown::Action::CloseTab { detail: format!("asked by {by} (Stop agents, from another AgentMux)") }
    } else {
        crate::sagas::pending_shutdown::Action::Stop { signal, stop_background: None }
    };
    let v = crate::sagas::pending_shutdown::request(state, block_id, by, "FleetBulkStop", "", action);
    state.reactive_handler.log_fleet_action_audit(
        Some(by),
        &v.target,
        block_id,
        "fleet.bulk-stop",
        true,
        None,
        &v.request_id,
        Some(&format!("{} (forwarded from another channel)", crate::sagas::pending_shutdown::audit_note(state, &v, by, "FleetBulkStop"))),
    );
    let mut pending = serde_json::to_value(&v).unwrap_or_default();
    pending["joined"] = json!(v.joined);
    (StatusCode::OK, Json(json!({ "success": true, "pending": pending }))).into_response()
}

/// `POST /agentmux/agent/stop` — the cross-channel bulk-stop forward
/// target. See `fleet_bulk_stop_impl`'s doc comment for the caller side. The
/// request names its asker itself and cannot be checked, so it goes through this
/// instance's own override window (banner, chime, Keep running) like
/// `/agentmux/agent/stop-pending`: the stop happens after 10 s unless the user
/// keeps the agent running.
pub(super) async fn handle_agent_stop_forward(
    State(state): State<AppState>,
    caller: Option<axum::Extension<super::caller::Caller>>,
    Json(req): Json<AgentStopForwardRequest>,
) -> impl IntoResponse {
    // The forwarding instance is a server acting for its window: an agent that stops another goes through the override window.
    if caller.as_deref().and_then(super::caller::Caller::uid).is_some() {
        let error = "FORBIDDEN: an agent stops agents with the Stop tool, which asks the user first";
        return (StatusCode::FORBIDDEN, Json(serde_json::json!({ "success": false, "error": error }))).into_response();
    }
    if crate::backend::blockcontroller::get_controller(&req.block_id).is_none() {
        let error = format!("NOT_RUNNING: no controller for block {}", req.block_id);
        return (StatusCode::OK, Json(json!({ "success": false, "error": error }))).into_response();
    }
    let by = forwarded_asker(&state, None, &req.by).await;
    open_forwarded_window(&state, &req.block_id, req.signal, false, &by)
}

#[derive(serde::Deserialize)]
pub(super) struct AgentMemoryHistoryQuery {
    pub(super) agent_id: String,
    pub(super) filename: String,
}

/// `GET /api/v1/agent/memory/history?agent_id=<slug>&filename=<f>` — list
/// every recorded version of one memory file, newest first. Backs the
/// `MemoryHistory` MCP tool.
pub(super) async fn handle_agent_memory_history(
    State(state): State<AppState>,
    caller: Option<Extension<caller::Caller>>,
    Query(q): Query<AgentMemoryHistoryQuery>,
) -> impl IntoResponse {
    if let Err(e) = actor::require_token(&state, caller.as_deref(), actor::ActorSite::MemoryHistory, &q.agent_id) {
        return app_api_response::<()>(Err(e));
    }
    app_api_response(app_api::memory_history_impl(&state, app_api::SelfOwner::of(caller.as_deref(), &q.agent_id, "m4c.memory_owner_by_name"), &q.filename))
}

#[derive(serde::Deserialize)]
pub(super) struct AgentMemoryHistorySearchQuery {
    pub(super) agent_id: String,
    pub(super) query: String,
    pub(super) kind: Option<String>,
    pub(super) topic: Option<String>,
    pub(super) limit: Option<usize>,
}

/// The most entries one history-layer search returns; `total` still counts every match.
const HISTORY_SEARCH_LIMIT: usize = 50;
const HISTORY_SEARCH_LIMIT_CAP: usize = 200;

/// `GET /api/v1/agent/memory/history/search?agent_id=<slug>&query=<text>` — search the caller's own
/// history layer (SPEC_DREAMS_V2 §5.7). The token proves the caller; `agent_id` is only the actor
/// name the counters see, so an agent cannot name another agent's layer by writing its id.
pub(super) async fn handle_agent_memory_history_search(
    State(state): State<AppState>,
    caller: Option<Extension<caller::Caller>>,
    Query(q): Query<AgentMemoryHistorySearchQuery>,
) -> impl IntoResponse {
    if let Err(e) = actor::require_token(
        &state,
        caller.as_deref(),
        actor::ActorSite::MemoryHistorySearch,
        &q.agent_id,
    ) {
        return app_api_response::<()>(Err(e));
    }
    let limit = q.limit.unwrap_or(HISTORY_SEARCH_LIMIT).clamp(1, HISTORY_SEARCH_LIMIT_CAP);
    app_api_response(app_api::memory_history_search_impl(
        &state,
        app_api::SelfOwner::of(caller.as_deref(), &q.agent_id, "m4c.memory_owner_by_name"),
        &q.query,
        q.kind.as_deref().filter(|s| !s.is_empty()),
        q.topic.as_deref().filter(|s| !s.is_empty()),
        limit,
    ))
}

#[derive(serde::Deserialize)]
pub(super) struct AgentMemoryDreamAllRequest {
    pub(super) agent_id: String,
}

/// `POST /api/v1/agent/memory/dream-all` — an agent starts "All agents" (`Memory` `dream_all`): a Dreams pass for every
/// agent with something new, recorded as asked by this agent. The same limits hold as when the person starts it.
pub(super) async fn handle_agent_memory_dream_all(
    State(state): State<AppState>,
    caller: Option<Extension<caller::Caller>>,
    Json(req): Json<AgentMemoryDreamAllRequest>,
) -> impl IntoResponse {
    // The name on the record is the one the token proves, never the body's word.
    let asked_by = match actor::require_token_actor(&state, caller.as_deref(), actor::ActorSite::MemoryDreamAll, &req.agent_id).await {
        Ok((slug, _)) => slug,
        Err(e) => return app_api_response::<()>(Err(e)).into_response(),
    };
    let state = state.clone();
    let done = tokio::task::spawn_blocking(move || {
        let now = agentmux_common::time::now_ms();
        let plan = app_api::dream_all::plan(&state, now)?;
        let queued = app_api::dream_all::queue_all(&state, &asked_by, now)?;
        // With Dreams off the passes wait: the agent must not report them as under way.
        Ok::<_, String>(json!({ "queued": queued, "left_out": plan.left_out, "dreams_on": plan.dreams_on }))
    })
    .await;
    match done {
        Ok(Ok(answer)) => (StatusCode::OK, Json(answer)).into_response(),
        Ok(Err(e)) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e }))).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e.to_string() }))).into_response(),
    }
}

#[derive(serde::Deserialize)]
pub(super) struct AgentMemoryDiffQuery {
    pub(super) agent_id: String,
    pub(super) from_version_id: String,
    pub(super) to_version_id: String,
}

/// `GET /api/v1/agent/memory/diff?agent_id=<slug>&from_version_id=&to_version_id=`
/// — a line-based diff between two recorded versions, both of which must
/// belong to `agent_id` (reagent P1 — see `memory_diff_impl`'s own doc for
/// why). Backs the `MemoryDiff` MCP tool.
pub(super) async fn handle_agent_memory_diff(
    State(state): State<AppState>,
    caller: Option<Extension<caller::Caller>>,
    Query(q): Query<AgentMemoryDiffQuery>,
) -> impl IntoResponse {
    if let Err(e) = actor::require_token(&state, caller.as_deref(), actor::ActorSite::MemoryDiff, &q.agent_id) {
        return app_api_response::<()>(Err(e));
    }
    app_api_response(app_api::memory_diff_impl(&state, app_api::SelfOwner::of(caller.as_deref(), &q.agent_id, "m4c.memory_owner_by_name"), &q.from_version_id, &q.to_version_id))
}

#[derive(serde::Deserialize)]
pub(super) struct AgentMemoryRevertRequest {
    pub(super) agent_id: String,
    pub(super) filename: String,
    pub(super) target_version_id: String,
}

/// `POST /api/v1/agent/memory/revert` — restore a memory file's live
/// content to a prior version, recorded as a NEW version (`source:
/// "revert"`) — never rewrites or deletes history. Backs the
/// `MemoryRevert` MCP tool.
pub(super) async fn handle_agent_memory_revert(
    State(state): State<AppState>,
    caller: Option<Extension<caller::Caller>>,
    Json(req): Json<AgentMemoryRevertRequest>,
) -> impl IntoResponse {
    if let Err(e) = actor::require_token(&state, caller.as_deref(), actor::ActorSite::MemoryRevert, &req.agent_id) {
        return app_api_response::<()>(Err(e));
    }
    app_api_response(app_api::memory_revert_impl(&state, app_api::SelfOwner::of(caller.as_deref(), &req.agent_id, "m4c.memory_owner_by_name"), &req.filename, &req.target_version_id))
}

#[derive(serde::Deserialize)]
pub(super) struct AgentGlobalMemoryWriteProvenanceReq {
    /// A short label for where the write came from; `agent_inferred` when the object does not say.
    #[serde(default = "default_agent_globalmemory_write_source")]
    pub(super) source: String,
    // Same "default() on a bare Value yields Null, not {}" trap as
    // NativeMemoryWriteProvenance in rpc_types — see `detail` there.
    #[serde(default = "default_agent_globalmemory_write_detail")]
    pub(super) detail: serde_json::Value,
    /// Any other key the caller put in the object (the tool's description names none): kept with `detail`.
    #[serde(flatten)]
    pub(super) extra: serde_json::Map<String, serde_json::Value>,
}

impl AgentGlobalMemoryWriteProvenanceReq {
    /// What is recorded as the version's detail: `detail`, with any other key of the object beside it.
    pub(super) fn detail_json(&self) -> String {
        if self.extra.is_empty() {
            return self.detail.to_string();
        }
        let mut merged = match &self.detail {
            serde_json::Value::Object(map) => map.clone(),
            serde_json::Value::Null => serde_json::Map::new(),
            other => serde_json::Map::from_iter([("detail".to_string(), other.clone())]),
        };
        for (key, value) in &self.extra {
            merged.entry(key.clone()).or_insert_with(|| value.clone());
        }
        serde_json::Value::Object(merged).to_string()
    }
}

pub(super) fn default_agent_globalmemory_write_source() -> String {
    "agent_inferred".to_string()
}

#[cfg(test)]
mod global_memory_provenance_tests {
    use super::*;

    fn parse(value: serde_json::Value) -> AgentGlobalMemoryWriteProvenanceReq {
        serde_json::from_value(value).expect("any object is accepted")
    }

    #[test]
    fn an_object_without_source_is_taken_as_agent_inferred_and_its_keys_are_kept() {
        let p = parse(serde_json::json!({ "reason": "slimming", "task": 47935 }));
        assert_eq!(p.source, "agent_inferred");
        let detail: serde_json::Value = serde_json::from_str(&p.detail_json()).unwrap();
        assert_eq!(detail, serde_json::json!({ "reason": "slimming", "task": 47935 }));
    }

    #[test]
    fn source_and_detail_are_read_as_before_and_an_empty_object_is_fine() {
        let p = parse(serde_json::json!({ "source": "human", "detail": { "why": "x" } }));
        assert_eq!((p.source.as_str(), p.detail_json().as_str()), ("human", r#"{"why":"x"}"#));
        let empty = parse(serde_json::json!({}));
        assert_eq!((empty.source.as_str(), empty.detail_json().as_str()), ("agent_inferred", "{}"));
        // a detail that is not an object keeps its place beside the other keys; detail wins a clash
        let mixed = parse(serde_json::json!({ "detail": "text", "note": 1 }));
        let merged: serde_json::Value = serde_json::from_str(&mixed.detail_json()).unwrap();
        assert_eq!(merged, serde_json::json!({ "detail": "text", "note": 1 }));
    }
}

pub(super) fn default_agent_globalmemory_write_detail() -> serde_json::Value {
    serde_json::json!({})
}

#[derive(serde::Deserialize)]
pub(super) struct AgentGlobalMemoryWriteRequest {
    pub(super) agent_id: String,
    #[serde(default)]
    pub(super) id: Option<String>,
    pub(super) name: String,
    pub(super) content: String,
    #[serde(default)]
    pub(super) provenance: Option<AgentGlobalMemoryWriteProvenanceReq>,
    /// `fleet` or `machine`: where the entry goes. Absent leaves it as it is (a new entry follows the fleet).
    #[serde(default)]
    pub(super) reach: Option<String>,
}

/// `POST /api/v1/agent/globalmemory/write` — create a new ordinary Global
/// Memory entry, or update an existing one by `id`. Never reaches a
/// system-tier row either way — see `global_memory_write_impl`'s own doc
/// comment for the full invariant. Backs the `GlobalMemoryWrite` MCP tool.
pub(super) async fn handle_agent_globalmemory_write(
    State(state): State<AppState>,
    caller: Option<Extension<caller::Caller>>,
    Json(req): Json<AgentGlobalMemoryWriteRequest>,
) -> impl IntoResponse {
    // The writer is the agent the request's token proves, never a name in the body; a request with no token is refused.
    let (agent_id, written_by_uid) = match actor::require_token_actor(&state, caller.as_deref(), actor::ActorSite::GlobalMemoryWrite, &req.agent_id).await {
        Ok(who) => who,
        Err(e) => return app_api_response::<()>(Err(e)),
    };
    let detail_str;
    let provenance = if let Some(p) = req.provenance.as_ref() {
        detail_str = p.detail_json();
        Some(app_api::GlobalMemoryWriteProvenance { source: &p.source, detail: &detail_str })
    } else {
        None
    };
    app_api_response(app_api::global_memory_write_with_reach_impl(
        &state,
        &agent_id,
        &written_by_uid,
        req.id.as_deref(),
        &req.name,
        &req.content,
        provenance,
        req.reach.as_deref(),
    ))
}

#[derive(serde::Deserialize)]
pub(super) struct AgentGlobalMemoryReachRequest {
    pub(super) id: String,
    pub(super) reach: String,
    /// The name the caller gives for itself; the token decides who is recorded.
    #[serde(default)]
    pub(super) agent_id: String,
}

/// `POST /api/v1/agent/globalmemory/reach` — set where an existing Global Memory entry goes:
/// `fleet` (every proven machine) or `machine` (this one only). Backs the `reach` action of the
/// Memory tool.
pub(super) async fn handle_agent_globalmemory_reach(
    State(state): State<AppState>,
    caller: Option<Extension<caller::Caller>>,
    Json(req): Json<AgentGlobalMemoryReachRequest>,
) -> impl IntoResponse {
    let (agent_id, _) = match actor::require_token_actor(&state, caller.as_deref(), actor::ActorSite::GlobalMemoryWrite, &req.agent_id).await {
        Ok(who) => who,
        Err(e) => return app_api_response::<()>(Err(e)),
    };
    app_api_response(app_api::global_memory_reach_impl(&state, &agent_id, &req.id, &req.reach))
}

#[derive(serde::Deserialize)]
pub(super) struct AgentGlobalMemoryListQuery {
    /// Case-insensitive substring of an entry's name or description.
    pub(super) query: Option<String>,
    /// Only entries changed after this unix time in milliseconds (the unit `updated_at` uses).
    pub(super) changed_since: Option<i64>,
    /// Alias of `changed_since` kept for compatibility.
    pub(super) since: Option<i64>,
    /// At most this many non-system entries (system rows are always listed and do not spend the limit).
    pub(super) limit: Option<usize>,
    /// Extra sections to include, comma-separated: `removed`, `sync`.
    pub(super) include: Option<String>,
}

/// `GET /api/v1/agent/globalmemory/list` — every Global Memory entry, system
/// rows first and flagged `system`, summary only (id/name/size_bytes/updated_at/system,
/// no content), narrowed by `query`/`changed_since`/`limit` when given (`limit` caps the
/// non-system entries). `removed` and `sync` are returned only when `include` asks
/// for them. Read, write and remove still refuse a system id. Backs the
/// `GlobalMemoryList` MCP tool. See
/// `docs/specs/SPEC_GLOBAL_MEMORY_LIST_SYSTEM_ROWS_2026_10_02.md`.
pub(super) async fn handle_agent_globalmemory_list(State(state): State<AppState>, Query(q): Query<AgentGlobalMemoryListQuery>) -> impl IntoResponse {
    let include = q.include.as_deref().unwrap_or("");
    let filter = app_api::GlobalListFilter {
        query: q.query.as_deref().filter(|s| !s.is_empty()),
        since: q.changed_since.or(q.since),
        limit: q.limit,
        include_removed: include.split(',').any(|s| s.trim() == "removed"),
        include_sync: include.split(',').any(|s| s.trim() == "sync"),
    };
    app_api_response(app_api::global_memory_list_impl(&state, &filter))
}

#[derive(serde::Deserialize)]
pub(super) struct AgentGlobalMemoryReadQuery {
    pub(super) id: String,
}

/// `GET /api/v1/agent/globalmemory/read?id=<id>` — full content of one
/// ordinary Global Memory entry. Backs the `GlobalMemoryRead` MCP tool.
pub(super) async fn handle_agent_globalmemory_read(
    State(state): State<AppState>,
    Query(q): Query<AgentGlobalMemoryReadQuery>,
) -> impl IntoResponse {
    app_api_response(app_api::global_memory_read_impl(&state, &q.id))
}

#[derive(serde::Deserialize)]
pub(super) struct AgentGlobalMemoryRemoveRequest {
    pub(super) id: String,
    /// The name the caller gives for itself; the token decides who is recorded.
    #[serde(default)]
    pub(super) agent_id: String,
}

/// `POST /api/v1/agent/globalmemory/remove` — demote a Global Memory entry
/// (clears `is_global`; the bundle row itself survives, same as Memory →
/// Global's own "Remove" button), recorded as a `remove` version under the
/// agent the request's token names so the removal can be seen and undone. A
/// request without that token is refused. Backs the `GlobalMemoryRemove` MCP
/// tool.
pub(super) async fn handle_agent_globalmemory_remove(
    State(state): State<AppState>,
    caller: Option<Extension<caller::Caller>>,
    Json(req): Json<AgentGlobalMemoryRemoveRequest>,
) -> impl IntoResponse {
    let (agent_id, written_by_uid) =
        match actor::require_token_actor(&state, caller.as_deref(), actor::ActorSite::GlobalMemoryRemove, &req.agent_id).await {
            Ok(who) => who,
            Err(e) => return app_api_response::<()>(Err(e)),
        };
    app_api_response(app_api::global_memory_remove_impl(&state, &agent_id, &written_by_uid, &req.id))
}

#[derive(serde::Deserialize)]
pub(super) struct AgentGlobalMemoryHistoryQuery {
    pub(super) id: String,
}

/// `GET /api/v1/agent/globalmemory/history?id=<id>` — list every recorded
/// version of one Global Memory entry, newest first. Refuses a system-tier,
/// blank, or non-global id the same way `read`/`remove` already do — see
/// `global_memory_history_impl`'s own doc comment. Backs the
/// `GlobalMemoryHistory` MCP tool.
pub(super) async fn handle_agent_globalmemory_history(
    State(state): State<AppState>,
    Query(q): Query<AgentGlobalMemoryHistoryQuery>,
) -> impl IntoResponse {
    app_api_response(app_api::global_memory_history_impl(&state, &q.id))
}

#[derive(serde::Deserialize)]
pub(super) struct AgentGlobalMemoryDiffQuery {
    pub(super) id: String,
    pub(super) from_version_id: String,
    pub(super) to_version_id: String,
}

/// `GET /api/v1/agent/globalmemory/diff?id=<id>&from_version_id=&to_version_id=`
/// — a line-based diff between two recorded versions, both of which must
/// belong to `id` (same ownership check as `/api/v1/agent/memory/diff`'s
/// `agent_id` scoping — see `global_memory_diff_impl`'s own doc comment for
/// why). Backs the `GlobalMemoryDiff` MCP tool.
pub(super) async fn handle_agent_globalmemory_diff(
    State(state): State<AppState>,
    Query(q): Query<AgentGlobalMemoryDiffQuery>,
) -> impl IntoResponse {
    app_api_response(app_api::global_memory_diff_impl(&state, &q.id, &q.from_version_id, &q.to_version_id))
}

#[derive(serde::Deserialize)]
pub(super) struct AgentGlobalMemoryRevertRequest {
    pub(super) agent_id: String,
    pub(super) id: String,
    pub(super) version_id: String,
}

/// `POST /api/v1/agent/globalmemory/revert` — restore a Global Memory
/// entry's live content to a prior recorded version, recorded as a NEW
/// version (`source: "revert"`) — never rewrites or deletes history, same
/// as `/api/v1/agent/memory/revert`. Never reaches a system-tier row — see
/// `global_memory_revert_impl`'s own doc comment. Backs the
/// `GlobalMemoryRevert` MCP tool.
pub(super) async fn handle_agent_globalmemory_revert(
    State(state): State<AppState>,
    caller: Option<Extension<caller::Caller>>,
    Json(req): Json<AgentGlobalMemoryRevertRequest>,
) -> impl IntoResponse {
    // As for write: the agent the token proves, and no request without one.
    let (agent_id, written_by_uid) = match actor::require_token_actor(&state, caller.as_deref(), actor::ActorSite::GlobalMemoryRevert, &req.agent_id).await {
        Ok(who) => who,
        Err(e) => return app_api_response::<()>(Err(e)),
    };
    app_api_response(app_api::global_memory_revert_impl(
        &state,
        &agent_id,
        &written_by_uid,
        &req.id,
        &req.version_id,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One classification for MuxAPI and naming routes: a missing
    /// resource is a 404 on both, where MuxAPI used to answer 400.
    #[test]
    fn an_error_that_is_a_plain_string_gets_its_status_from_its_text() {
        let status_of = |e: &str| ApiError::from(e.to_string()).status();
        assert_eq!(status_of("FORBIDDEN: not your memory"), StatusCode::FORBIDDEN);
        assert_eq!(status_of("globalmemory.read: not found id=x"), StatusCode::NOT_FOUND);
        assert_eq!(status_of("tab not found: tab-1"), StatusCode::NOT_FOUND);
        for bad in ["provide id or name", "not a regular file", "file too large", "invalid filename"] {
            assert_eq!(status_of(bad), StatusCode::BAD_REQUEST, "{bad}");
        }
        assert_eq!(status_of("database is locked"), StatusCode::INTERNAL_SERVER_ERROR);
    }
}
