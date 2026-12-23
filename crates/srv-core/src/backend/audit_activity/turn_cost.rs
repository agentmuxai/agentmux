// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What each turn row cost, from the session total its line carries: the last total of each pane's process is kept here
//! (`session_total`). A turn whose cost is not known has no dollars, not zero.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

use crate::backend::session_total::PaneTotal;

static PANES: LazyLock<Mutex<HashMap<String, PaneTotal>>> = LazyLock::new(Default::default);

/// The process of the pane `block_id` started just now; `history_first` as in [`SessionTotal::starting`].
pub fn process_started(block_id: &str, history_first: bool) {
    PANES.lock().unwrap_or_else(|e| e.into_inner()).insert(block_id.to_string(), PaneTotal::starting(history_first));
}

/// A process for one turn of the pane `block_id` started just now, resuming `resumed` as in [`PaneTotal::turn_started`].
pub fn turn_started(block_id: &str, resumed: Option<&str>) {
    PANES.lock().unwrap_or_else(|e| e.into_inner()).entry(block_id.to_string()).or_default().turn_started(resumed);
}

/// What the turn that ended with the total `total` of the session `session` cost. The first total of a process whose start was not seen says
/// nothing about its turn.
pub(super) fn of_turn(block_id: &str, total: f64, session: Option<&str>) -> Option<f64> {
    let mut panes = PANES.lock().unwrap_or_else(|e| e.into_inner());
    panes.entry(block_id.to_string()).or_insert_with(|| PaneTotal::starting(true)).rise(total, session)
}
