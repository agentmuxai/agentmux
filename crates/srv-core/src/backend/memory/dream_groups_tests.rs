// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use serde_json::json;

fn agent(id: &str, provider: &str) -> Facts {
    Facts {
        id: id.to_string(),
        definition_id: id.to_string(),
        provider: provider.to_string(),
        container: false,
        seat: "worker docs".to_string(),
        model: String::new(),
        host: "box".to_string(),
        privacy: Privacy::Trusted,
        state: String::new(),
        account_id: String::new(),
        account_label: String::new(),
        groups: Vec::new(),
        never: false,
    }
}

fn clause(value: serde_json::Value) -> Clause {
    serde_json::from_value(value).unwrap()
}

fn group(id: &str, include: Vec<serde_json::Value>, exclude: Vec<serde_json::Value>) -> Group {
    Group {
        id: id.to_string(),
        name: String::new(),
        selector: Selector { include: include.into_iter().map(clause).collect(), exclude: exclude.into_iter().map(clause).collect() },
        proposers: Vec::new(),
        checkers: Vec::new(),
        mode: None,
        order: "fixed".to_string(),
    }
}

#[test]
fn a_clause_matches_only_when_every_predicate_that_is_set_holds() {
    let a = agent("a", "muse");
    assert!(clause(json!({ "provider": "MUSE" })).matches(&a));
    assert!(clause(json!({ "provider": "muse", "seat": "docs" })).matches(&a));
    assert!(!clause(json!({ "provider": "muse", "seat": "release" })).matches(&a));
    assert!(clause(json!({ "runtime": "native" })).matches(&a));
    assert!(!clause(json!({ "runtime": "container" })).matches(&a));
    assert!(clause(json!({ "host": "BOX" })).matches(&a));
    assert!(clause(json!({ "privacy": "trusted" })).matches(&a));
    assert!(!clause(json!({ "privacy": "private" })).matches(&a));
    assert!(clause(json!({ "ids": ["x", "a"] })).matches(&a));
    assert!(!clause(json!({ "ids": ["x"] })).matches(&a));
    assert!(clause(json!({ "all": true })).matches(&a));
}

#[test]
fn a_model_predicate_matches_part_of_the_model_and_a_bang_means_not() {
    let mut a = agent("a", "claude");
    a.model = "meta/muse-ember-1.1".to_string();
    assert!(clause(json!({ "model": "ember" })).matches(&a));
    assert!(!clause(json!({ "model": "sonnet" })).matches(&a));
    assert!(clause(json!({ "model": "!sonnet" })).matches(&a));
    assert!(!clause(json!({ "model": "!ember" })).matches(&a));
    // An agent whose model is not known is not shown to be that model, so `!` keeps it and a plain match does not.
    let unknown = agent("b", "claude");
    assert!(clause(json!({ "model": "!ember" })).matches(&unknown));
    assert!(!clause(json!({ "model": "ember" })).matches(&unknown));
}

#[test]
fn an_empty_clause_matches_nothing_and_is_refused() {
    let empty = Clause::default();
    assert!(!empty.matches(&agent("a", "claude")));
    assert!(empty.validate().unwrap_err().contains("names nothing"));
}

#[test]
fn an_exclude_clause_removes_an_agent_the_include_clauses_matched() {
    let g = group("g", vec![json!({ "provider": "muse" })], vec![json!({ "ids": ["a"] })]);
    assert_eq!(g.selector.specificity_for(&agent("a", "muse")), None);
    assert_eq!(g.selector.specificity_for(&agent("b", "muse")), Some(2));
    assert_eq!(g.selector.specificity_for(&agent("c", "claude")), None);
}

#[test]
fn include_clauses_are_united_and_the_most_specific_one_that_matches_counts() {
    let g = group("g", vec![json!({ "all": true }), json!({ "ids": ["a"] })], vec![]);
    assert_eq!(g.selector.specificity_for(&agent("a", "claude")), Some(3));
    assert_eq!(g.selector.specificity_for(&agent("b", "claude")), Some(1));
}

#[test]
fn no_groups_means_every_agent_dreams_as_before() {
    assert_eq!(place(&[], &agent("a", "claude")), Place::Implicit);
    assert!(Place::Implicit.dreams());
}

#[test]
fn an_agent_no_group_includes_dreams_under_none() {
    let groups = vec![group("muse", vec![json!({ "provider": "muse" })], vec![])];
    assert_eq!(place(&groups, &agent("a", "claude")), Place::Outside);
    assert!(!Place::Outside.dreams());
}

#[test]
fn the_more_specific_group_wins_and_the_other_is_named() {
    let groups = vec![group("all", vec![json!({ "all": true })], vec![]), group("muse", vec![json!({ "provider": "muse" })], vec![])];
    assert_eq!(place(&groups, &agent("a", "muse")), Place::Group { id: "muse".to_string(), also: vec!["all".to_string()] });
    assert_eq!(place(&groups, &agent("b", "claude")), Place::Group { id: "all".to_string(), also: vec![] });
}

#[test]
fn an_explicit_id_beats_any_other_predicate() {
    let groups = vec![group("provider", vec![json!({ "provider": "muse" })], vec![]), group("named", vec![json!({ "ids": ["a"] })], vec![])];
    assert_eq!(place(&groups, &agent("a", "muse")), Place::Group { id: "named".to_string(), also: vec!["provider".to_string()] });
}

#[test]
fn a_tie_goes_to_the_group_listed_first() {
    let groups = vec![group("first", vec![json!({ "provider": "muse" })], vec![]), group("second", vec![json!({ "seat": "docs" })], vec![])];
    assert_eq!(place(&groups, &agent("a", "muse")), Place::Group { id: "first".to_string(), also: vec!["second".to_string()] });
    let reversed = vec![groups[1].clone(), groups[0].clone()];
    assert_eq!(place(&reversed, &agent("a", "muse")), Place::Group { id: "second".to_string(), also: vec!["first".to_string()] });
}

#[test]
fn a_group_that_excludes_an_agent_does_not_win_it_and_is_not_named() {
    let groups = vec![group("a", vec![json!({ "all": true })], vec![json!({ "ids": ["x"] })]), group("b", vec![json!({ "ids": ["x"] })], vec![])];
    assert_eq!(place(&groups, &agent("x", "claude")), Place::Group { id: "b".to_string(), also: vec![] });
}

#[test]
fn an_agent_marked_never_dreams_under_no_group_even_with_none_set() {
    let mut a = agent("a", "claude");
    a.never = true;
    assert_eq!(place(&[], &a), Place::Never);
    assert_eq!(place(&[group("all", vec![json!({ "all": true })], vec![])], &a), Place::Never);
    assert!(!Place::Never.dreams());
}

#[test]
fn no_setting_and_null_are_no_groups_and_a_list_is_read_in_order() {
    assert_eq!(parse_groups(None).unwrap(), vec![]);
    assert_eq!(parse_groups(Some(&serde_json::Value::Null)).unwrap(), vec![]);
    let value = json!([
        { "id": "one", "name": "Muse agents", "selector": { "include": [{ "provider": "muse" }] } },
        { "id": "two", "selector": { "include": [{ "all": true }], "exclude": [{ "ids": ["a"] }] } }
    ]);
    let groups = parse_groups(Some(&value)).unwrap();
    assert_eq!(groups.iter().map(|g| g.id.as_str()).collect::<Vec<_>>(), ["one", "two"]);
    assert_eq!(groups[0].name, "Muse agents");
}

#[test]
fn a_value_that_is_not_usable_is_refused_whole_with_the_reason() {
    let refused = |value: serde_json::Value| parse_groups(Some(&value)).unwrap_err();
    assert!(refused(json!("all")).contains("dreams:groups"));
    assert!(refused(json!([{ "id": "g", "selector": { "include": [{ "color": "red" }] } }])).contains("color"));
    assert!(refused(json!([{ "id": "g", "selector": { "include": [] } }])).contains("includes no agents"));
    assert!(refused(json!([{ "id": "g", "selector": { "include": [{}] } }])).contains("names nothing"));
    assert!(refused(json!([{ "id": "", "selector": { "include": [{ "all": true }] } }])).contains("no id"));
    assert!(refused(json!([
        { "id": "g", "selector": { "include": [{ "all": true }] } },
        { "id": "g", "selector": { "include": [{ "all": true }] } }
    ]))
    .contains("two groups"));
    assert!(refused(json!([{ "id": "g", "selector": { "include": [{ "privacy": "secret" }] } }])).contains("private, trusted or limited"));
    assert!(refused(json!([{ "id": "g", "selector": { "include": [{ "runtime": "vm" }] } }])).contains("native or container"));
    assert!(refused(json!([{ "id": "g", "selector": { "include": [{ "ids": [" "] }] } }])).contains("blank id"));
    assert!(refused(json!([{ "id": "g", "selector": { "include": [{ "model": "!" }] } }])).contains("blank after"));
    assert!(refused(json!([{ "id": "g", "selector": { "include": [{ "model": " ! " }] } }])).contains("blank after"));
}

#[test]
fn the_never_list_keeps_only_non_blank_strings() {
    assert_eq!(never_ids(Some(&json!(["a", " b ", "", 3, null]))), ["a", "b"]);
    assert!(never_ids(Some(&json!("a"))).is_empty());
    assert!(never_ids(None).is_empty());
}

#[test]
fn a_group_survives_a_round_trip_through_json() {
    let g = group("g", vec![json!({ "provider": "muse", "ids": ["a"] })], vec![json!({ "seat": "release" })]);
    let back: Group = serde_json::from_value(serde_json::to_value(&g).unwrap()).unwrap();
    assert_eq!(back, g);
}

#[test]
fn a_group_clause_that_asks_about_state_account_or_group_is_refused_because_dreams_do_not_read_them_yet() {
    for predicate in [json!({ "state": "running" }), json!({ "account": "a" }), json!({ "group": "g" })] {
        let value = json!([{ "id": "g1", "selector": { "include": [predicate] } }]);
        let err = parse_groups(Some(&value)).unwrap_err();
        assert!(err.contains("not read for dream groups yet"), "{err}");
    }
}
