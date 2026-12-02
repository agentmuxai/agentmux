// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! srv's own memory report: logged every few minutes, and served to `muxspect memory`.
//! What is read, and why those three things side by side: `backend::mem_census`.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Json};
use serde_json::json;

use crate::backend::mem_census;

use super::AppState;

/// One reading, on the blocking pool: the census walks every counted structure under its own lock.
async fn reading(state: &AppState) -> Result<mem_census::MemReport, tokio::task::JoinError> {
    let (broker, dock) = (state.broker.clone(), state.dock_snapshots.clone());
    tokio::task::spawn_blocking(move || mem_census::collect(&broker, &dock)).await
}

/// `GET /api/v1/muxspect/memory`: what the operating system has given srv, what srv has allocated
/// and not freed, and the count and estimated bytes of each structure that grows with use. The same
/// reading the `srv memory` log line carries, with every structure listed. Read-only.
pub async fn handle_muxspect_memory(State(state): State<AppState>) -> impl IntoResponse {
    match reading(&state).await {
        Ok(report) => Json(report).into_response(),
        Err(e) => {
            (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": format!("the memory census did not finish: {e}") }))).into_response()
        }
    }
}

/// Log a reading a minute after start, then one every five minutes for as long as srv runs.
pub fn spawn_reporter(state: AppState) {
    tokio::spawn(async move {
        tokio::time::sleep(mem_census::FIRST_REPORT_AFTER).await;
        loop {
            match reading(&state).await {
                Ok(report) => mem_census::log(&report),
                Err(e) => tracing::warn!(target: "srv_mem", error = %e, "srv memory: the census did not finish"),
            }
            tokio::time::sleep(mem_census::REPORT_EVERY).await;
        }
    });
}
