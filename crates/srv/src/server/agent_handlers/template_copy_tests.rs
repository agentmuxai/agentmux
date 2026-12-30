// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `copy_definition` called directly: a new agent and a fork built from a source, what each takes from it and what it
//! refuses. The fork names and the account links are covered in `template.rs`.

use super::template::copy_definition;
use crate::backend::storage::agents::test_agent_def;
use crate::backend::storage::{AgentContent, AgentDefinition, AgentSkill};
use crate::server::tests::test_state;
use crate::server::AppState;

/// A user-owned source agent with settings a copy either keeps or resets.
fn source(state: &AppState, name: &str) -> AgentDefinition {
    let mut def = test_agent_def(&format!("src-{}", uuid::Uuid::new_v4()), name, "claude", "container", 1, "http://vendor.example");
    def.icon = "icon-s".into();
    def.shell = "zsh".into();
    def.provider_flags = "--model haiku".into();
    def.auto_start = 1;
    def.restart_on_crash = 1;
    def.idle_timeout_minutes = 15;
    def.working_directory = "/somewhere".into();
    def.container_image = "agentmux/test:1".into();
    state.mstore.agent_def_insert(&mut def).unwrap();
    state.mstore.agent_def_list().unwrap().into_iter().find(|a| a.id == def.id).unwrap()
}

fn copy(state: &AppState, source_id: &str, label: &str, as_fork: bool) -> Result<AgentDefinition, String> {
    copy_definition(&state.mstore, &state.id_store, &state.identity_store, source_id, label, as_fork)
}

fn names(state: &AppState) -> Vec<String> {
    state.mstore.agent_def_list().unwrap().into_iter().map(|a| a.name).collect()
}

#[tokio::test]
async fn a_new_agent_needs_a_name_and_is_not_among_its_sources_forks() {
    let state = test_state();
    let src = source(&state, "Copy Source");

    let err = copy(&state, &src.id, "   ", false).unwrap_err();
    assert!(err.contains("needs a name"), "{err}");

    let made = copy(&state, &src.id, "Helper Agent", false).unwrap();
    assert_eq!((made.name.as_str(), made.parent_id.as_str(), made.branch_label.as_str()), ("Helper Agent", "", ""));
    assert!(!made.slug.is_empty() && made.slug != src.slug, "its slug comes from its own name");
    assert_eq!(made.is_seeded, 0);
}

#[tokio::test]
async fn a_copy_keeps_the_sources_settings_and_resets_the_ones_a_person_opts_into() {
    let state = test_state();
    let src = source(&state, "Settings Source");

    let made = copy(&state, &src.id, "Settings Copy", false).unwrap();

    assert_ne!(made.id, src.id);
    assert_eq!((made.icon.as_str(), made.shell.as_str(), made.provider_flags.as_str()), ("icon-s", "zsh", "--model haiku"));
    assert_eq!((made.restart_on_crash, made.idle_timeout_minutes), (1, 15));
    assert_eq!((made.agent_type.as_str(), made.container_image.as_str()), (src.agent_type.as_str(), "agentmux/test:1"));
    assert_eq!(made.model_vendor_base_url, "http://vendor.example");
    assert_eq!(made.auto_start, 0, "auto-start is opted into, not inherited");
    assert_eq!(made.working_directory, "", "the working directory is resolved again at launch");
    assert!(made.seat.is_none() && made.memory_id.is_empty() && made.agent_bus_id.is_empty());
    assert_eq!((made.use_ambient_login, made.user_hidden), (0, 0));
}

#[tokio::test]
async fn a_copy_takes_the_sources_content_and_skills_but_not_what_only_srv_writes() {
    let state = test_state();
    let src = source(&state, "Content Source");
    let set = |content_type: &str, content: &str| {
        state
            .mstore
            .agent_content_set(&AgentContent { agent_id: src.id.clone(), content_type: content_type.into(), content: content.into(), updated_at: 1 })
            .unwrap()
    };
    set("instructions", "Be concise.");
    set(crate::server::app_api::agent_spawn::WORKER_OF_CONTENT, r#"{"agent":"Some Leader","id":"leader-id"}"#);
    state
        .mstore
        .agent_skill_insert(&AgentSkill {
            id: "skill-src".into(),
            agent_id: src.id.clone(),
            name: "deploy".into(),
            trigger: "on deploy".into(),
            skill_type: "prompt".into(),
            description: "Runs the checklist".into(),
            content: "1. Test".into(),
            created_at: 1,
        })
        .unwrap();

    let made = copy(&state, &src.id, "Content Copy", false).unwrap();

    let content = state.mstore.agent_content_get_all(&made.id).unwrap();
    assert_eq!(content.iter().map(|c| c.content_type.as_str()).collect::<Vec<_>>(), vec!["instructions"], "a worker mark stays with the source");
    assert_eq!(content[0].content, "Be concise.");
    let skills = state.mstore.agent_skill_list(&made.id).unwrap();
    assert_eq!(skills.len(), 1);
    assert_eq!((skills[0].name.as_str(), skills[0].content.as_str(), skills[0].agent_id.as_str()), ("deploy", "1. Test", made.id.as_str()));
    assert_ne!(skills[0].id, "skill-src", "the skill is a row of its own");
}

#[tokio::test]
async fn a_copy_under_a_name_another_agent_has_is_refused_and_makes_nothing() {
    let state = test_state();
    let src = source(&state, "Taken Source");
    let before = names(&state);

    let err = copy(&state, &src.id, "Taken Source", false).unwrap_err();

    assert!(err.contains("already exists"), "{err}");
    assert_eq!(names(&state), before);
}

#[tokio::test]
async fn a_copy_of_an_agent_that_does_not_exist_is_refused() {
    let state = test_state();

    let err = copy(&state, "no-such-source", "Whatever", true).unwrap_err();

    assert!(err.contains("source not found: no-such-source"), "{err}");
}

#[tokio::test]
async fn a_fork_records_its_lineage_under_the_label_it_was_given() {
    let state = test_state();
    let src = source(&state, "Lineage Source");

    let fork = copy(&state, &src.id, "Lineage Fork", true).unwrap();

    assert_eq!((fork.parent_id.as_str(), fork.branch_label.as_str(), fork.name.as_str()), (src.id.as_str(), "Lineage Fork", "Lineage Fork"));
    assert_eq!(fork.auto_start, 0);
}

/// A source with a bundle, a catalog and a private skill, a catalog skill it opted out of, and a catalog and a
/// private connector.
fn linked_source(state: &AppState, name: &str) -> AgentDefinition {
    use crate::backend::storage::{mcp_servers::McpServer, skills::Skill};
    let src = source(state, name);
    state.mstore.agent_bundles_set(&src.id, &["b2".into(), "b1".into()]).unwrap();
    let skill = |id: &str, is_global: bool| Skill {
        id: id.into(),
        name: format!("Skill {id}"),
        trigger: String::new(),
        skill_type: "agent-skill".into(),
        description: "d".into(),
        content: "c".into(),
        is_global,
        created_at: 1,
        updated_at: 1,
    };
    for id in ["cat-skill", "off-skill"] {
        state.identity_store.skill_upsert_unique_global(&skill(id, true)).unwrap();
    }
    state.mstore.skill_bind(&state.identity_store, &src.id, "cat-skill").unwrap();
    state.identity_store.skill_optout_put("off-skill", &src.id, true).unwrap();
    state.mstore.skill_upsert_unique(&state.identity_store, &src.id, &skill("own-skill", false), true).unwrap();
    let server = |id: &str, is_global: bool| McpServer {
        id: id.into(),
        name: format!("Server {id}"),
        transport: "stdio".into(),
        config: r#"{"command":"x"}"#.into(),
        is_global,
        created_at: 1,
        updated_at: 1,
    };
    state.identity_store.mcp_server_upsert_unique_global(&server("cat-mcp", true), "operator").unwrap();
    state.mstore.mcp_server_bind(&state.identity_store, &src.id, "cat-mcp", "operator", 1).unwrap();
    state.mstore.mcp_server_upsert_unique(&state.identity_store, &src.id, &server("own-mcp", false), true, "agent:someone").unwrap();
    src
}

/// The names and ids of the skills bound to `agent_id`, by name.
fn bound_skills(state: &AppState, agent_id: &str) -> Vec<(String, String)> {
    let mut out: Vec<_> = state
        .mstore
        .skill_list(&state.identity_store, agent_id)
        .unwrap()
        .into_iter()
        .filter(|i| i.bound_to_agent)
        .map(|i| (i.skill.name, i.skill.id))
        .collect();
    out.sort();
    out
}

#[tokio::test]
async fn a_fork_has_its_sources_bundles_skills_and_connectors() {
    let state = test_state();
    let src = linked_source(&state, "Linked Source");

    let fork = copy(&state, &src.id, "Linked Fork", true).unwrap();

    assert_eq!(state.mstore.agent_bundle_ids(&fork.id).unwrap(), ["b2", "b1"], "in the same order");
    let skills = bound_skills(&state, &fork.id);
    assert_eq!(skills.iter().map(|s| s.0.as_str()).collect::<Vec<_>>(), ["Skill cat-skill", "Skill own-skill"]);
    assert_eq!(skills[0].1, "cat-skill", "a catalog skill is the same one");
    assert_ne!(skills[1].1, "own-skill", "a private one is the fork's own");
    assert!(state.identity_store.skill_optout_set_all().unwrap().contains(&("off-skill".to_string(), fork.id.clone())));

    let mut servers: Vec<_> =
        state.mstore.mcp_server_list(&state.identity_store, &fork.id).unwrap().into_iter().filter(|i| i.bound_to_agent).collect();
    servers.sort_by(|a, b| a.server.name.cmp(&b.server.name));
    assert_eq!(servers.iter().map(|i| i.server.name.as_str()).collect::<Vec<_>>(), ["Server cat-mcp", "Server own-mcp"]);
    assert_eq!(servers[0].server.id, "cat-mcp");
    assert_ne!(servers[1].server.id, "own-mcp");
    assert_eq!(servers[1].server.config, r#"{"command":"x"}"#);
    assert_eq!((servers[1].origin.added_by.as_str(), servers[1].bound_by.as_str()), ("agent:someone", "agentmux"));
    assert_eq!(bound_skills(&state, &src.id).len(), 2, "the source keeps its own");
}

#[tokio::test]
async fn a_worker_has_its_leaders_bundles_and_skills_but_not_its_connectors() {
    let state = test_state();
    let src = linked_source(&state, "Linked Leader");

    let worker = copy(&state, &src.id, "Linked Worker", false).unwrap();

    assert_eq!(state.mstore.agent_bundle_ids(&worker.id).unwrap(), ["b2", "b1"]);
    assert_eq!(bound_skills(&state, &worker.id).len(), 2);
    let servers = state.mstore.mcp_server_list(&state.identity_store, &worker.id).unwrap();
    assert!(servers.iter().all(|i| !i.bound_to_agent));
}

#[tokio::test]
async fn a_link_to_a_deleted_skill_does_not_stop_a_copy() {
    let state = test_state();
    let src = linked_source(&state, "Dangling Source");
    state.identity_store.conn().lock().unwrap().execute("DELETE FROM db_skills WHERE id = 'cat-skill'", []).unwrap();

    let fork = copy(&state, &src.id, "Dangling Fork", true).unwrap();

    assert_eq!(bound_skills(&state, &fork.id).len(), 1);
}

#[tokio::test]
async fn a_fork_of_an_agent_on_a_model_route_stays_on_that_route() {
    use crate::backend::model_gateway::launch;
    let state = test_state();
    let src = source(&state, "Route Source");
    launch::set_choice(&state.mstore, &src.id, "claude", "openrouter", "").unwrap();

    let fork = copy(&state, &src.id, "Route Fork", true).unwrap();

    assert!(launch::choice_of(&state.mstore, &src.id).is_some());
    assert_eq!(launch::choice_of(&state.mstore, &fork.id), launch::choice_of(&state.mstore, &src.id), "never on the account's own sign-in");
}

/// A route that can't be used refuses the fork: its conversation is not sent to another provider instead.
#[tokio::test]
async fn a_fork_whose_route_is_no_longer_offered_is_refused_and_makes_nothing() {
    use crate::backend::model_gateway::launch;
    let state = test_state();
    let src = source(&state, "Gone Route Source");
    state
        .mstore
        .agent_content_set(&AgentContent { agent_id: src.id.clone(), content_type: launch::CONTENT_TYPE.into(), content: r#"{"route":"openrouter","model":"gone/model"}"#.into(), updated_at: 1 })
        .unwrap();
    let before = names(&state);

    let err = copy(&state, &src.id, "Gone Route Fork", true).unwrap_err();

    assert!(err.contains("gone/model"), "{err}");
    assert_eq!(names(&state), before);
}
