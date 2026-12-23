// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use serde_json::json;

fn agent() -> Facts {
    Facts {
        id: "a1".into(),
        definition_id: "def-a1".into(),
        provider: "muse".into(),
        container: true,
        seat: "worker docs".into(),
        model: "muse-ember".into(),
        host: "box".into(),
        privacy: Privacy::Limited,
        state: "running".into(),
        account_id: "acct-77".into(),
        account_label: "Team plan".into(),
        groups: vec!["Docs".into(), "night".into()],
        never: false,
    }
}

fn clause(v: serde_json::Value) -> Clause {
    serde_json::from_value(v).unwrap()
}

fn selector(include: Vec<serde_json::Value>, exclude: Vec<serde_json::Value>) -> Selector {
    Selector { include: include.into_iter().map(clause).collect(), exclude: exclude.into_iter().map(clause).collect() }
}

#[test]
fn state_account_and_group_are_predicates_of_a_clause() {
    let a = agent();
    assert!(clause(json!({ "state": "RUNNING" })).matches(&a));
    assert!(!clause(json!({ "state": "stopped" })).matches(&a));
    assert!(clause(json!({ "account": "acct" })).matches(&a), "part of the stable id");
    assert!(clause(json!({ "account": "team" })).matches(&a), "or of the label, in any case");
    assert!(!clause(json!({ "account": "other" })).matches(&a));
    assert!(clause(json!({ "group": "docs" })).matches(&a), "a group is named whole, in any case");
    assert!(!clause(json!({ "group": "doc" })).matches(&a), "not by a part of its name");
    let none = Facts { account_id: String::new(), account_label: String::new(), groups: Vec::new(), ..a };
    assert!(!clause(json!({ "account": "acct" })).matches(&none) && !clause(json!({ "group": "docs" })).matches(&none));
}

#[test]
fn an_agent_has_to_meet_every_predicate_of_a_clause_new_ones_included() {
    let a = agent();
    assert!(clause(json!({ "provider": "muse", "state": "running", "group": "night" })).matches(&a));
    assert!(!clause(json!({ "provider": "muse", "state": "stopped", "group": "night" })).matches(&a));
}

#[test]
fn a_clause_with_a_bad_state_or_a_blank_account_or_group_is_refused() {
    assert!(clause(json!({ "state": "asleep" })).validate().unwrap_err().contains("running or stopped"));
    assert!(clause(json!({ "account": " " })).validate().unwrap_err().contains("account"));
    assert!(clause(json!({ "group": "" })).validate().unwrap_err().contains("group"));
    assert!(clause(json!({ "state": "stopped" })).validate().is_ok());
}

#[test]
fn only_the_live_predicates_need_live_facts() {
    assert!(clause(json!({ "state": "running" })).needs_live_facts());
    assert!(clause(json!({ "account": "a" })).needs_live_facts());
    assert!(clause(json!({ "group": "g" })).needs_live_facts());
    assert!(!clause(json!({ "provider": "muse", "model": "x", "seat": "s", "runtime": "native", "host": "h", "privacy": "private", "ids": ["a"] })).needs_live_facts());
}

#[test]
fn a_live_predicate_ranks_a_clause_as_specific_as_any_other_predicate() {
    assert_eq!(clause(json!({ "group": "docs" })).specificity(), 2);
    assert_eq!(clause(json!({ "all": true })).specificity(), 1);
    assert_eq!(clause(json!({ "ids": ["a1"], "state": "running" })).specificity(), 3);
}

#[test]
fn decide_names_the_clause_that_put_an_agent_in_or_out() {
    let a = agent();
    let s = selector(vec![json!({ "provider": "claude" }), json!({ "provider": "muse" })], vec![json!({ "ids": ["zz"] }), json!({ "runtime": "container" })]);
    assert_eq!(s.decide(&a), Decision::Excluded { clause: 1 }, "the include is clause 1, the exclude that removed it is clause 1");
    let kept = selector(vec![json!({ "provider": "claude" }), json!({ "provider": "muse" })], vec![json!({ "ids": ["zz"] })]);
    assert_eq!(kept.decide(&a), Decision::Included { clause: 1 });
    let outside = selector(vec![json!({ "provider": "claude" })], vec![]);
    assert_eq!(outside.decide(&a), Decision::Outside);
}

#[test]
fn decide_agrees_with_specificity_for_who_is_selected() {
    let a = agent();
    for s in [
        selector(vec![json!({ "provider": "muse" })], vec![]),
        selector(vec![json!({ "provider": "muse" })], vec![json!({ "host": "box" })]),
        selector(vec![json!({ "provider": "claude" })], vec![]),
    ] {
        assert_eq!(matches!(s.decide(&a), Decision::Included { .. }), s.specificity_for(&a).is_some());
    }
}

#[test]
fn ids_name_an_agent_by_its_id_or_its_definition_id() {
    let a = agent();
    for id in ["a1", "def-a1"] {
        assert!(clause(json!({ "ids": [id] })).matches(&a), "{id}");
    }
    assert!(!clause(json!({ "ids": ["a2"] })).matches(&a));
}
