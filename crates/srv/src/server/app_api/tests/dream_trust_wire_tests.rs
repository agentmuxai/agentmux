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

/// One operation of `dream`, applied: what a revert takes back.
fn applied(store: &Store, dream: &str, id: &str) {
    store.dream_ops_insert(dream, &[op(id, 0)]).unwrap();
    assert!(store.dream_op_set_applied(id, "v1").unwrap());
}

#[tokio::test]
async fn a_persons_revert_demotes_the_proposer_that_answered_the_pass_and_nobody_else() {
    use super::super::dream_run_record::{record, route_runner, RouteRunner};
    use crate::backend::memory::dream_runner::ModelAnswer;
    use crate::backend::storage::dream_runs::role;
    let state = crate::server::tests::test_state();
    let store = &state.id_store;
    store.dream_insert(&Dream::queued("d1", memory_kind::PERSONAL, "a", trigger::NIGHTLY, NOW)).unwrap();
    let answer = || Ok(ModelAnswer { text: String::new(), model: "m".into(), account_id: "a".into(), input_tokens: 1, output_tokens: 1, cost_usd: Some(0.0) });
    let settings = std::collections::HashMap::new();
    // A first proposer failed, the measured Bedrock proposer answered (padded, as a person may have typed it), a checker looked.
    let failed = Err(crate::backend::memory::dream_runner::CallFailed { reason: "down".into(), spent: None, skip: false });
    let runner = |role, id: &str, model: &str| route_runner(&settings, &RouteRunner { role, id, route: "bedrock", model, key_label: None });
    record(store, "d1", 1, &runner(role::PROPOSER, "p1", "some-other-model"), 1, 2, &failed);
    record(store, "d1", 2, &runner(role::PROPOSER, "p2", " anthropic.claude-haiku-5-5 "), 3, 4, &answer());
    record(store, "d1", 1, &runner(role::CHECKER, "c1", "openai.gpt-oss-120b-1:0"), 5, 6, &answer());
    assert_eq!(trust_of(store, &key("route", "bedrock", BEDROCK_PROPOSER)).state, State::Trusted);
    // The model's operation was refused and only srv's line applied: nothing of the model's is taken back.
    store.dream_ops_insert("d1", &[op("refused", 0), op("line", 1), op("model", 2)]).unwrap();
    store.dream_checks_insert("d1", &[OpCheck::refused("refused", verdict::BY_CHECKER, "no", "[]", "m"), OpCheck::approved("line", "[]", "")]).unwrap();
    assert!(store.dream_op_set_applied("line", "v1").unwrap());
    record_revert(&state, "d1", NOW);
    assert_eq!(trust_of(store, &key("route", "bedrock", BEDROCK_PROPOSER)).state, State::Trusted);
    store.dream_insert(&Dream::queued("d0", memory_kind::PERSONAL, "a", trigger::NIGHTLY, NOW)).unwrap();
    record(store, "d0", 1, &runner(role::PROPOSER, "p3", "anthropic.claude-haiku-5-5"), 3, 4, &answer());
    record_revert(&state, "d0", NOW);
    assert_eq!(trust_of(store, &key("route", "bedrock", BEDROCK_PROPOSER)).state, State::Trusted, "a pass with no operation changed nothing");
    assert!(store.dream_op_set_applied("model", "v1").unwrap());
    record_revert(&state, "d1", NOW);
    let after = trust_of(store, &key("route", "bedrock", BEDROCK_PROPOSER));
    assert_eq!(after.state, State::Demoted, "the model that answered is demoted, wherever it was spelled with spaces");
    assert_eq!(trust_of(store, &key("route", "bedrock", "some-other-model")).state, State::New, "a proposer that failed is not blamed");
    assert!(store.dream_trust_get("route", "bedrock", "openai.gpt-oss-120b-1:0").unwrap().is_none(), "the checker is not blamed");
    // A pass with no answering proposer changes nothing.
    store.dream_insert(&Dream::queued("d2", memory_kind::PERSONAL, "a", trigger::NIGHTLY, NOW)).unwrap();
    applied(store, "d2", "other");
    record_revert(&state, "d2", NOW);
}

#[tokio::test]
async fn an_assistants_revert_demotes_it_under_its_connection_and_every_row_of_it_names_the_connection() {
    use super::super::dream_run_record::{assistant_runner, record};
    use crate::backend::memory::dream_runner::{CallFailed, ModelAnswer};
    use crate::backend::storage::dream_runs::role;
    let state = crate::server::tests::test_state();
    let store = &state.id_store;
    store.dream_insert(&Dream::queued("d1", memory_kind::PERSONAL, "a", trigger::NIGHTLY, NOW)).unwrap();
    let settings = std::collections::HashMap::new();
    let asked = assistant_runner(&settings, role::PROPOSER, "assist", "conn-1", "claude-sonnet-5-5");
    // The first attempt failed with no answer to report from: its row still names the connection.
    record(store, "d1", 1, &asked, 1, 2, &Err(CallFailed { reason: "no claim".into(), spent: None, skip: false }));
    // An answer that does not report a connection leaves the row with the one the runner named.
    let unnamed = Ok(ModelAnswer { text: String::new(), model: "claude-sonnet-5-5".into(), account_id: String::new(), input_tokens: 1, output_tokens: 1, cost_usd: None });
    record(store, "d1", 2, &asked, 3, 4, &unnamed);
    let runs = store.dream_runs_of("d1").unwrap();
    assert!(runs.iter().all(|r| r.account_stable_id == "conn-1"), "every row of an assistant runner names its connection");
    let config = RunnerConfig { id: "assist".into(), kind: Kind::Assistant, harness: String::new(), route: String::new(), connection: "conn-1".into(), model: "claude-sonnet-5-5".into(), credential: Credential::Own, caps: Caps::default(), spend_down: false };
    let k = key_of(&config);
    assert_eq!(trust_of(store, &k).state, State::New);
    applied(store, "d1", "o1");
    record_revert(&state, "d1", NOW);
    assert_eq!(trust_of(store, &k).state, State::Demoted, "a revert finds the assistant under the key a pass would have credited");
    // A row of an assistant written before rows named their connection has none: a revert touches nothing.
    store.dream_insert(&Dream::queued("d2", memory_kind::PERSONAL, "a", trigger::NIGHTLY, NOW)).unwrap();
    let mut old_row = store.dream_runs_of("d1").unwrap().into_iter().find(|r| r.outcome == crate::backend::storage::dream_runs::outcome::OK).unwrap();
    old_row.id = "old-row".into();
    old_row.dream_id = "d2".into();
    old_row.account_stable_id = String::new();
    store.dream_run_insert(&old_row).unwrap();
    applied(store, "d2", "o2");
    record_revert(&state, "d2", NOW);
    assert!(store.dream_trust_get("assistant", "", "claude-sonnet-5-5").unwrap().is_none(), "no row is kept under an empty connection");
}

#[test]
fn a_line_srv_wrote_says_nothing_of_the_proposer() {
    let srv = OpCheck::approved("o1", "[]", "");
    let checked = OpCheck::approved("o2", "[]", "m");
    assert!(srv.srv_wrote() && !checked.srv_wrote());
    assert!(!ruled_on(&srv) && ruled_on(&checked));
}
