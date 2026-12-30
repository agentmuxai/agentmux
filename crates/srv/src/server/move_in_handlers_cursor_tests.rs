// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Which pass the next move-in pass goes on from.

use super::*;
use serde_json::json;

#[tokio::test]
async fn a_pass_with_every_change_dropped_leaves_its_sessions_unread() {
    use crate::backend::memory::dream_runner::NOTHING_LEFT;
    use crate::backend::storage::dreams::{memory_kind, trigger};
    let state = crate::server::tests::test_state();
    let job: dream::Job = serde_json::from_value(json!({
        "proposedId": "a-1", "domainId": "d-1", "agentName": "Builder", "agentId": "agent-a", "workspace": "", "private": false,
        "sessions": [], "missingSessions": 0, "estimate": dream::Estimate::default(), "updatedMs": 0,
    }))
    .unwrap();
    let scope = json!({ "planId": "p", "proposedId": "a-1", "domainId": "d-1", "agentId": "agent-a", "private": false, "sessions": [] });
    for (id, at) in [("read", 1), ("dropped", 2)] {
        let mut pass = Dream::queued(id, memory_kind::PERSONAL, "agent-a", trigger::NIGHTLY, at);
        pass.scope = scope.to_string();
        state.id_store.dream_insert(&pass).unwrap();
        for (from, to) in [(dstate::QUEUED, dstate::RUNNING), (dstate::RUNNING, dstate::CHECKING), (dstate::CHECKING, dstate::APPLIED)] {
            assert!(state.id_store.dream_move(id, from, to, "", "auto", at).unwrap());
        }
    }
    state.id_store.dream_note("dropped", NOTHING_LEFT).unwrap();
    assert_eq!(latest_applied_pass(&state, "p", &job).map(|d| d.id).as_deref(), Some("read"));
}
