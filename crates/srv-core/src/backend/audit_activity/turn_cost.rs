// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What each turn row cost, from the session total its line carries: the last total of each pane's process is kept here
//! (`session_total`). A turn whose cost is not known has no dollars, not zero.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

use crate::backend::session_total::SessionTotal;

static PANES: LazyLock<Mutex<HashMap<String, SessionTotal>>> = LazyLock::new(Default::default);

/// The process of the pane `block_id` started just now; `history_first` as in [`SessionTotal::starting`].
pub fn process_started(block_id: &str, history_first: bool) {
    PANES.lock().unwrap_or_else(|e| e.into_inner()).insert(block_id.to_string(), SessionTotal::starting(history_first));
}

/// What the turn that ended with the session total `total` cost. The first total of a process whose start was not seen says
/// nothing about its turn.
pub(super) fn of_turn(block_id: &str, total: f64) -> Option<f64> {
    let mut panes = PANES.lock().unwrap_or_else(|e| e.into_inner());
    panes.entry(block_id.to_string()).or_insert_with(|| SessionTotal::starting(true)).rise(total)
}
