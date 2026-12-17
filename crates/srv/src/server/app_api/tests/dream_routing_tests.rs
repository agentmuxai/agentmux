// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::storage::bundles::Bundle;
use crate::backend::storage::dreams::{trigger, DreamOp};
use serde_json::json;

const NOW: i64 = 1_800_000_000_000;

fn on() -> Settings {
    Settings { pollination: true, ..Settings::default() }
}

fn personal() -> Dream {
    Dream::queued("p1", memory_kind::PERSONAL, "agent-a", trigger::LESSONS, NOW)
}

fn entry(state: &AppState, id: &str, name: &str) {
    let bundle: Bundle = serde_json::from_value(json!({ "id": id, "name": name, "instructions": "x", "is_global": true })).unwrap();
    state.id_store.bundle_upsert_with_version(&bundle, "test", "", "test", "").unwrap();
}

fn waiting_proposal(state: &AppState, title: &str) {
    let d = Dream::queued("g1", memory_kind::GLOBAL, "", trigger::LESSONS, NOW);
    state.id_store.dream_insert(&d).unwrap();
    for (from, to) in [(dstate::QUEUED, dstate::RUNNING), (dstate::RUNNING, dstate::READY)] {
        assert!(state.id_store.dream_move("g1", from, to, "", "", NOW).unwrap());
    }
    let add = DreamOp {
        id: "g1-op0".into(),
        dream_id: "g1".into(),
        seq: 0,
        op: op::ADD.into(),
        filename: "routed-p0-0.md".into(),
        merged_from: "[]".into(),
        base_hash: String::new(),
        base_text: String::new(),
        new_text: format!("# {title}\n\nDo it."),
        reason: String::new(),
        evidence: "[]".into(),
        flags: "[]".into(),
        applied_version_id: String::new(),
        merged_bases: "[]".into(),
    };
    state.id_store.dream_ops_insert("g1", &[add]).unwrap();
}

#[tokio::test]
async fn only_a_lessons_pass_of_an_agents_memory_with_pollination_on_may_route() {
    let state = crate::server::tests::test_state();
    assert!(route(&state, &on(), &personal(), true).0);
    assert!(!route(&state, &on(), &personal(), false).0, "not a lessons pass");
    assert!(!route(&state, &Settings::default(), &personal(), true).0, "Pollination is off");
    let global = Dream::queued("g9", memory_kind::GLOBAL, "", trigger::LESSONS, NOW);
    assert!(!route(&state, &on(), &global, true).0, "a Global dream does not route");
    let (no, titles) = route(&state, &Settings::default(), &personal(), true);
    assert!(!no && titles.is_empty());
}

#[tokio::test]
async fn the_titles_a_proposal_must_not_repeat_are_the_entries_global_memory_has_and_the_proposals_waiting() {
    let state = crate::server::tests::test_state();
    entry(&state, "names-1", "Names");
    waiting_proposal(&state, "Ask before a lab");
    let (yes, titles) = route(&state, &on(), &personal(), true);
    assert!(yes);
    assert!(titles.iter().any(|t| t == "Names"), "{titles:?}");
    assert!(titles.iter().any(|t| t == "Ask before a lab"), "{titles:?}");
}
