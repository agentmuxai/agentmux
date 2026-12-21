// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::memory::dream_runners::{Caps, Credential};
use crate::backend::memory::dream_trust::State;
use crate::backend::storage::dreams::{memory_kind, trigger, Dream, DreamOp, OpCheck};

const NOW: i64 = 1_800_000_000_000;

fn store() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open_identity_store(&dir.path().join("identity-store.db")).unwrap();
    (dir, store)
}

fn route(route: &str, model: &str) -> RunnerConfig {
    RunnerConfig { id: "r".into(), kind: Kind::Route, harness: String::new(), route: route.into(), connection: String::new(), model: model.into(), credential: Credential::Vault { label: None }, caps: Caps::default(), spend_down: false }
}

fn key(kind: &'static str, runner: &str, model: &str) -> Key {
    (kind, runner.to_string(), model.to_string())
}

#[test]
fn the_two_models_the_lab_measured_start_trusted_and_every_other_starts_new() {
    let (_dir, s) = store();
    assert_eq!(trust_of(&s, &key("harness", "claude", DEFAULT_MODEL)).state, State::Trusted);
    assert_eq!(trust_of(&s, &key("route", "bedrock", BEDROCK_PROPOSER)).state, State::Trusted);
    assert_eq!(trust_of(&s, &key("route", "bedrock", &format!("global.{BEDROCK_PROPOSER}"))).state, State::Trusted, "the regional profile of the same model");
    for other in [key("route", "openrouter", "some-model"), key("harness", "muse", "m"), key("harness", "claude", "another-model"), key("route", "bedrock", "other.model")] {
        assert_eq!(trust_of(&s, &other).state, State::New, "{other:?}");
    }
}

#[test]
fn a_kept_row_replaces_the_shipped_state_even_for_a_measured_model() {
    let (_dir, s) = store();
    let k = key("route", "bedrock", BEDROCK_PROPOSER);
    s.dream_trust_update((k.0, k.1.as_str(), k.2.as_str()), Trust::trusted(), NOW, |t| t.apply(Event::Reverted, true, &Bar::default())).unwrap();
    assert_eq!(trust_of(&s, &k).state, State::Demoted, "one revert sends it back, and it stays back");
    assert!(!trust_of(&s, &k).may_apply());
}

#[test]
fn a_checker_has_passed_the_lab_only_if_it_is_the_measured_one_or_a_result_says_so() {
    let (_dir, s) = store();
    assert!(checker_lab(&s, "bedrock", MEASURED_CHECKER));
    assert!(!checker_lab(&s, "bedrock", "another.model"));
    assert!(!checker_lab(&s, "openrouter", MEASURED_CHECKER), "only on the route it was measured on");
    s.dream_checker_lab_set("openrouter", "another", true, NOW).unwrap();
    assert!(checker_lab(&s, "openrouter", "another"));
    s.dream_checker_lab_set("bedrock", MEASURED_CHECKER, false, NOW).unwrap();
    assert!(!checker_lab(&s, "bedrock", MEASURED_CHECKER), "a later failing result takes the measured one back");
}

#[test]
fn a_runner_is_kept_under_its_harness_or_route_and_its_model_never_its_id() {
    assert_eq!(key_of(&route("openrouter", "m1")), ("route", "openrouter".to_string(), "m1".to_string()));
    let mut h = route("", "m2");
    h.kind = Kind::Harness;
    h.harness = "muse".into();
    assert_eq!(key_of(&h), ("harness", "muse".to_string(), "m2".to_string()));
}

fn op(id: &str, seq: i64) -> DreamOp {
    DreamOp {
        id: id.into(),
        dream_id: "d1".into(),
        seq,
        op: "edit".into(),
        filename: "a.md".into(),
        merged_from: "[]".into(),
        base_hash: String::new(),
        base_text: String::new(),
        new_text: "x".into(),
        reason: String::new(),
        evidence: "[]".into(),
        flags: "[]".into(),
        applied_version_id: String::new(),
        merged_bases: "[]".into(),
    }
}

#[test]
fn a_checked_pass_counts_the_operations_proposed_the_ones_agreed_and_the_ones_a_rule_refused() {
    let (_dir, s) = store();
    s.dream_insert(&Dream::queued("d1", memory_kind::PERSONAL, "a", trigger::NIGHTLY, NOW)).unwrap();
    assert_eq!(event_of(&s, "d1"), None, "nothing was checked: no agreement to count");
    s.dream_ops_insert("d1", &[op("o1", 0), op("o2", 1), op("o3", 2), op("o4", 3)]).unwrap();
    s.dream_checks_insert(
        "d1",
        &[
            OpCheck::approved("o1", "[]", "m"),
            OpCheck::approved("o2", "[]", "m"),
            OpCheck::refused("o3", verdict::BY_CHECKER, "no", "[]", "m"),
            OpCheck::refused("o4", verdict::BY_RULE, "removes an index entry", "[]", "m"),
        ],
    )
    .unwrap();
    assert_eq!(event_of(&s, "d1"), Some(Event::Pass { ops: 4, agreed: 2, refused: 1 }));
}

#[test]
fn a_checker_outage_and_the_proposers_own_flags_say_nothing_of_the_proposer() {
    let (_dir, s) = store();
    s.dream_insert(&Dream::queued("d2", memory_kind::PERSONAL, "a", trigger::NIGHTLY, NOW)).unwrap();
    s.dream_ops_insert("d2", &[op("o1", 0), op("o2", 1), op("o3", 2)]).unwrap();
    s.dream_checks_insert(
        "d2",
        &[
            OpCheck::unchecked("o1", "waits for a person"),
            OpCheck::refused("o2", verdict::BY_CHECKER, "check failed: timed out", "[]", ""),
            OpCheck::refused("o3", verdict::BY_FLAG, "flagged by the proposer", "[]", ""),
        ],
    )
    .unwrap();
    assert_eq!(event_of(&s, "d2"), None, "no operation was ruled on");
    // The same three plus one the checker ruled on: only that one counts.
    s.dream_insert(&Dream::queued("d3", memory_kind::PERSONAL, "a", trigger::NIGHTLY, NOW)).unwrap();
    s.dream_ops_insert("d3", &[op("p1", 0), op("p2", 1)]).unwrap();
    s.dream_checks_insert("d3", &[OpCheck::unchecked("p1", "waits for a person"), OpCheck::approved("p2", "[]", "m")]).unwrap();
    assert_eq!(event_of(&s, "d3"), Some(Event::Pass { ops: 1, agreed: 1, refused: 0 }), "only the ruled operation counts");
}
