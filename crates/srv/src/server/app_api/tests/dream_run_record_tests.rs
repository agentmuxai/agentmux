// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::storage::dreams::{memory_kind, trigger, Dream, DreamOp, OpCheck};
use serde_json::json;

const NOW: i64 = 1_800_000_000_000;

fn store() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open_identity_store(&dir.path().join("identity-store.db")).unwrap();
    (dir, store)
}

fn answer(cost: Option<f64>) -> ModelAnswer {
    ModelAnswer { text: "{}".into(), model: "claude-sonnet-5-5".into(), account_id: "acct-7".into(), input_tokens: 1_000, output_tokens: 50, cost_usd: cost }
}

fn extra(pairs: &[(&str, Value)]) -> HashMap<String, Value> {
    pairs.iter().map(|(k, v)| (k.to_string(), v.clone())).collect()
}

#[test]
fn the_cli_proposer_is_the_claude_harness_on_the_agents_own_account_at_the_providers_level() {
    let r = proposer(&extra(&[]), Via::Cli, "claude-sonnet-5-5");
    assert_eq!((r.kind, r.harness, r.credential_kind, r.privacy_level, r.maker.as_str()), ("harness", "claude", "own", "trusted", "anthropic"));
    let lowered = proposer(&extra(&[("provider:privacy:claude", json!("limited"))]), Via::Cli, "m");
    assert_eq!(lowered.privacy_level, "limited", "the person's setting is what is recorded");
}

#[test]
fn the_route_proposer_and_the_checker_are_models_on_the_private_cloud_route() {
    let p = proposer(&extra(&[]), Via::Bedrock, "anthropic.claude-haiku-5-5");
    assert_eq!((p.role, p.kind, p.route.as_str(), p.credential_kind, p.privacy_level), ("proposer", "route", "bedrock", "vault", "private"));
    assert_eq!(p.maker, "anthropic");
    let c = checker(&extra(&[]), "openai.gpt-oss-120b-1:0");
    assert_eq!((c.role, c.runner_id.as_str(), c.maker.as_str()), ("checker", "bedrock-check", "openai"));
}

#[test]
fn a_route_runner_on_any_route_keeps_the_route_the_entrys_label_and_the_routes_level_but_no_value() {
    let (_dir, s) = store();
    let model = crate::backend::model_gateway::catalog::route("openrouter").unwrap().default_model;
    let runner = route_runner(&extra(&[]), &RouteRunner { role: role::PROPOSER, id: "or-free", route: "openrouter", model, key_label: Some("Dreams spare key") });
    assert_eq!((runner.route.as_str(), runner.credential_kind, runner.privacy_level), ("openrouter", "vault", "limited"));
    record(&s, "d1", 1, &runner, NOW, NOW + 10, &Ok(ModelAnswer { account_id: "openrouter".into(), ..answer(Some(0.0)) }));
    let row = &s.dream_runs_of("d1").unwrap()[0];
    assert_eq!((row.route.as_str(), row.vault_label.as_str(), row.runner_id.as_str(), row.account_stable_id.as_str()), ("openrouter", "Dreams spare key", "or-free", "openrouter"));
    let own = route_runner(&extra(&[]), &RouteRunner { role: role::PROPOSER, id: "or-own", route: "openrouter", model, key_label: None });
    assert!(own.vault_label.is_empty(), "the route's own key is named by no label");
}

#[test]
fn an_answer_is_kept_with_its_tokens_its_account_and_whether_its_price_is_known() {
    let (_dir, s) = store();
    let r = proposer(&extra(&[]), Via::Cli, "claude-sonnet-5-5");
    record(&s, "d1", 1, &r, NOW, NOW + 40_000, &Ok(answer(None)));
    record(&s, "d1", 2, &proposer(&extra(&[]), Via::Bedrock, "m"), NOW + 50_000, NOW + 60_000, &Ok(answer(Some(0.04))));
    let runs = s.dream_runs_of("d1").unwrap();
    assert_eq!((runs[0].outcome.as_str(), runs[0].account_stable_id.as_str(), runs[0].input_tokens, runs[0].cost_known), ("ok", "acct-7", 1_000, false));
    assert_eq!((runs[0].started_at_ms, runs[0].ended_at_ms), (NOW, NOW + 40_000));
    assert!(runs[1].cost_known && (runs[1].cost_usd - 0.04).abs() < 1e-9);
}

#[test]
fn a_skipped_call_and_a_failed_one_are_kept_with_their_reasons_and_what_a_failed_one_spent() {
    let (_dir, s) = store();
    let r = proposer(&extra(&[]), Via::Cli, "claude-sonnet-5-5");
    record(&s, "d1", 1, &r, NOW, NOW, &Err(CallFailed { reason: "the account is at its usage limit".into(), spent: None, skip: true }));
    let spent = ModelAnswer { text: String::new(), input_tokens: 90_000, output_tokens: 700, ..answer(None) };
    record(&s, "d1", 2, &r, NOW + 1, NOW + 9, &Err(CallFailed { reason: "x".repeat(900), spent: Some(spent), skip: false }));
    let runs = s.dream_runs_of("d1").unwrap();
    assert_eq!((runs[0].outcome.as_str(), runs[0].reason.as_str(), runs[0].input_tokens), ("skipped", "the account is at its usage limit", 0));
    assert_eq!((runs[1].outcome.as_str(), runs[1].input_tokens, runs[1].reason.chars().count()), ("failed", 90_000, 300), "the reason is cut");
}

#[test]
fn the_checkers_counts_are_the_operations_it_agreed_refused_and_left_unchecked() {
    let (_dir, s) = store();
    s.dream_insert(&Dream::queued("d1", memory_kind::PERSONAL, "a", trigger::NIGHTLY, NOW)).unwrap();
    record(&s, "d1", 1, &checker(&extra(&[]), "openai.gpt-oss-120b-1:0"), NOW, NOW + 1, &Ok(answer(Some(0.01))));
    let op = |id: &str, seq: i64| DreamOp {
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
    };
    s.dream_ops_insert("d1", &[op("o1", 0), op("o2", 1)]).unwrap();
    s.dream_checks_insert("d1", &[OpCheck::approved("o1", "[]", "m"), OpCheck::approved("o2", "[]", "m")]).unwrap();
    set_checker_verdict(&s, "d1");
    let v: Value = serde_json::from_str(&s.dream_runs_of("d1").unwrap()[0].verdict).unwrap();
    assert_eq!((v["agreed"].as_u64(), v["refused"].as_u64(), v["unchecked"].as_u64()), (Some(2), Some(0), Some(0)));
}

#[test]
fn a_walked_passs_verdicts_name_the_checker_that_answered_and_keep_the_placeholder_when_none_did() {
    let (_dir, s) = store();
    s.dream_insert(&Dream::queued("d1", memory_kind::PERSONAL, "a", trigger::NIGHTLY, NOW)).unwrap();
    let op = DreamOp {
        id: "o1".into(),
        dream_id: "d1".into(),
        seq: 0,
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
    };
    s.dream_ops_insert("d1", &[op]).unwrap();
    s.dream_checks_insert("d1", &[OpCheck::approved("o1", "[]", "walked")]).unwrap();
    name_walked_checker(&s, "d1", "walked");
    assert_eq!(s.dream_checks("d1").unwrap()[0].checker_model, "walked", "no checker run answered: nobody read it");
    record(&s, "d1", 1, &checker(&extra(&[]), "openai.gpt-oss-120b-1:0"), NOW, NOW + 1, &Err(CallFailed { reason: "same_maker".into(), spent: None, skip: true }));
    name_walked_checker(&s, "d1", "walked");
    assert_eq!(s.dream_checks("d1").unwrap()[0].checker_model, "walked", "a skipped step is not a reader");
    record(&s, "d1", 2, &checker(&extra(&[]), "openai.gpt-oss-120b-1:0"), NOW + 2, NOW + 3, &Ok(answer(Some(0.01))));
    name_walked_checker(&s, "d1", "walked");
    assert_eq!(s.dream_checks("d1").unwrap()[0].checker_model, "claude-sonnet-5-5", "the model that answered is the one on the run");
}

#[test]
fn a_harness_runner_of_a_group_is_recorded_by_name_and_a_harness_the_table_does_not_know_as_other() {
    let known = harness_runner(&extra(&[]), role::PROPOSER, "muse-own", "muse", "m", credential::OWN);
    assert_eq!((known.kind, known.harness, known.credential_kind, known.privacy_level, known.maker.as_str()), ("harness", "muse", "own", "limited", "meta"));
    let unknown = harness_runner(&extra(&[]), role::PROPOSER, "x", "../x", "m", credential::ACCOUNT);
    assert_eq!((unknown.harness, unknown.maker.as_str()), ("other", ""), "an unknown harness is never written to the record as given");
}
