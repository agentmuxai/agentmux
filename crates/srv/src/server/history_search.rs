// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `GET /agentmux/reactive/history/search`. Split out of `reactive.rs` so that file stays under
//! the file-size limit. The caller searches its own row. A seat lead, or the holder of the super
//! seat, may name another agent on this machine. The search is read-only and does not start the
//! agent, so a stopped or handed-over agent stays searchable. A search of another agent reads only
//! that agent's own record: a session found only by working directory or account stays out.

use axum::extract::{Extension, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Json, Response};
use serde_json::json;

use super::AppState;

/// Default/cap for how many of an agent's sessions one search may open
/// (SPEC_AGENT_HISTORY_SEARCH_2026_09_17.md). Full-parsing every session of a long-lived agent
/// isn't viable (the session that motivated the spec was 14.7 MB / 6682 records, one of several),
/// so candidates are taken newest-first and the default answers "what did I do recently".
const HISTORY_SEARCH_DEFAULT_MAX_SESSIONS: usize = 20;
const HISTORY_SEARCH_MAX_SESSIONS_CAP: usize = 100;
const HISTORY_SEARCH_DEFAULT_LIMIT: usize = 50;
const HISTORY_SEARCH_LIMIT_CAP: usize = 200;
/// How long a history search may read sessions before it answers with what it has: the client that asks gives up
/// after 10 seconds, and a partial answer with a hint to narrow is worth more than that timeout.
const HISTORY_SEARCH_BUDGET: std::time::Duration = std::time::Duration::from_secs(6);

/// SearchHistory's answer to a request that carries no per-agent token.
const HISTORY_SEARCH_NEEDS_IDENTITY: &str =
    "history.search: this request carries no agent identity \
     (X-Agent-Token), so whose history to search is unknown. Every agent AgentMux spawns carries \
     one; a process started some other way, or an agent from before identity tokens, must be \
     reopened from AgentMux.";

fn default_history_max_sessions() -> usize {
    HISTORY_SEARCH_DEFAULT_MAX_SESSIONS
}
fn default_history_limit() -> usize {
    HISTORY_SEARCH_DEFAULT_LIMIT
}

#[derive(serde::Deserialize)]
pub(super) struct HistorySearchQuery {
    /// Whose history to read, by id or slug. Empty, or the caller's own id or slug: the caller's
    /// row, without resolving the name. A slug is not unique, so resolving the caller's own slug
    /// can miss the row or land on a different one. Another agent on this machine: only when the
    /// caller is that agent's seat lead or holds the super seat. A request with no token is still
    /// refused, and the name is never trusted on its own.
    #[serde(default)]
    agent: String,
    /// The name the caller gives for the actor counters. Not whose history. Older clients sent
    /// that name in `agent`; when this is empty, `agent` is still what the counter sees.
    #[serde(default)]
    actor: String,
    query: String,
    #[serde(default)]
    role: Option<String>,
    #[serde(default)]
    tool: Option<String>,
    #[serde(default)]
    since: Option<i64>,
    #[serde(default)]
    until: Option<i64>,
    #[serde(default = "default_history_max_sessions")]
    max_sessions: usize,
    #[serde(default = "default_history_limit")]
    limit: usize,
    /// Also search sessions found only by working directory or account,
    /// which the agent's own record doesn't name. Ignored when the caller
    /// names another agent: that search reads only the named record.
    #[serde(default)]
    include_inferred: bool,
}

/// `GET /agentmux/reactive/history/search`: search recorded conversations on disk, including
/// sessions that have ended (SPEC_AGENT_HISTORY_SEARCH_2026_09_17.md).
pub(super) async fn handle_reactive_history_search(
    State(state): State<AppState>,
    caller: Option<Extension<super::caller::Caller>>,
    Query(params): Query<HistorySearchQuery>,
) -> Response {
    super::actor::check_actor(
        &state,
        caller.as_deref(),
        super::actor::ActorSite::HistorySearch,
        history_search_claimed(&params),
    );
    if let Some(rejected) = history_search_query_rejected(&params) {
        return rejected;
    }
    // A request without a token can't say who is asking. The name is not a substitute: on
    // 2026-09-24 resolving one answered "no history" for sessions that were on disk.
    let Some(uid) = caller.as_deref().and_then(super::caller::Caller::uid) else {
        crate::backend::agent_resolve::record_uid_fallback("history.search_refused_unattributed");
        return (
            StatusCode::FORBIDDEN,
            Json(json!({"error": HISTORY_SEARCH_NEEDS_IDENTITY})),
        )
            .into_response();
    };
    let row = match history_search_subject(&state, uid, &params.agent, &params.query) {
        Ok(row) => row,
        Err(resp) => return resp,
    };

    let started = std::time::Instant::now();
    // Another agent's search never follows a shared folder, even when the caller asks.
    let record_only = row.id != uid;
    let opts = history_search_options(&params, started, record_only);
    // Parsing sessions is blocking filesystem work: keep it off the async workers.
    let history = state.history_service.clone();
    let store = state.identity_store.clone();
    let result = tokio::task::spawn_blocking(move || {
        let owner = crate::backend::history::HistoryOwner::of_row(&row);
        history.search_for_agent(&store, &owner, &opts)
    })
    .await;

    match result {
        Ok(Ok(outcome)) => (StatusCode::OK, Json(json!(outcome))).into_response(),
        // Retryable, and distinct from a fault: an index still building is not an empty history.
        Ok(Err(crate::backend::history::HistorySearchError::IndexBuilding)) => (
            StatusCode::SERVICE_UNAVAILABLE,
            [(axum::http::header::RETRY_AFTER, "30")],
            Json(json!({"error": crate::backend::history::HISTORY_INDEX_BUILDING})),
        )
            .into_response(),
        Ok(Err(e)) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"error": e.to_string()})),
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"error": format!("history search task failed: {e}")})),
        )
            .into_response(),
    }
}

/// The name the actor counter compares with the token. `actor` is that name. With none, `agent`
/// still counts, which is what a client sent before the two were split.
fn history_search_claimed(params: &HistorySearchQuery) -> Option<&str> {
    let actor = params.actor.trim();
    if !actor.is_empty() {
        return Some(actor);
    }
    let agent = params.agent.trim();
    (!agent.is_empty()).then_some(agent)
}

/// An empty query makes sense only with a `tool` filter ("every call to X"); alone it would match
/// everything and return a truncated firehose that reads as a real answer.
fn history_search_query_rejected(params: &HistorySearchQuery) -> Option<Response> {
    if params.query.trim().is_empty() && params.tool.is_none() {
        return Some(
            (
                StatusCode::BAD_REQUEST,
                Json(json!({"error": "query must be non-empty unless a tool filter is given"})),
            )
                .into_response(),
        );
    }
    if let Some(role) = params.role.as_deref() {
        if role != "user" && role != "assistant" {
            return Some(
                (
                    StatusCode::BAD_REQUEST,
                    Json(json!({"error": "role must be 'user' or 'assistant'"})),
                )
                    .into_response(),
            );
        }
    }
    None
}

fn history_search_options(
    params: &HistorySearchQuery,
    started: std::time::Instant,
    record_only: bool,
) -> crate::backend::history::index::HistorySearchOptions {
    crate::backend::history::index::HistorySearchOptions {
        query: params.query.clone(),
        role: params.role.clone(),
        tool: params.tool.clone(),
        limit: params.limit.clamp(1, HISTORY_SEARCH_LIMIT_CAP),
        since_ms: params.since.map(crate::backend::history::unix_time_to_ms),
        until_ms: params.until.map(crate::backend::history::unix_time_to_ms),
        max_sessions: Some(
            params
                .max_sessions
                .clamp(1, HISTORY_SEARCH_MAX_SESSIONS_CAP),
        ),
        include_inferred: params.include_inferred && !record_only,
        record_only,
        deadline: Some(started + HISTORY_SEARCH_BUDGET),
    }
}

/// Another agent's history is readable by that agent's seat lead or the super seat, and by no one else.
const HISTORY_SEARCH_OTHER_AGENT: &str = "Agents search_history reads another agent's history only for that agent's seat lead or the super seat";

/// The row to search. The caller's own row when `requested` is empty or is the caller's id or
/// slug. Another agent only when [`history_search_allowed`] says so. A refusal happens before any
/// session is read.
fn history_search_subject(
    state: &AppState,
    uid: &str,
    requested: &str,
    query: &str,
) -> Result<crate::backend::storage::AgentDefinition, Response> {
    let caller = match super::app_api::SelfOwner::caller_row(uid, &state.mstore) {
        Ok(row) => row,
        Err(e) => return Err(history_search_row_error(&e.to_string())),
    };
    let name = requested.trim();
    if name.is_empty() || history_search_names_self(&caller, name) {
        return Ok(caller);
    }
    let target_id = match crate::backend::agent_resolve::resolve_agent_named(&state.mstore, name) {
        Ok(id) => id,
        Err(_) => return Err(history_search_unknown(name)),
    };
    if target_id == caller.id {
        return Ok(caller);
    }
    let allowed = history_search_allowed(state, uid, &target_id);
    history_search_audit(&caller.id, &target_id, query, allowed);
    if !allowed {
        return Err((
            StatusCode::FORBIDDEN,
            Json(json!({"error": HISTORY_SEARCH_OTHER_AGENT})),
        )
            .into_response());
    }
    match state.mstore.agent_def_get(&target_id) {
        Ok(Some(row)) => Ok(row),
        Ok(None) => Err(history_search_unknown(name)),
        Err(e) => Err(history_search_row_error(&format!("store: {e}"))),
    }
}

/// Writes a search of another agent's history to the Audit trail, where that agent's owner and the operator read it:
/// who searched, whose history, and the query (cut, on one line). A record, not an approval: a refused search is
/// recorded too.
fn history_search_audit(searcher: &str, target: &str, query: &str, allowed: bool) {
    let one_line = query.split_whitespace().collect::<Vec<_>>().join(" ");
    let shown: String = one_line.chars().take(200).collect();
    let reason = format!("searched for {shown:?}");
    crate::backend::reactive::get_global_handler().log_fleet_action_audit(
        Some(searcher),
        target,
        "",
        "history.search",
        allowed,
        (!allowed).then_some(HISTORY_SEARCH_OTHER_AGENT),
        &uuid::Uuid::new_v4().to_string(),
        Some(&reason),
    );
}

/// The caller's own id or slug. Those are not resolved: a slug has no unique constraint, so
/// resolving one fails closed when two rows share it, or can name a different row.
fn history_search_names_self(
    caller: &crate::backend::storage::AgentDefinition,
    name: &str,
) -> bool {
    name == caller.id || name.eq_ignore_ascii_case(caller.slug.trim())
}

/// A gone row is the caller's problem; a store fault is ours.
fn history_search_row_error(message: &str) -> Response {
    let status = if message.starts_with("store:") {
        StatusCode::INTERNAL_SERVER_ERROR
    } else {
        StatusCode::BAD_REQUEST
    };
    (
        status,
        Json(json!({"error": format!("history.search: {message}")})),
    )
        .into_response()
}

fn history_search_unknown(name: &str) -> Response {
    (
        StatusCode::NOT_FOUND,
        Json(json!({"error": format!("history.search: no agent named {name}")})),
    )
        .into_response()
}

/// The caller leads `target_id` (its effective seat's lead), or holds the super seat.
/// A spawned worker's lead is the seat it is shown with. A qualifier of steward is not enough,
/// and a lead named on another computer is not a caller on this one.
/// This is the check `agent_export`, `agent_handover`, `agent_retire` and `jekt_exchange` already make; the search is
/// written to the Audit trail (`history_search_audit`).
fn history_search_allowed(state: &AppState, caller_uid: &str, target_id: &str) -> bool {
    if history_search_super(state, caller_uid) {
        return true;
    }
    let Some(lead) = crate::backend::agent_seat::effective_seat_by_id(&state.mstore, target_id)
        .and_then(|seat| seat.lead)
        .filter(|lead| !lead.is_empty())
    else {
        return false;
    };
    crate::backend::ack_policy::canon(&state.mstore, &lead)
        == crate::backend::ack_policy::canon(&state.mstore, caller_uid)
}

fn history_search_super(state: &AppState, caller_uid: &str) -> bool {
    let defs = state.mstore.agent_def_list().unwrap_or_default();
    crate::backend::agent_seat::super_holder(&state.mstore, &defs).as_deref() == Some(caller_uid)
}

#[cfg(test)]
#[path = "tests/reactive/history_search_lead_tests.rs"]
mod history_search_lead_tests;
