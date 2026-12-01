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
