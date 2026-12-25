// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::memory::dream_groups::Place;
use crate::backend::storage::agents::test_agent_def;
use serde_json::json;

fn add(state: &AppState, id: &str, provider: &str, agent_type: &str) -> AgentDefinition {
    let mut def = test_agent_def(id, id, provider, agent_type, 0, "");
    state.mstore.agent_def_insert(&mut def).unwrap();
    def
}

fn settings(pairs: &[(&str, Value)]) -> HashMap<String, Value> {
    pairs.iter().map(|(k, v)| (k.to_string(), v.clone())).collect()
}

#[tokio::test]
async fn facts_say_what_is_true_of_the_agent() {
    let state = crate::server::tests::test_state();
    let def = add(&state, "agent-scope-a", "muse", "container");
    let facts = facts_of(&state, &settings(&[(SETTING_NEVER, json!(["agent-scope-a"]))]), &def);
    assert_eq!(facts.id, "agent-scope-a");
    assert_eq!(facts.provider, "muse");
    assert!(facts.container);
    assert!(facts.never);
    assert_eq!(facts.host, state.hostname);
}

#[test]
fn the_agents_list_is_read_only_when_a_group_asks_about_models() {
    let groups = |selector: Value| parse_groups(Some(&json!([{ "id": "g", "selector": selector }]))).unwrap();
    assert!(!asks_model(&[]));
    assert!(!asks_model(&groups(json!({ "include": [{ "provider": "muse" }] }))));
    assert!(asks_model(&groups(json!({ "include": [{ "model": "haiku" }] }))));
    assert!(asks_model(&groups(json!({ "include": [{ "all": true }], "exclude": [{ "model": "haiku" }] }))));
}

#[tokio::test]
async fn with_no_groups_every_agent_may_be_dreamed_by_the_schedule() {
    let state = crate::server::tests::test_state();
    let def = add(&state, "agent-scope-b", "claude", "host");
    assert_eq!(place_in(&state, &settings(&[]), &def), Place::Implicit);
    assert_eq!(refusal_in(&state, &settings(&[]), &def), None);
}

#[tokio::test]
async fn an_agent_no_group_includes_is_refused_and_one_a_group_includes_is_not() {
    let state = crate::server::tests::test_state();
    let muse = add(&state, "agent-scope-c", "muse", "host");
    let claude = add(&state, "agent-scope-d", "claude", "host");
    let groups = json!([{ "id": "muse", "selector": { "include": [{ "provider": "muse" }] } }]);
    let s = settings(&[(SETTING_GROUPS, groups)]);
    assert_eq!(refusal_in(&state, &s, &muse), None);
    assert!(refusal_in(&state, &s, &claude).unwrap().contains("no dream group includes"));
}

#[tokio::test]
async fn an_agent_marked_never_is_refused_even_in_a_group() {
    let state = crate::server::tests::test_state();
    let def = add(&state, "agent-scope-e", "claude", "host");
    let s = settings(&[
        (SETTING_GROUPS, json!([{ "id": "all", "selector": { "include": [{ "all": true }] } }])),
        (SETTING_NEVER, json!(["agent-scope-e"])),
    ]);
    assert!(refusal_in(&state, &s, &def).unwrap().contains("never to dream"));
}

#[tokio::test]
async fn a_groups_setting_that_is_not_usable_leaves_every_agent_dreaming() {
    let state = crate::server::tests::test_state();
    let def = add(&state, "agent-scope-f", "claude", "host");
    let s = settings(&[(SETTING_GROUPS, json!([{ "id": "g", "selector": { "include": [] } }]))]);
    assert_eq!(refusal_in(&state, &s, &def), None);
}

#[tokio::test]
async fn a_group_may_name_an_agent_by_its_definition_id_or_its_slug() {
    let state = crate::server::tests::test_state();
    let mut def = test_agent_def("uid-scope-g", "Scope G", "claude", "host", 0, "");
    def.slug = "scope-g".into();
    state.mstore.agent_def_insert(&mut def).unwrap();
    for named in ["uid-scope-g", "scope-g"] {
        let groups = json!([{ "id": "named", "selector": { "include": [{ "ids": [named] }] } }]);
        assert_eq!(refusal_in(&state, &settings(&[(SETTING_GROUPS, groups)]), &def), None, "{named}");
    }
}
