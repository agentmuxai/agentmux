// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The move notice ending on the pane's first completed turn on the new account
//! (`switch::clear_move_after_turn`), and the turn-end event that reaches it.

use super::*;
use crate::backend::obj::Block;
use serde_json::json;

fn written_at(state: &AppState, block: &str, at: u64) {
    crate::server::prep::set_block_meta(
        state,
        &[block],
        &[(
            switch::META_ACCOUNT_MOVE,
            json!({ "from": "old", "from_label": "Old", "to": "new", "to_label": "New", "at": at, "by": "failover" }),
        )],
    );
}

fn notice(state: &AppState, block: &str) -> Option<serde_json::Value> {
    state.mstore.get::<Block>(block).unwrap().unwrap().meta.get(switch::META_ACCOUNT_MOVE).cloned()
}

/// A pane with a move notice written `at`, and the other meta a pane carries.
async fn pane_with_move(state: &AppState, at: u64) -> String {
    let tab = new_tab(state).await;
    let block = pane(state, &tab, "ag", "Ag", "new", None, false).await;
    written_at(state, &block, at);
    block
}

/// The move is news until the pane finishes a turn on the account it moved to: that turn's start is at or after the
/// move, so it ends the notice.
#[tokio::test]
async fn the_first_completed_turn_on_the_new_account_ends_the_move_notice() {
    let state = test_state();
    let moved_at = agentmux_common::time::now_ms_u64();
    let block = pane_with_move(&state, moved_at).await;

    switch::clear_move_after_turn(&state, &block, moved_at + 5_000);

    assert!(notice(&state, &block).map_or(true, |v| v.is_null()), "the move is cleared: {:?}", notice(&state, &block));
    let meta = state.mstore.get::<Block>(&block).unwrap().unwrap().meta;
    assert_eq!(meta["agentId"], json!("ag"), "the rest of the pane's meta stands");
    cleanup(&[&block]);
}

/// A turn that started before the move ran on the old login, so it says nothing about the new one.
#[tokio::test]
async fn a_turn_that_started_before_the_move_leaves_the_notice() {
    let state = test_state();
    let moved_at = agentmux_common::time::now_ms_u64();
    let block = pane_with_move(&state, moved_at).await;

    switch::clear_move_after_turn(&state, &block, moved_at - 5_000);

    assert_eq!(notice(&state, &block).expect("still the move")["to"], json!("new"));
    cleanup(&[&block]);
}

/// A move written while a turn was already running is cleared by the next completed turn, not the one it landed in.
#[tokio::test]
async fn a_move_that_lands_during_a_turn_survives_that_turns_end() {
    let state = test_state();
    let turned_at = agentmux_common::time::now_ms_u64();
    let block = pane_with_move(&state, turned_at + 1_000).await;

    switch::clear_move_after_turn(&state, &block, turned_at);

    assert_eq!(notice(&state, &block).expect("still the move")["to"], json!("new"));
    switch::clear_move_after_turn(&state, &block, turned_at + 2_000);
    assert!(notice(&state, &block).map_or(true, |v| v.is_null()), "the turn that began after it ends it");
    cleanup(&[&block]);
}

/// Only a completed turn counts: one the harness cancelled or that errored did not run to the end on the new login,
/// and AgentMux's own hidden turns are nobody's move.
#[test]
fn only_a_completed_turn_ends_the_notice() {
    let turn = |end: &str, kind: &str| json!({ "block_id": "b1", "turn_id": 7, "started_at_ms": 100, "ended_at_ms": 200, "end": end, "trigger": { "kind": kind } });
    assert_eq!(completed_turn(Some(&turn("completed", "user"))), Some(("b1".to_string(), 100)));
    assert_eq!(completed_turn(Some(&turn("cancelled", "user"))), None, "interrupted");
    assert_eq!(completed_turn(Some(&turn("exited", "user"))), None, "errored");
    assert_eq!(completed_turn(Some(&turn("completed", "system"))), None, "AgentMux's own turn");
    assert_eq!(completed_turn(None), None);
}

/// An upgrading install: the previous client recorded which move it had already lived through
/// (`agent:last_completed_turn`), so srv clears that move at start instead of letting the panel say it again; a move
/// newer than that record is still news.
#[tokio::test]
async fn a_move_the_previous_client_saw_through_is_cleared_at_start() {
    let state = test_state();
    let moved_at = agentmux_common::time::now_ms_u64();
    let block = pane_with_move(&state, moved_at).await;
    crate::server::prep::set_block_meta(&state, &[block.as_str()], &[(switch::META_LAST_COMPLETED_TURN, json!(moved_at + 1_000))]);
    switch::migrate_completed_moves(&state);
    assert!(notice(&state, &block).map_or(true, |v| v.is_null()), "a lived-through move is cleared at start");

    let later = pane_with_move(&state, moved_at + 2_000).await;
    crate::server::prep::set_block_meta(&state, &[later.as_str()], &[(switch::META_LAST_COMPLETED_TURN, json!(moved_at + 1_000))]);
    switch::migrate_completed_moves(&state);
    assert_eq!(notice(&state, &later).expect("still the move")["to"], json!("new"), "a newer move stays news");
    cleanup(&[&block, &later]);
}
