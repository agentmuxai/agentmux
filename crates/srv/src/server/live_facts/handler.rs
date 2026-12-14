// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `GET /agentmux/discovery` with the live facts' parameters (spec §5): the same answer as ever with no
//! parameter, this host's agents narrowed, paged and given the groups asked for with `fields`, `detail`
//! and the filters, or, with `view=status`, the compact status (`Agents status`). The same answer is what
//! the LAN op `agents.status` gives a peer (`answer`).

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};

use super::query::{apply, degraded_list, degraded_status, status, Params};
use crate::server::AppState;

fn bad_request(message: String) -> Response {
    (StatusCode::BAD_REQUEST, Json(json!({ "error": message }))).into_response()
}

/// Which answer a query asks for: the discovery list (the default) or the compact status.
pub(crate) fn is_status_view(query: &HashMap<String, String>) -> Result<bool, String> {
    match query.get("view").map(|v| v.trim()) {
        None | Some("") | Some("list") => Ok(false),
        Some("status") => Ok(true),
        Some(other) => Err(format!("unknown view {other:?}: use list or status")),
    }
}

/// How long the facts of one answer have before the answer goes out without them. A peer waits three seconds for `agents.status`
/// (`mcp` `agents_hosts::PEER_WAIT`), so this stays well under it: a read that is stuck (a store lock held by a write that waits, a
/// system keyring that is locked) makes an answer of names and states, never a host that looks down.
const FACTS_BUDGET: Duration = Duration::from_millis(1800);

/// How many reads of facts may be running at once. A read that never returns keeps its thread, so a stuck machine polled every few
/// seconds would otherwise use up the blocking pool; past this the answer is the degraded one at once.
const MAX_FACT_READS: usize = 4;

static FACT_READS: AtomicUsize = AtomicUsize::new(0);

/// Counts one running read, and stops counting it when the read ends, however late.
struct ReadSlot(&'static AtomicUsize);

impl Drop for ReadSlot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Run `work` on the blocking pool and wait `budget` for it. `Ok(None)` when it was not done in time, or when `MAX_FACT_READS` are
/// already running: the late work finishes on its own thread and its result is dropped.
async fn within<T: Send + 'static>(budget: Duration, work: impl FnOnce() -> T + Send + 'static) -> Result<Option<T>, String> {
    within_pool(&FACT_READS, MAX_FACT_READS, budget, work).await
}

/// `within`, counting its reads in `reads` and allowing `max` of them at once (a test brings its own counter).
async fn within_pool<T: Send + 'static>(reads: &'static AtomicUsize, max: usize, budget: Duration, work: impl FnOnce() -> T + Send + 'static) -> Result<Option<T>, String> {
    if reads.fetch_add(1, Ordering::AcqRel) >= max {
        reads.fetch_sub(1, Ordering::AcqRel);
        return Ok(None);
    }
    let slot = ReadSlot(reads);
    let task = tokio::task::spawn_blocking(move || {
        let _slot = slot;
        work()
    });
    match tokio::time::timeout(budget, task).await {
        Ok(joined) => joined.map(Some).map_err(|e| e.to_string()),
        Err(_) => Ok(None),
    }
}

/// What an answer without its facts says of itself.
fn partial_note() -> Value {
    json!({
        "missing": ["facts"],
        "reason": "the facts of this machine's agents were not read in time (a read was blocked); names and states are from the agent directory, the filters were not applied",
    })
}

/// This machine's answer to `query`: the discovery body with its agents narrowed and paged, or the compact
/// status. With `host=all` it also has `peers`, the LAN peers a caller may ask the same question.
pub(crate) async fn answer(state: &AppState, query: &HashMap<String, String>) -> Result<Value, String> {
    let params = Params::from_map(query, &state.hostname)?;
    let compact = is_status_view(query)?;
    let Json(mut body) = crate::server::http_health::handle_discovery(State(state.clone())).await;
    // Nothing asked for: the answer as it always was, plus each row's short model.
    let rows: Vec<Value> = match body.pointer_mut("/host/agents").map(Value::take) {
        Some(Value::Array(rows)) => rows,
        _ => Vec::new(),
    };
    let now_ms = agentmux_common::time::now_ms_u64();
    let worker = state.clone();
    let all_hosts = params.all_hosts;
    let (work_rows, work_params) = (rows.clone(), params.clone());
    let mut out = if compact {
        let read = within(FACTS_BUDGET, move || status(&worker, work_rows, &work_params, now_ms)).await?;
        read.unwrap_or_else(|| {
            tracing::warn!("agents.status: the facts were not read in {} ms; answering with names and states", FACTS_BUDGET.as_millis());
            let mut out = degraded_status(&state.hostname, &rows, &params);
            out["partial"] = partial_note();
            out
        })
    } else {
        match within(FACTS_BUDGET, move || apply(&worker, work_rows, &work_params, now_ms)).await? {
            Some((agents, page)) => {
                body["host"]["agents"] = Value::Array(agents);
                body["host"]["page"] = page;
            }
            None => {
                tracing::warn!("agents.status: the facts were not read in {} ms; answering with names and states", FACTS_BUDGET.as_millis());
                let (agents, page) = degraded_list(rows, &params);
                body["host"]["agents"] = Value::Array(agents);
                body["host"]["page"] = page;
                body["partial"] = partial_note();
            }
        }
        body
    };
    if all_hosts {
        out["peers"] = json!(state.lan_discovery.get_instances());
    }
    Ok(out)
}

pub(crate) async fn handle(State(state): State<AppState>, Query(query): Query<HashMap<String, String>>) -> Response {
    match answer(&state, &query).await {
        Ok(body) => Json(body).into_response(),
        Err(e) => bad_request(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_read_that_does_not_return_gives_way_to_the_answer_in_time() {
        static READS: AtomicUsize = AtomicUsize::new(0);
        let started = std::time::Instant::now();
        let late = within_pool(&READS, 4, Duration::from_millis(30), || {
            std::thread::sleep(Duration::from_millis(600));
            1
        })
        .await;
        assert_eq!(late, Ok(None), "the budget ended the wait");
        assert!(started.elapsed() < Duration::from_millis(400), "{:?}", started.elapsed());
        assert_eq!(within_pool(&READS, 4, Duration::from_secs(5), || 7).await, Ok(Some(7)), "a read that is done in time is the answer");
    }

    #[tokio::test]
    async fn reads_that_never_end_cannot_use_up_the_pool() {
        static READS: AtomicUsize = AtomicUsize::new(0);
        let gate = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let mut running = Vec::new();
        for _ in 0..2 {
            let g = gate.clone();
            running.push(tokio::spawn(within_pool(&READS, 2, Duration::from_secs(10), move || {
                while !g.load(Ordering::Acquire) {
                    std::thread::sleep(Duration::from_millis(5));
                }
            })));
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        // Every slot is taken: one more is the degraded answer at once, with no thread of its own.
        assert_eq!(within_pool(&READS, 2, Duration::from_secs(10), || 1).await, Ok(None));
        gate.store(true, Ordering::Release);
        for r in running {
            let _ = r.await;
        }
        assert_eq!(within_pool(&READS, 2, Duration::from_secs(5), || 2).await, Ok(Some(2)), "the slots are free again once the reads end");
    }
}
