// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A pane close that the end of srv cut off, finished at the next start. A close first stops what is in the pane, which can
// take seconds, and only then deletes the blocks. Ended in between, the blocks were left in their tab with no place on
// screen, and the start gave them a pane again: a pane the person had closed was back.

use std::time::Duration;

use serde::Deserialize;
use tokio::time::Instant;

use super::close_pane::{self, CloseOpts};
use super::log::{SagaOutcome, UnresolvedSaga};
use crate::backend::obj::Tab;
use crate::server::service::layout_intents::remove_block_from_layout;
use crate::server::AppState;

/// How long the start waits for all of them together. Nothing of the last run is left to stop, so each takes a moment; what
/// takes longer (a container that is slow to stop) goes on beside the start, as a close the person makes does.
pub(super) const START_WAITS: Duration = Duration::from_secs(5);

/// What the close was asked, as its row in the saga log says.
#[derive(Deserialize)]
pub(super) struct CutOffClose {
    tab_id: String,
    block_ids: Vec<String>,
    /// Required: a row of an earlier version doesn't say whether it was a detach, whose agent must not be deleted.
    park_agents: bool,
}

/// The close `saga` is, when the end of srv cut it off: still `running`. One that `failed` had its answer, and its pane
/// is the person's to close again.
pub(super) fn cut_off_close(saga: &UnresolvedSaga) -> Option<CutOffClose> {
    if saga.name != "close_pane" || saga.state != "running" {
        return None;
    }
    serde_json::from_str(&saga.input_json).ok()
}

/// Close again what the close had not got to, by the same path, so an agent it would have parked is parked. The row stays
/// `running` until that is done: a start that is itself cut off leaves it to the next one. Should it fail, the blocks are
/// in the pane the start gave them. The start waits for it no longer than `until`.
pub(super) async fn finish(state: &AppState, saga_id: u64, close: CutOffClose, until: Instant) {
    let st = state.clone();
    let closing = tokio::spawn(async move {
        let outcome = match close_what_is_left(&st, close).await {
            Ok(closed) => {
                tracing::info!(saga_id, blocks = ?closed, "[saga] finished a pane close that the last run was cut off from");
                SagaOutcome::Completed
            }
            Err(e) => {
                tracing::warn!(saga_id, "[saga] a pane close that the last run was cut off from could not be finished: {e}");
                SagaOutcome::Compensated { reason: format!("cut off, and closing it again failed: {e}") }
            }
        };
        if let Err(e) = st.saga_log.terminate(saga_id, outcome) {
            tracing::warn!(saga_id, "[saga] recording a finished pane close failed: {e}");
        }
    });
    if tokio::time::timeout_at(until, closing).await.is_err() {
        tracing::warn!(saga_id, "[saga] a pane close of the last run takes long; the start goes on beside it");
    }
}

/// Returns the blocks it closed or parked. Those the close had deleted are gone, and those it had parked are in no tab.
async fn close_what_is_left(state: &AppState, close: CutOffClose) -> Result<Vec<String>, String> {
    let left: Vec<String> = {
        let s = state.srv_state.lock().await;
        let in_its_tab = |id: &&String| s.blocks.get(*id).is_some_and(|b| b.tab_id == close.tab_id);
        close.block_ids.iter().filter(in_its_tab).cloned().collect()
    };
    // The pane can still be in the layout, where the start keeps the place of a parked agent. First, so that the pane goes
    // with the last of its blocks.
    take_closed_out_of_layout(state, &close).await;
    if left.is_empty() {
        return Ok(left);
    }
    let closed = close_pane::run_with(state, left.clone(), CloseOpts { park_agents: close.park_agents, ..Default::default() }).await;
    // A pane the window had taken away came back as one pane for each of its tabs, and a close takes one pane out. Also
    // when it failed: only what is still in the tab keeps its pane.
    take_closed_out_of_layout(state, &close).await;
    closed.map(|_| left)
}

/// Take the blocks of `close` that are no longer in its tab out of the tab's layout. By the stored tab, as the start reads
/// it: a delete that failed can have left srv's memory without the block.
async fn take_closed_out_of_layout(state: &AppState, close: &CutOffClose) {
    let in_tab = match state.mstore.get::<Tab>(&close.tab_id) {
        Ok(tab) => tab.map(|t| t.blockids).unwrap_or_default(),
        Err(e) => {
            tracing::warn!(tab_id = %close.tab_id, "[saga] reading the tab of a closed pane failed, its layout stays: {e}");
            return;
        }
    };
    for id in close.block_ids.iter().filter(|id| !in_tab.contains(id)) {
        if let Err(e) = remove_block_from_layout(state, &close.tab_id, id).await {
            tracing::warn!(block_id = %id, tab_id = %close.tab_id, "[saga] taking a closed block out of the layout failed: {e}");
        }
    }
}
