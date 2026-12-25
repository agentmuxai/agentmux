// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A write made here is stamped later than the text it replaces, also when this machine's clock is behind the one that
//! wrote that text: the fleet sync keeps the newer `updated_at`.

use super::*;

fn stamp_of(state: &AppState, id: &str) -> i64 {
    state.id_store.bundle_get(id).unwrap().unwrap().updated_at
}

#[tokio::test]
async fn an_edit_and_a_removal_are_later_than_text_from_a_faster_clock() {
    let state = crate::server::tests::test_state();
    let wrote = global_memory_write_impl(&state, "agent-1", "", None, "Rules", "first", None).unwrap();
    let id = wrote["id"].as_str().unwrap().to_string();

    // As a sync leaves it: stamped by a machine an hour ahead of this one.
    let ahead = agentmux_common::time::now_ms() + 3_600_000;
    let mut synced = state.id_store.bundle_get(&id).unwrap().unwrap();
    synced.updated_at = ahead;
    state.id_store.bundle_upsert(&synced).unwrap();

    global_memory_write_impl(&state, "agent-1", "", Some(&id), "Rules", "edited here", None).unwrap();
    let edited = stamp_of(&state, &id);
    assert!(edited > ahead, "the edit must win over the text it replaced: {edited} <= {ahead}");

    global_memory_remove_impl(&state, "agent-1", "", &id).unwrap();
    let removed = stamp_of(&state, &id);
    assert!(removed > edited, "the removal must win over the edit: {removed} <= {edited}");
}
