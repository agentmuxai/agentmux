// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::storage::agents::test_agent_def;
use crate::backend::storage::AgentDefinition;

fn add(state: &AppState, id: &str, provider: &str, agent_type: &str) -> AgentDefinition {
    let mut def = test_agent_def(id, id, provider, agent_type, 0, "");
    state.mstore.agent_def_insert(&mut def).unwrap();
    def
}

fn selector(v: Value) -> Selector {
    parse(&v).unwrap()
}

fn ids(answer: &Value, list: &str) -> Vec<String> {
    answer[list].as_array().unwrap().iter().map(|a| a["id"].as_str().unwrap().to_string()).collect()
}

#[test]
fn a_selector_must_include_something_and_each_clause_must_say_something() {
    assert!(parse(&json!({})).unwrap_err().contains("no `include` clause"));
    assert!(parse(&json!({ "include": [{}] })).unwrap_err().contains("include clause 1"));
    assert!(parse(&json!({ "include": [{ "all": true }], "exclude": [{ "runtime": "vm" }] })).unwrap_err().contains("exclude clause 1"));
    assert!(parse(&json!({ "include": [{ "all": true }], "extra": 1 })).unwrap_err().contains("not understood"));
}

#[test]
fn account_and_group_are_refused_not_left_to_match_no_one() {
    for clause in [json!({ "account": "work" }), json!({ "group": "muse" })] {
        let e = parse(&json!({ "include": [clause] })).unwrap_err();
        assert!(e.contains("not read by this node yet"), "{e}");
    }
}

#[test]
fn a_reference_cannot_choose_who_is_picked() {
    let e = parse(&json!({ "include": [{ "provider": "{{trigger.who}}" }] })).unwrap_err();
    assert!(e.contains("fixed in the graph"), "{e}");
}

#[tokio::test]
async fn the_node_picks_what_the_selector_says_and_names_the_clause() {
    let state = crate::server::tests::test_state();
    add(&state, "sel-muse-a", "muse", "container");
    add(&state, "sel-muse-b", "muse", "host");
    add(&state, "sel-claude", "claude", "host");
    let s = selector(json!({ "include": [{ "provider": "muse" }], "exclude": [{ "ids": ["sel-muse-b"] }] }));
    let a = answer(&resolve(&state, &s, 0));
    assert_eq!(ids(&a, "agents"), ["sel-muse-a"]);
    assert_eq!(a["agents"][0]["matched_by"], 0);
    assert_eq!(a["agents"][0]["runtime"], "container");
    assert_eq!(a["count"], 1);
    assert_eq!(ids(&a, "excluded"), ["sel-muse-b"]);
    assert_eq!(a["excluded"][0]["excluded_by"], 0);
}

#[tokio::test]
async fn an_agent_that_is_not_running_is_stopped_and_one_made_later_is_picked_at_the_next_resolve() {
    let state = crate::server::tests::test_state();
    add(&state, "sel-later-a", "muse", "host");
    let s = selector(json!({ "include": [{ "provider": "muse", "state": "stopped" }] }));
    assert_eq!(ids(&answer(&resolve(&state, &s, 0)), "agents"), ["sel-later-a"]);
    add(&state, "sel-later-b", "muse", "host");
    assert_eq!(ids(&answer(&resolve(&state, &s, 0)), "agents"), ["sel-later-a", "sel-later-b"], "resolved when asked, not when saved");
    let running = selector(json!({ "include": [{ "provider": "muse", "state": "running" }] }));
    assert!(ids(&answer(&resolve(&state, &running, 0)), "agents").is_empty());
}

#[tokio::test]
async fn the_same_selector_picks_the_same_agents_as_the_dream_groups_do() {
    use crate::backend::memory::dream_groups::{parse_groups, place, Place};
    let state = crate::server::tests::test_state();
    let defs = [add(&state, "sel-same-a", "muse", "host"), add(&state, "sel-same-b", "claude", "container")];
    let raw = json!({ "include": [{ "provider": "muse" }, { "runtime": "container" }], "exclude": [{ "ids": ["sel-same-b"] }] });
    let groups = parse_groups(Some(&json!([{ "id": "g", "selector": raw }]))).unwrap();
    let picked = ids(&answer(&resolve(&state, &selector(raw), 0)), "agents");
    for def in &defs {
        let facts = super::super::dream_scope::facts_of(&state, &Default::default(), def);
        let in_group = matches!(place(&groups, &facts), Place::Group { .. });
        assert_eq!(picked.contains(&def.id), in_group, "{}", def.id);
    }
}

/// An agent on its harness's own sign-in has no route model; the node reads the one `Agents list` shows.
#[tokio::test]
async fn the_model_predicate_reads_the_model_an_agent_on_its_own_sign_in_runs() {
    let state = crate::server::tests::test_state();
    add(&state, "sel-own", "claude", "host");
    add(&state, "sel-none", "claude", "host");
    let mut pane = crate::backend::obj::Block { oid: "sel-own-pane".to_string(), ..Default::default() };
    pane.meta.insert("agentId".to_string(), json!("sel-own"));
    pane.meta.insert("agent:model".to_string(), json!("sonnet"));
    // The list finds a block that is in a tab, or one marked parked.
    pane.meta.insert(crate::persist_subscriber::parked::PARKED_META_KEY.to_string(), json!(true));
    state.mstore.insert(&mut pane).unwrap();
    let picked = |model: &str| ids(&answer(&resolve(&state, &selector(json!({ "include": [{ "model": model }] })), 0)), "agents");
    assert_eq!(picked("sonnet"), ["sel-own"]);
    assert_eq!(picked("!sonnet"), ["sel-none"]);
    // The dream groups read the same model.
    let dreamed = |id: &str| {
        let def = state.mstore.agent_def_get(id).unwrap().unwrap();
        super::super::dream_scope::facts_of(&state, &Default::default(), &def).model
    };
    assert_eq!((dreamed("sel-own"), dreamed("sel-none")), ("sonnet".to_string(), String::new()));
}
