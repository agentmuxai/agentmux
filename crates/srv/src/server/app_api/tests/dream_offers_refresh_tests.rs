// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `refresh_seen`: a refresh a pass proposed is not proposed again while it did not stand, however it ended and however old it is.

use super::*;
use crate::backend::storage::dreams::{trigger, DreamOp};

const AGENT: &str = "src";
const FILE: &str = "tests.md";
const TEXT: &str = "tests: now held by Renamed, note tests-kept.md.";
const NOW: i64 = 1_800_000_000_000;

fn op_of(id: &str, dream_id: &str, file: &str, text: &str, applied: &str) -> DreamOp {
    DreamOp {
        id: id.into(),
        dream_id: dream_id.into(),
        seq: 0,
        op: "rewrite".into(),
        filename: file.into(),
        merged_from: "[]".into(),
        base_hash: String::new(),
        base_text: String::new(),
        new_text: text.into(),
        reason: String::new(),
        evidence: "[]".into(),
        flags: "[]".into(),
        applied_version_id: applied.into(),
        merged_bases: "[]".into(),
    }
}

/// A pass of `AGENT` that ended in `end`, created at `at`, carrying `ops`.
fn pass(state: &AppState, id: &str, at: i64, end: &str, ops: Vec<DreamOp>) {
    let d = Dream::queued(id, memory_kind::PERSONAL, AGENT, trigger::NIGHTLY, at);
    state.id_store.dream_insert(&d).unwrap();
    let mut from = dstate::QUEUED;
    for to in [dstate::RUNNING, dstate::READY, end] {
        if to != from {
            assert!(state.id_store.dream_move(id, from, to, "", "", at).unwrap(), "{id}: {from} to {to}");
        }
        from = to;
    }
    state.id_store.dream_ops_insert(id, &ops).unwrap();
}

#[tokio::test]
async fn a_refresh_applied_and_standing_is_not_seen_and_one_undone_alone_is() {
    let state = crate::server::tests::test_state();
    // One pass applied two operations: a pointer for another note, and this refresh.
    let ops = vec![op_of("o-other", "d1", "other.md", "other: now held by X, note x.md.", "v1"), op_of("o-refresh", "d1", FILE, TEXT, "v2")];
    pass(&state, "d1", NOW, dstate::APPLIED, ops);
    assert!(!refresh_seen(&state, AGENT, FILE, TEXT), "applied and standing: the note itself says whether it is current");
    // The person undoes only the refresh: the pass stays applied, and the refresh is not proposed again.
    assert!(state.id_store.dream_op_set_undone("o-refresh", "d1", "person", false, NOW).unwrap());
    assert!(refresh_seen(&state, AGENT, FILE, TEXT), "undone alone");
    assert!(!refresh_seen(&state, AGENT, "other.md", "other: now held by X, note x.md."), "the other operation still stands");
}

#[tokio::test]
async fn a_refresh_rejected_long_ago_is_still_seen() {
    let state = crate::server::tests::test_state();
    pass(&state, "d-old", NOW, dstate::REJECTED, vec![op_of("o-old", "d-old", FILE, TEXT, "")]);
    // More dreams than one page of history have come since; they carry nothing for this note.
    for i in 1..=(SEEN_PAGE + 5) {
        pass(&state, &format!("d-{i:04}"), NOW + i as i64, dstate::REJECTED, Vec::new());
    }
    assert!(refresh_seen(&state, AGENT, FILE, TEXT), "the rejected refresh is past the first page of the history");
    assert!(!refresh_seen(&state, AGENT, FILE, "tests: now held by Other, note tests-kept.md."), "another text is not seen");
}
