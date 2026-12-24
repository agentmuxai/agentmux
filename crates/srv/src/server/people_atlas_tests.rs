// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::rpc_types::{RpcContext, RpcMessage};
use crate::backend::storage::people::PersonRow;
use crate::server::tests::test_state;
use serde_json::json;
use std::time::Duration;

const SAM: &str = "acct:4f2a9c";
const KIT: &str = "loc:77aa10";

fn store_with_people() -> AppState {
    let state = test_state();
    for (id, name) in [(SAM, "Sam"), (KIT, "Kit")] {
        state.work_store.people_person_upsert(&PersonRow { person_id: id.into(), name: name.into(), sources: vec!["lan".into()], ..Default::default() }, 100).unwrap();
    }
    state
}

fn grant(state: &AppState, who: &str, r: &str) {
    state.work_store.people_grant(who, "atlas", r, "read", "operator", "", 1_000).unwrap();
}

fn host(key: &str) -> SharedAtlasHost {
    SharedAtlasHost { r#ref: format!("host:{key}"), title: key.into(), platform: None, stale: false }
}

fn agent(key: &str, uid: Option<&str>, host_key: &str) -> SharedAtlasAgent {
    SharedAtlasAgent { r#ref: uid.map(|u| format!("agent:{u}")), key: key.into(), name: key.into(), state: "working".into(), host: format!("host:{host_key}") }
}

fn edge(from: &str, to: &str) -> SharedAtlasEdge {
    SharedAtlasEdge { from: from.into(), to: to.into(), kind: "lead".into() }
}

/// Two hosts; `a` leads `b` (same host), `b` leads `c` (other host), and `r` is another computer's agent.
fn map() -> SharedAtlas {
    SharedAtlas {
        hosts: vec![host("local"), host("starpower")],
        agents: vec![agent("a", Some("ua"), "local"), agent("b", Some("ub"), "local"), agent("c", Some("uc"), "starpower"), agent("r", None, "starpower")],
        edges: vec![edge("a", "b"), edge("b", "c")],
    }
}

fn names(a: &SharedAtlas) -> Vec<&str> {
    a.agents.iter().map(|g| g.key.as_str()).collect()
}

#[tokio::test]
async fn a_person_with_no_grant_sees_an_empty_map() {
    let state = store_with_people();
    let seen = view(&state.work_store, SAM, &map());
    assert!(seen.hosts.is_empty() && seen.agents.is_empty() && seen.edges.is_empty());
}

#[tokio::test]
async fn a_person_who_is_not_one_of_your_people_sees_nothing_even_with_a_row() {
    let state = store_with_people();
    grant(&state, SAM, "*");
    let seen = view(&state.work_store, "acct:unknown1", &map());
    assert!(seen.agents.is_empty());
}

#[tokio::test]
async fn the_whole_map_grant_shows_everything_and_only_to_that_person() {
    let state = store_with_people();
    grant(&state, SAM, ATLAS_ALL);
    assert_eq!(view(&state.work_store, SAM, &map()), map());
    assert!(view(&state.work_store, KIT, &map()).agents.is_empty(), "a grant to one person is not a grant to another");
}

#[tokio::test]
async fn a_host_grant_shows_that_host_and_all_its_agents_and_lines_inside_the_view() {
    let state = store_with_people();
    grant(&state, SAM, "host:local");
    let seen = view(&state.work_store, SAM, &map());
    assert_eq!(names(&seen), ["a", "b"]);
    assert_eq!(seen.hosts.iter().map(|h| h.r#ref.as_str()).collect::<Vec<_>>(), ["host:local"]);
    assert_eq!(seen.edges, vec![edge("a", "b")], "the line to c is dropped: its far end is hidden");
}

#[tokio::test]
async fn an_agent_grant_shows_that_agent_and_its_host_but_no_other_agent_of_it() {
    let state = store_with_people();
    grant(&state, SAM, "agent:uc");
    let seen = view(&state.work_store, SAM, &map());
    assert_eq!(names(&seen), ["c"]);
    assert_eq!(seen.hosts.len(), 1);
    assert_eq!(seen.hosts[0].r#ref, "host:starpower");
    assert!(seen.edges.is_empty());
}

#[tokio::test]
async fn an_agent_of_another_computer_has_no_ref_so_only_the_whole_map_or_its_host_shows_it() {
    let state = store_with_people();
    grant(&state, SAM, "agent:uc");
    assert!(!names(&view(&state.work_store, SAM, &map())).contains(&"r"));
    grant(&state, SAM, "host:starpower");
    assert!(names(&view(&state.work_store, SAM, &map())).contains(&"r"));
}

#[tokio::test]
async fn a_revoke_shows_on_the_next_view() {
    let state = store_with_people();
    grant(&state, SAM, ATLAS_ALL);
    assert!(!view(&state.work_store, SAM, &map()).agents.is_empty());
    state.work_store.people_revoke(SAM, "atlas", ATLAS_ALL, 2_000).unwrap();
    assert!(view(&state.work_store, SAM, &map()).agents.is_empty());
}

#[tokio::test]
async fn a_grant_of_another_kind_does_not_show_the_map() {
    let state = store_with_people();
    state.work_store.people_grant(SAM, "kanban_board", "board-a", "read", "operator", "", 1_000).unwrap();
    state.work_store.people_grant(SAM, "audit_agents", "agent:ua", "read", "operator", "", 1_000).unwrap();
    assert!(view(&state.work_store, SAM, &map()).agents.is_empty());
}

#[tokio::test]
async fn what_is_kept_is_bounded_and_whole() {
    let mut m = map();
    m.agents.push(agent("lost", Some("ux"), "gone"));
    m.agents.push(SharedAtlasAgent { state: "fuming".into(), ..agent("odd", Some("uo"), "local") });
    m.agents.push(agent("bad", Some(""), "local"));
    m.hosts.push(SharedAtlasHost { r#ref: "elsewhere".into(), ..host("x") });
    m.edges.push(edge("a", "nobody"));
    m.agents[0].name = "n".repeat(1000);
    let kept = sanitize(m);
    assert_eq!(kept.hosts.len(), 2, "a host with no host: ref is dropped");
    assert_eq!(names(&kept), ["a", "b", "c", "r", "odd"], "an agent on an unknown host or with an empty ref is dropped");
    assert_eq!(kept.agents.iter().find(|g| g.key == "odd").unwrap().state, "idle");
    assert_eq!(kept.agents[0].name.chars().count(), MAX_TEXT);
    assert_eq!(kept.edges.len(), 2, "a line to an agent that is not there is dropped");
}

#[tokio::test]
async fn only_the_window_reports_the_map_and_a_person_sees_it_through_the_check() {
    let state = store_with_people();
    grant(&state, SAM, "host:local");
    let (engine, mut rx) = WshRpcEngine::new();
    register(&engine, &state);
    for (ctx, refused) in [(RpcContext { agent_id: "posa".to_string(), ..Default::default() }, true), (RpcContext::default(), true), (RpcContext::operator_for_tests(), false)] {
        engine.set_rpc_context(ctx);
        let data = json!({ "atlas": serde_json::to_value(map()).unwrap() });
        engine.handle_message(RpcMessage { command: COMMAND_PEOPLE_ATLAS_PUBLISH.to_string(), reqid: "r".to_string(), data: Some(data), ..Default::default() });
        let resp = tokio::time::timeout(Duration::from_secs(10), rx.recv()).await.unwrap().unwrap();
        assert_eq!(!resp.error.is_empty(), refused, "{}", resp.error);
    }
    let seen = shared_map(&state.work_store, SAM).expect("reported");
    assert_eq!(names(&seen.atlas), ["a", "b"]);
    assert!(seen.as_of_ms > 0);
    assert!(shared_map(&state.work_store, KIT).unwrap().atlas.agents.is_empty());
}

/// A window that reports the further-lead line is believed; any kind it makes up is a plain reports-to line.
#[test]
fn the_kinds_of_line_are_the_three_the_map_draws_and_any_other_is_a_reports_to_line() {
    let kinds = |kinds: &[&str]| {
        let mut m = map();
        m.edges = kinds.iter().map(|k| SharedAtlasEdge { kind: (*k).into(), ..edge("a", "b") }).collect();
        sanitize(m).edges.into_iter().map(|e| e.kind).collect::<Vec<_>>()
    };
    assert_eq!(kinds(&["lead", "spawned", "also_lead", "dotted", ""]), ["lead", "spawned", "also_lead", "lead", "lead"]);
}
