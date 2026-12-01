// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `kanban.tokens`: what a board's tasks spent in a range, rolled up (docs/specs/SPEC_TOKEN_ANALYSIS_PER_KANBAN_TASK_2026_11_22.md
//! section 5.3): the median and 90th percentile per merged task, by kind, by stage, the cache hit rate, and the tasks that
//! ended without merging apart. All counts.

use serde_json::Value;

use agentmux_common::time::now_ms;

use super::AppState;
use crate::backend::storage::work_rollup::since_of;

/// `board` is a board's slug (the default board when absent, `all` for every board); `range` is `7d`, `30d` or `all`.
/// The answer is the roll-up's own fields with the board and range it answers for.
pub(super) async fn tokens(state: &AppState, data: &Value) -> Result<Value, String> {
    let now = now_ms();
    let range = data.get("range").and_then(Value::as_str).unwrap_or("30d").to_string();
    let since = since_of(&range, now).ok_or_else(|| format!("kanban.tokens: range is 7d, 30d or all, not \"{range}\""))?;
    let key = data.get("board").and_then(Value::as_str).map(str::trim).filter(|b| !b.is_empty()).map(str::to_string);
    let work = state.work_store.clone();
    tokio::task::spawn_blocking(move || {
        let board = match key.as_deref() {
            Some(k) if k.eq_ignore_ascii_case("all") => None,
            k => Some(work.work_board_resolve(k, now).map_err(|e| e.to_string())?),
        };
        let rollup = work.work_tokens_rollup(board.as_ref().map(|b| b.id.as_str()), since, now).map_err(|e| e.to_string())?;
        let mut out = serde_json::to_value(rollup).map_err(|e| e.to_string())?;
        out["board"] = Value::String(board.map(|b| b.slug).unwrap_or_else(|| "all".to_string()));
        out["range"] = Value::String(range);
        Ok(out)
    })
    .await
    .map_err(|e| e.to_string())?
}
