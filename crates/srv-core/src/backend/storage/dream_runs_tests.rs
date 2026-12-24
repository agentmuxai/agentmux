// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::storage::dreams::{memory_kind, trigger, Dream};

const NOW: i64 = 1_800_000_000_000;

fn store(dir: &tempfile::TempDir) -> Store {
    Store::open_identity_store(&dir.path().join("identity-store.db")).unwrap()
}

fn run(id: &str, dream: &str, attempt: u32, role: &str, at: i64) -> DreamRun {
    DreamRun {
        id: id.into(),
        dream_id: dream.into(),
        attempt,
        role: role.into(),
        runner_id: "claude-cli".into(),
        kind: kind::HARNESS.into(),
        harness: "claude".into(),
        route: String::new(),
        asked_model: String::new(),
        model: "claude-sonnet-5-5".into(),
        maker: "anthropic".into(),
        credential_kind: credential::OWN.into(),
        account_stable_id: "acct-1".into(),
        vault_label: String::new(),
        privacy_level: "trusted".into(),
        outcome: outcome::OK.into(),
        reason: String::new(),
        input_tokens: 90_000,
        output_tokens: 700,
        cost_usd: 0.0,
        cost_known: false,
        quota_before_pct: None,
        quota_after_pct: None,
        started_at_ms: at,
        ended_at_ms: at + 50_000,
        verdict: String::new(),
    }
}

#[test]
fn a_run_is_kept_whole_and_read_back_in_order() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(&dir);
    let mut first = run("r1", "d1", 1, role::PROPOSER, NOW);
    first.outcome = outcome::SKIPPED.into();
    first.reason = "the account is at its usage limit".into();
    first.quota_before_pct = Some(106.0);
    let mut second = run("r2", "d1", 2, role::PROPOSER, NOW + 1_000);
    second.kind = kind::ROUTE.into();
    second.route = "bedrock".into();
    second.credential_kind = credential::VAULT.into();
    second.vault_label = "bedrock route key".into();
    second.cost_usd = 0.04;
    second.cost_known = true;
    let checker = run("r3", "d1", 2, role::CHECKER, NOW + 60_000);
    for r in [&second, &checker, &first] {
        s.dream_run_insert(r).unwrap();
    }
    let got = s.dream_runs_of("d1").unwrap();
    assert_eq!(got.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), ["r1", "r2", "r3"], "in the order they ran");
    assert_eq!(got[0], first);
    assert_eq!(got[1], second);
    assert!(s.dream_runs_of("another").unwrap().is_empty());
}

#[test]
fn the_runs_can_be_listed_by_agent_runner_outcome_and_time() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(&dir);
    s.dream_insert(&Dream::queued("d1", memory_kind::PERSONAL, "agent-a", trigger::NIGHTLY, NOW)).unwrap();
    s.dream_insert(&Dream::queued("d2", memory_kind::PERSONAL, "agent-b", trigger::NIGHTLY, NOW)).unwrap();
    let mut failed = run("r1", "d1", 1, role::PROPOSER, NOW);
    failed.outcome = outcome::FAILED.into();
    let mut muse = run("r2", "d2", 1, role::PROPOSER, NOW + 10);
    muse.runner_id = "muse-own".into();
    muse.model = "muse-ember-1.1".into();
    for r in [&failed, &muse, &run("r3", "d1", 1, role::CHECKER, NOW + 20)] {
        s.dream_run_insert(r).unwrap();
    }
    let ids = |f: RunFilter<'_>| s.dream_runs_list(&f, 10).unwrap().into_iter().map(|r| r.id).collect::<Vec<_>>();
    assert_eq!(ids(RunFilter::default()), ["r3", "r2", "r1"], "newest first");
    assert_eq!(ids(RunFilter { agent_id: Some("agent-a"), ..Default::default() }), ["r3", "r1"]);
    assert_eq!(ids(RunFilter { runner: Some("muse-own"), ..Default::default() }), ["r2"]);
    assert_eq!(ids(RunFilter { runner: Some("muse-ember-1.1"), ..Default::default() }), ["r2"], "or by model");
    assert_eq!(ids(RunFilter { outcome: Some(outcome::FAILED), ..Default::default() }), ["r1"]);
    assert_eq!(ids(RunFilter { since_ms: Some(NOW + 15), ..Default::default() }), ["r3"]);
    assert_eq!(s.dream_runs_list(&RunFilter::default(), 2).unwrap().len(), 2);
}

#[test]
fn a_checkers_verdict_is_set_on_its_runs_only() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(&dir);
    s.dream_run_insert(&run("r1", "d1", 1, role::PROPOSER, NOW)).unwrap();
    s.dream_run_insert(&run("r2", "d1", 1, role::CHECKER, NOW + 1)).unwrap();
    assert_eq!(s.dream_runs_set_verdict("d1", "{\"agreed\":3,\"refused\":1,\"unchecked\":0}").unwrap(), 1);
    let got = s.dream_runs_of("d1").unwrap();
    assert_eq!(got[0].verdict, "");
    assert!(got[1].verdict.contains("\"agreed\":3"));
}

#[test]
fn only_known_prices_count_toward_the_spend_and_only_since_the_cut() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(&dir);
    let mut priced = run("r1", "d1", 1, role::PROPOSER, NOW);
    priced.cost_usd = 0.25;
    priced.cost_known = true;
    let mut plan = run("r2", "d1", 2, role::PROPOSER, NOW + 1);
    plan.cost_usd = 9.0;
    let mut old = run("r3", "d2", 1, role::PROPOSER, NOW - 10_000);
    old.cost_usd = 1.0;
    old.cost_known = true;
    for r in [&priced, &plan, &old] {
        s.dream_run_insert(r).unwrap();
    }
    assert_eq!(s.dream_runs_spent_micro_usd(NOW - 1).unwrap(), 250_000);
    assert_eq!(s.dream_runs_spent_micro_usd(NOW - 20_000).unwrap(), 1_250_000);
}

/// A row names a credential by kind and label or id; there is no column a value could go in.
#[test]
fn no_column_holds_a_credential_value() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(&dir);
    let conn = s.conn.lock().unwrap();
    let mut stmt = conn.prepare("SELECT name FROM pragma_table_info('db_dream_runs')").unwrap();
    let names: Vec<String> = stmt.query_map([], |r| r.get(0)).unwrap().collect::<Result<_, _>>().unwrap();
    for n in &names {
        assert!(!["key", "secret", "token", "password", "api_key", "value"].contains(&n.as_str()), "{n}");
    }
    assert!(names.contains(&"vault_label".to_string()) && names.contains(&"account_stable_id".to_string()));
}
