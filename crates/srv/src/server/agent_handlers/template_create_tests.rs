// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `create_from_template` called directly: what the clone keeps from its template, what it resets, and what the
//! caller's choices override. The RPC-level cases (the happy path, the slug, the refusals) are in `mod.rs`.

use super::template_create::create_from_template;
use crate::backend::rpc_types::CommandAgentDefCreateFromTemplateData;
use crate::backend::storage::agents::test_agent_def;
use crate::backend::storage::AgentDefinition;
use crate::server::tests::test_state;
use crate::server::AppState;

/// A seeded template with every field a clone either keeps or resets set to something other than its default.
fn template(state: &AppState, id: &str, agent_type: &str, base_url: &str) -> AgentDefinition {
    let mut def = test_agent_def(id, "Template", "claude", agent_type, 1, base_url);
    def.is_seeded = 1;
    def.icon = "icon-x".into();
    def.description = "what it is".into();
    def.shell = "zsh".into();
    def.provider_flags = "--model haiku".into();
    def.auto_start = 1;
    def.restart_on_crash = 1;
    def.idle_timeout_minutes = 30;
    def.working_directory = "/somewhere".into();
    state.mstore.agent_def_insert(&mut def).unwrap();
    state.mstore.agent_def_list().unwrap().into_iter().find(|a| a.id == id).unwrap()
}

fn clone_of(state: &AppState, body: serde_json::Value) -> Result<AgentDefinition, String> {
    let cmd: CommandAgentDefCreateFromTemplateData = serde_json::from_value(body).unwrap();
    let made = create_from_template(&state.mstore, &state.id_store, &state.identity_store, &state.broker, cmd)?;
    Ok(state.mstore.agent_def_list().unwrap().into_iter().find(|a| a.id == made.definition_id).unwrap())
}

#[tokio::test]
async fn a_name_over_200_characters_is_refused_and_one_of_200_is_not() {
    let state = test_state();
    template(&state, "tpl-len", "host", "");

    let long = "a".repeat(201);
    let err = clone_of(&state, serde_json::json!({ "template_id": "tpl-len", "name": long })).unwrap_err();
    assert!(err.contains("≤200"), "{err}");

    let exact = "b".repeat(200);
    assert_eq!(clone_of(&state, serde_json::json!({ "template_id": "tpl-len", "name": exact })).unwrap().name.len(), 200);
}

#[tokio::test]
async fn the_clone_keeps_the_templates_settings_and_resets_the_ones_a_person_opts_into() {
    let state = test_state();
    let tpl = template(&state, "tpl-keep", "host", "");

    let made = clone_of(&state, serde_json::json!({ "template_id": "tpl-keep", "name": "  Padded Name  " })).unwrap();

    assert_eq!(made.name, "Padded Name", "the name is trimmed");
    assert_eq!((made.is_seeded, made.parent_id.as_str()), (0, "tpl-keep"));
    assert_eq!((made.icon.as_str(), made.description.as_str(), made.shell.as_str()), ("icon-x", "what it is", "zsh"));
    assert_eq!((made.provider.as_str(), made.provider_flags.as_str()), (tpl.provider.as_str(), "--model haiku"));
    assert_eq!((made.restart_on_crash, made.idle_timeout_minutes), (1, 30));
    assert_eq!(made.auto_start, 0, "auto-start is opted into, not inherited");
    assert_eq!(made.working_directory, "", "the working directory is allocated again at first launch");
    assert_eq!((made.use_ambient_login, made.user_hidden), (0, 0));
    assert!(made.seat.is_none() && made.memory_id.is_empty(), "nothing of the template's seat or memory carries over");
    assert!(!made.slug.is_empty() && made.id != "tpl-keep");
}

#[tokio::test]
async fn the_runtime_the_caller_picks_wins_over_the_templates_and_anything_else_keeps_it() {
    let state = test_state();
    template(&state, "tpl-run", "container", "");

    let host = clone_of(&state, serde_json::json!({ "template_id": "tpl-run", "name": "To Host", "agent_type": " host " })).unwrap();
    assert_eq!((host.agent_type.as_str(), host.environment.as_str()), ("host", "local"));

    let other = clone_of(&state, serde_json::json!({ "template_id": "tpl-run", "name": "Unknown Kind", "agent_type": "weird" })).unwrap();
    assert_eq!((other.agent_type.as_str(), other.environment.as_str()), ("container", "docker"), "an unknown choice falls back to the template's");
}

#[tokio::test]
async fn the_model_vendor_base_url_is_inherited_unless_the_caller_sets_or_clears_it() {
    let state = test_state();
    template(&state, "tpl-url", "host", "http://tpl.example");

    let inherited = clone_of(&state, serde_json::json!({ "template_id": "tpl-url", "name": "Inherits" })).unwrap();
    assert_eq!(inherited.model_vendor_base_url, "http://tpl.example");

    let cleared = clone_of(&state, serde_json::json!({ "template_id": "tpl-url", "name": "Clears", "model_vendor_base_url": "" })).unwrap();
    assert_eq!(cleared.model_vendor_base_url, "", "an empty string clears what the template set");
}

// An agent AgentMux has spoken for must not start a model turn of its own.
#[tokio::test]
async fn a_greeted_agent_is_not_listed_for_an_introduction() {
    let state = test_state();
    template(&state, "tpl-greet", "host", "");

    let plain = clone_of(&state, serde_json::json!({ "template_id": "tpl-greet", "name": "Introduces" })).unwrap();
    let greeted = clone_of(&state, serde_json::json!({ "template_id": "tpl-greet", "name": "Greeted", "greeted": true })).unwrap();

    assert!(state.mstore.agent_intro_is_pending(&plain.id).unwrap());
    assert!(!state.mstore.agent_intro_is_pending(&greeted.id).unwrap());
}

#[tokio::test]
async fn an_agent_made_with_an_account_is_listed_for_that_account_before_its_first_launch() {
    use crate::backend::storage::identities::SecretRef;
    use crate::backend::storage::store::IdentityAccount;

    let state = test_state();
    template(&state, "tpl-acct", "host", "");
    let account = IdentityAccount {
        id: "acct-1".into(),
        name: "n".into(),
        provider: "claude".into(),
        kind: "oauth".into(),
        display_name: String::new(),
        secret_ref: SecretRef::Env { env_var: "X".into() },
        context: serde_json::json!({}),
        status: "valid".into(),
        created_at: 0,
        updated_at: 0,
    };
    state.id_store.identity_upsert(&account).unwrap();

    // The picker's list for the account asks for the rows whose identity is the account's: the new agent's is one.
    clone_of(&state, serde_json::json!({ "template_id": "tpl-acct", "name": "Listed Agent", "identity_id": "acct-1" })).unwrap();
    let for_account: Vec<String> = state.mstore.instance_list_named(20, None, Some("acct-1"), true).unwrap().into_iter().map(|i| i.instance_name).collect();
    assert_eq!(for_account, vec!["Listed Agent".to_string()]);

    // With no account chosen and none to infer (two of the provider's), the row carries none, as before.
    let mut second = account.clone();
    second.id = "acct-2".into();
    state.id_store.identity_upsert(&second).unwrap();
    clone_of(&state, serde_json::json!({ "template_id": "tpl-acct", "name": "Unbound Agent" })).unwrap();
    let unbound = state.mstore.instance_list_named(20, None, Some(""), true).unwrap();
    assert!(unbound.iter().any(|i| i.instance_name == "Unbound Agent"), "the agent with no account has an empty identity");
}

#[tokio::test]
async fn an_agent_runs_agentmuxs_own_cli_unless_the_caller_asks_for_the_one_on_this_computer() {
    use crate::backend::storage::agent_cli_source::AgentCliSource;
    let state = test_state();
    template(&state, "tpl-src", "host", "");

    let plain = clone_of(&state, serde_json::json!({ "template_id": "tpl-src", "name": "Plain" })).unwrap();
    let managed = clone_of(&state, serde_json::json!({ "template_id": "tpl-src", "name": "Managed", "cli_source": "managed" })).unwrap();
    let system = clone_of(&state, serde_json::json!({ "template_id": "tpl-src", "name": "Omarchy", "cli_source": "system" })).unwrap();

    assert_eq!(state.mstore.agent_cli_source_get(&plain.id), AgentCliSource::Managed, "no word: the managed copy, as every agent before");
    assert_eq!(state.mstore.agent_cli_source_get(&managed.id), AgentCliSource::Managed);
    assert_eq!(state.mstore.agent_cli_source_get(&system.id), AgentCliSource::System);
    // Making a system agent leaves the others alone.
    assert_eq!(state.mstore.agent_cli_source_get(&plain.id), AgentCliSource::Managed);
}

#[tokio::test]
async fn a_cli_source_that_is_not_managed_or_system_is_refused_and_nothing_is_made() {
    let state = test_state();
    template(&state, "tpl-bad", "host", "");
    let before = state.mstore.agent_def_list().unwrap().len();
    let err = clone_of(&state, serde_json::json!({ "template_id": "tpl-bad", "name": "Bad", "cli_source": "/usr/bin/claude" })).unwrap_err();
    assert!(err.contains("cli_source"), "{err}");
    assert_eq!(state.mstore.agent_def_list().unwrap().len(), before);
}

#[tokio::test]
async fn a_container_agent_cannot_run_the_copy_on_this_computer() {
    let state = test_state();
    template(&state, "tpl-box", "container", "");
    let before = state.mstore.agent_def_list().unwrap().len();
    let err = clone_of(&state, serde_json::json!({ "template_id": "tpl-box", "name": "Boxed", "agent_type": "container", "cli_source": "system" })).unwrap_err();
    assert!(err.contains("container agent cannot run the copy on this computer"), "{err}");
    assert_eq!(state.mstore.agent_def_list().unwrap().len(), before, "refused before anything is written");
}

#[tokio::test]
async fn a_harness_with_no_container_build_cannot_be_made_a_container_agent() {
    let state = test_state();
    let mut def = test_agent_def("tpl-codex", "Codex CLI", "codex", "host", 1, "");
    def.is_seeded = 1;
    state.mstore.agent_def_insert(&mut def).unwrap();
    let before = state.mstore.agent_def_list().unwrap().len();
    let err = clone_of(&state, serde_json::json!({ "template_id": "tpl-codex", "name": "Boxed Codex", "agent_type": "container" })).unwrap_err();
    assert!(err.contains("Codex CLI can only run as a Native agent"), "{err}");
    assert_eq!(state.mstore.agent_def_list().unwrap().len(), before, "refused before anything is written");
    // As a native agent, and a harness that has a build in a container, it goes on.
    assert_eq!(clone_of(&state, serde_json::json!({ "template_id": "tpl-codex", "name": "Native Codex", "agent_type": "host" })).unwrap().agent_type, "host");
    template(&state, "tpl-claude", "host", "");
    assert_eq!(clone_of(&state, serde_json::json!({ "template_id": "tpl-claude", "name": "Boxed Claude", "agent_type": "container" })).unwrap().agent_type, "container");
}
