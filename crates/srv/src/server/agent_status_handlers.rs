// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `POST /api/v1/agent/status`: `Presence status`. An agent says, in one line,
//! what it is doing now. The line is kept in its pane's block meta with the
//! time (`backend::work_facts::live_phrase`), which is where the Swarm row and
//! `work.goal` read it. A task claim writes the task's title in the same place
//! (`work_queue::handle_work_claim`).

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Json, Response};
use serde::Deserialize;
use serde_json::json;

use crate::backend::storage::store::Store;
use crate::backend::work_facts::live_phrase;

use super::caller::Caller;
use super::work_claims_handlers::claimer;
use super::AppState;

/// `Presence status`'s arguments, plus who is asking (`agent`, `block`: the
/// MCP's own `AGENTMUX_AGENT_ID` and block id; the request's agent token wins).
#[derive(Debug, Default, Deserialize)]
pub struct StatusParams {
    pub line: Option<String>,
    pub state: Option<String>,
    /// With state `waiting`: how long the quiet watch leaves the agent alone, 1 to 240 minutes (30 when absent).
    pub until_minutes: Option<u64>,
    pub agent: Option<String>,
    pub block: Option<String>,
}

/// The status line is written under this lock: a task's end reads the line and clears it only if it is
/// still the ended task's, and a write that lands in between would otherwise be erased with it.
static LINE_WRITES: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn bad_request(msg: impl Into<String>) -> Response {
    (StatusCode::BAD_REQUEST, Json(json!({ "error": msg.into() }))).into_response()
}

/// Write `meta` to the block's own meta, the way a pane title is set, so the
/// change is stored and reaches every window.
pub(super) async fn write_block_meta(state: &AppState, block_id: &str, meta: serde_json::Value) -> Result<(), String> {
    let call = crate::backend::service::WebCallType {
        service: "object".to_string(),
        method: "UpdateObjectMeta".to_string(),
        uicontext: None,
        args: vec![json!(format!("block:{block_id}")), meta],
    };
    match super::service::run_service_call(state, &call).await.error {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

/// `POST /api/v1/agent/status`.
pub(crate) async fn handle_agent_status(
    State(state): State<AppState>,
    caller: Option<axum::Extension<Caller>>,
    Json(p): Json<StatusParams>,
) -> Response {
    let (line, cut) = match live_phrase::clean_line(p.line.as_deref().unwrap_or("")) {
        Ok(v) => v,
        Err(e) => return bad_request(e),
    };
    let status = match live_phrase::clean_state(p.state.as_deref()) {
        Ok(v) => v,
        Err(e) => return bad_request(e),
    };
    let waiting_minutes = match p.until_minutes {
        None => None,
        Some(m) if status != Some("waiting") => {
            return bad_request(format!("until_minutes ({m}) goes with state \"waiting\": say how long you will be quiet, or leave it out"))
        }
        Some(m) if m == 0 || m > live_phrase::WAITING_MAX_MINUTES => {
            return bad_request(format!("until_minutes is 1 to {} minutes; got {m}", live_phrase::WAITING_MAX_MINUTES))
        }
        Some(m) => Some(m),
    };
    let Some((agent, _uid, block)) = claimer(&state, caller.as_ref().map(|c| &c.0), p.agent.as_deref(), p.block.as_deref())
    else {
        return bad_request("who is setting the status is unknown: this needs an agent started by AgentMux");
    };
    let Some(block_id) = block else {
        return bad_request("this agent has no pane here, so there is nowhere to keep its status line");
    };
    let _writing = LINE_WRITES.lock().await;
    let now = agentmux_common::time::now_ms();
    let meta = match waiting_minutes {
        Some(minutes) => live_phrase::set_meta_waiting(&line, live_phrase::SRC_AGENT, now, minutes),
        None => live_phrase::set_meta(&line, status, live_phrase::SRC_AGENT, now),
    };
    if let Err(e) = write_block_meta(&state, &block_id, meta).await {
        return (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": format!("status not saved: {e}") }))).into_response();
    }
    Json(json!({
        "ok": true,
        "agent": agent,
        "line": line,
        "state": status,
        "set_at": now,
        "cut_to_fit": cut,
        "quiet_watch_paused_until": (status == Some("waiting")).then(|| now + waiting_minutes.unwrap_or(live_phrase::WAITING_DEFAULT_MINUTES) as i64 * 60_000),
        "note": "Shown in the Fleet pane and in Agents conversations until you set another line or claim a task. Set it again when \
                 your plan changes, when you are blocked or waiting, and when you are done.",
    }))
    .into_response()
}

/// A task claim: the task's title becomes the claimer's line (source `task`),
/// replacing a line from the task before. The agent replaces it with its own
/// words by setting a status. Skipped when the claim names no pane, or a pane that is not the holder's
/// (`holder` is the claimer's name and UID): a claim's `block_id` is the client's word.
pub(super) fn task_claimed(state: &AppState, block_id: &str, holder: (&str, &str), task_id: &str, number: Option<i64>, title: &str) {
    let block_id = block_id.trim();
    let Some(line) = live_phrase::task_line(number.and_then(|n| u64::try_from(n).ok()), title) else { return };
    if block_id.is_empty() {
        return;
    }
    let (agent_id, uid) = holder;
    let is_theirs = state.reactive_handler.list_agents().iter().any(|r| {
        r.block_id == block_id && r.agent_id.eq_ignore_ascii_case(agent_id) && (uid.is_empty() || r.uid.as_deref().map_or(true, |u| u == uid))
    });
    if !is_theirs {
        return;
    }
    let (state, block_id, task_id) = (state.clone(), block_id.to_string(), task_id.to_string());
    tokio::spawn(async move {
        let _writing = LINE_WRITES.lock().await;
        let meta = live_phrase::task_meta(&line, &task_id, agentmux_common::time::now_ms());
        if let Err(e) = write_block_meta(&state, &block_id, meta).await {
            tracing::warn!(block_id = %block_id, error = %e, "task claim: could not set the status line");
        }
    });
}

/// A task done or handed back: the line that task wrote goes, so the row does not go on naming work
/// that ended. A line the agent set itself stays (it said "Done: ..." or something newer), and so does
/// the line of another task (found by `task_id`, which a rename of the task does not change). Only the
/// holder's pane is touched: `uid` is the holder's, so another agent that shares its name keeps its line.
pub(super) fn task_ended(state: &AppState, agent_id: &str, uid: &str, task_id: &str) {
    let (state, agent_id, uid, task_id) = (state.clone(), agent_id.trim().to_string(), uid.trim().to_string(), task_id.to_string());
    if agent_id.is_empty() {
        return;
    }
    let ended_at = agentmux_common::time::now_ms().max(0) as u64;
    tokio::spawn(async move {
        let blocks: Vec<String> = state
            .reactive_handler
            .list_agents()
            .into_iter()
            .filter(|r| r.agent_id.eq_ignore_ascii_case(&agent_id))
            .filter(|r| uid.is_empty() || r.uid.as_deref().map_or(true, |u| u == uid))
            .map(|r| r.block_id)
            .collect();
        for block_id in blocks {
            let _writing = LINE_WRITES.lock().await;
            let mstore = state.mstore.clone();
            let (id, ended) = (block_id.clone(), task_id.clone());
            let from_task =
                tokio::task::spawn_blocking(move || claim_wrote_line(&mstore, &id, std::slice::from_ref(&ended), ended_at))
                    .await
                    .unwrap_or(false);
            if from_task {
                if let Err(e) = write_block_meta(&state, &block_id, live_phrase::clear_meta()).await {
                    tracing::warn!(block_id = %block_id, error = %e, "task end: could not clear the status line");
                }
            }
        }
    });
}

/// Whether the pane's line was written by the claim of one of `task_ids`, no later than `ended_at`. Store read.
fn claim_wrote_line(mstore: &Store, block_id: &str, task_ids: &[String], ended_at: u64) -> bool {
    mstore
        .get::<crate::backend::obj::Block>(block_id)
        .ok()
        .flatten()
        .and_then(|b| live_phrase::declared_of(&b.meta))
        .is_some_and(|d| d.src == live_phrase::SRC_TASK && d.at_ms <= ended_at && d.task.as_ref().is_some_and(|t| task_ids.contains(t)))
}

/// A stop or quit gave up these claims of the agent in `block_id`'s pane: the line a claim wrote there goes, as at a
/// task's end. By pane, not by agent: the stop may have taken the registration down.
///
/// Written to the store and sent to the windows here, not through the object service as [`write_block_meta`] does:
/// that service closes windows, which tears agents down, which comes here.
pub(crate) async fn claims_given_up(state: &AppState, block_id: &str, task_ids: &[String]) {
    if task_ids.is_empty() {
        return;
    }
    let _writing = LINE_WRITES.lock().await;
    let now = agentmux_common::time::now_ms().max(0) as u64;
    let (state, id, ids) = (state.clone(), block_id.to_string(), task_ids.to_vec());
    let written = tokio::task::spawn_blocking(move || {
        if !claim_wrote_line(&state.mstore, &id, &ids, now) {
            return;
        }
        let meta: crate::backend::obj::MetaMapType = serde_json::from_value(live_phrase::clear_meta()).unwrap_or_default();
        match crate::server::service::update_object_meta(&state.mstore, &format!("block:{id}"), &meta) {
            Ok(_) => crate::backend::blockcontroller::core::broadcast_block_update(&state.mstore, &state.event_bus, &id),
            Err(e) => tracing::warn!(block_id = %id, error = %e, "claims given up: could not clear the status line"),
        }
    })
    .await;
    if let Err(e) = written {
        tracing::warn!(block_id, error = %e, "claims given up: the status line was not looked at");
    }
}
