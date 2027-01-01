// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What the agent-definition RPCs in `core.rs` answer, pinned through the engine so the handlers
//! can be moved out of `register` without a change.

use super::*;
use crate::backend::rpc_types::RpcMessage;
use crate::backend::storage::agents::test_agent_def;
use crate::server::tests::test_state;

async fn call(state: &AppState, command: &str, data: serde_json::Value) -> RpcMessage {
    let (engine, mut out) = WshRpcEngine::new();
    register(&engine, state);
    engine.handle_message(RpcMessage {
        command: command.to_string(),
        reqid: "r1".to_string(),
        data: Some(data),
        ..Default::default()
    });
    tokio::time::timeout(std::time::Duration::from_secs(10), out.recv())
        .await
        .expect("the command answers")
        .expect("the engine is open")
}

fn answer<T: serde::de::DeserializeOwned>(resp: &RpcMessage) -> T {
    assert!(resp.error.is_empty(), "{resp:?}");
    serde_json::from_value(resp.data.clone().expect("data")).expect("typed answer")
}

fn listed(state: &AppState) -> Vec<AgentDefinition> {
    state.mstore.agent_def_list().unwrap()
}

fn add(state: &AppState, id: &str, seeded: i64, hidden: i64) {
    let mut def = test_agent_def(id, id, "claude", "host", 1, "");
    def.is_seeded = seeded;
    def.user_hidden = hidden;
    state.mstore.agent_def_insert(&mut def).unwrap();
}

#[tokio::test]
async fn createagent_inserts_a_user_agent_with_a_slug_and_a_colour() {
    let state = test_state();
    let resp = call(&state, COMMAND_CREATE_AGENT, serde_json::json!({ "name": "Fresh Agent", "provider": "claude" })).await;
    let made: AgentDefinition = answer(&resp);
    assert_eq!((made.is_seeded, made.user_hidden), (0, 0));
    assert_eq!((made.icon.as_str(), made.agent_type.as_str(), made.container_volumes.as_str()), ("\u{2726}", "standalone", "[]"));
    assert!(!made.slug.is_empty(), "the slug is derived and returned, not left empty");
    assert!(listed(&state).iter().any(|a| a.id == made.id && a.name == "Fresh Agent"));
    let colour = state.mstore.agent_content_get(&made.id, "ui:color").unwrap().expect("a colour is assigned at creation");
    assert!(!colour.content.is_empty());
}

#[tokio::test]
async fn updateagent_keeps_what_the_caller_leaves_out() {
    let state = test_state();
    let mut def = test_agent_def("agent-up", "Before", "claude", "host", 1, "");
    def.accounts = "acct-1".to_string();
    def.container_image = "img:1".to_string();
    def.container_volumes = "[\"/a:/b\"]".to_string();
    def.container_name = "ctr".to_string();
    def.is_seeded = 0;
    def.user_hidden = 1;
    state.mstore.agent_def_insert(&mut def).unwrap();
    let slug = listed(&state).into_iter().find(|a| a.id == "agent-up").unwrap().slug;

    let update = serde_json::json!({ "id": "agent-up", "name": "After", "icon": "X", "provider": "claude" });
    let updated: AgentDefinition = answer(&call(&state, COMMAND_UPDATE_AGENT, update).await);
    assert_eq!((updated.name.as_str(), updated.icon.as_str()), ("After", "X"));
    assert_eq!(updated.slug, slug, "the slug never changes");
    assert_eq!(
        (updated.accounts.as_str(), updated.container_image.as_str(), updated.container_volumes.as_str()),
        ("acct-1", "img:1", "[\"/a:/b\"]"),
        "an omitted accounts, image or volumes keeps the stored value"
    );
    assert_eq!((updated.container_name.as_str(), updated.user_hidden), ("ctr", 1));

    let update = serde_json::json!({ "id": "agent-up", "name": "After", "icon": "X", "provider": "claude", "accounts": "acct-2", "container_image": "img:2" });
    let updated: AgentDefinition = answer(&call(&state, COMMAND_UPDATE_AGENT, update).await);
    assert_eq!((updated.accounts.as_str(), updated.container_image.as_str()), ("acct-2", "img:2"));

    let resp = call(&state, COMMAND_UPDATE_AGENT, serde_json::json!({ "id": "no-such", "name": "n", "icon": "i", "provider": "claude" })).await;
    assert!(resp.data.is_none() && resp.error.contains("updateagent: agent no-such not found"), "{resp:?}");
}

#[tokio::test]
async fn listagents_hides_hidden_templates_unless_asked_and_filters_by_seeded() {
    let state = test_state();
    add(&state, "own-agent", 0, 0);
    add(&state, "shown-template", 1, 0);
    add(&state, "hidden-template", 1, 1);
    let ids = |resp: RpcMessage| {
        let mut ids: Vec<String> = answer::<Vec<AgentDefinition>>(&resp).into_iter().map(|a| a.id).collect();
        ids.sort();
        ids
    };
    for body in [serde_json::Value::Null, serde_json::json!({}), serde_json::json!("junk")] {
        let got = ids(call(&state, COMMAND_LIST_AGENTS, body.clone()).await);
        assert!(got.contains(&"own-agent".to_string()) && got.contains(&"shown-template".to_string()), "{body}: {got:?}");
        assert!(!got.contains(&"hidden-template".to_string()), "{body}: {got:?}");
    }
    let got = ids(call(&state, COMMAND_LIST_AGENTS, serde_json::json!({ "include_hidden": true })).await);
    assert!(got.contains(&"hidden-template".to_string()), "{got:?}");
    let got = ids(call(&state, COMMAND_LIST_AGENTS, serde_json::json!({ "is_seeded": 0 })).await);
    assert!(got.contains(&"own-agent".to_string()) && !got.contains(&"shown-template".to_string()), "{got:?}");
    let got = ids(call(&state, COMMAND_LIST_AGENTS, serde_json::json!({ "is_seeded": 1, "include_hidden": true })).await);
    assert!(got.contains(&"shown-template".to_string()) && got.contains(&"hidden-template".to_string()), "{got:?}");
    assert!(!got.contains(&"own-agent".to_string()), "{got:?}");
}

#[tokio::test]
async fn agent_content_is_set_read_back_and_listed() {
    let state = test_state();
    add(&state, "agent-c", 0, 0);
    let set = |t: &str, c: &str| serde_json::json!({ "agent_id": "agent-c", "content_type": t, "content": c });
    let written: AgentContent = answer(&call(&state, COMMAND_SET_AGENT_CONTENT, set("agentmd", "hello")).await);
    assert_eq!((written.agent_id.as_str(), written.content_type.as_str(), written.content.as_str()), ("agent-c", "agentmd", "hello"));
    call(&state, COMMAND_SET_AGENT_CONTENT, set("mcp", "{}")).await;
    let got: Option<AgentContent> =
        answer(&call(&state, COMMAND_GET_AGENT_CONTENT, serde_json::json!({ "agent_id": "agent-c", "content_type": "agentmd" })).await);
    assert_eq!(got.expect("stored").content, "hello");
    let none: Option<AgentContent> =
        answer(&call(&state, COMMAND_GET_AGENT_CONTENT, serde_json::json!({ "agent_id": "agent-c", "content_type": "absent" })).await);
    assert!(none.is_none(), "a missing blob is null");
    let all: Vec<AgentContent> = answer(&call(&state, COMMAND_GET_ALL_AGENT_CONTENT, serde_json::json!({ "agent_id": "agent-c" })).await);
    let mut types: Vec<_> = all.iter().map(|c| c.content_type.as_str()).collect();
    types.sort();
    assert_eq!(types, vec!["agentmd", "mcp"]);
    let resp = call(&state, COMMAND_SET_AGENT_CONTENT, set(crate::backend::agent_seat::WORKER_OF_CONTENT, "{}")).await;
    assert!(resp.data.is_none() && resp.error.starts_with("setagentcontent: "), "a type only AgentMux writes is refused: {resp:?}");
}

/// What the window sends when it gives an agent its default colour, from an install whose row of the agent is older.
#[tokio::test]
async fn content_sent_only_if_missing_leaves_the_rest_of_the_shared_definition() {
    let dir = tempfile::tempdir().unwrap();
    let definitions = || Arc::new(crate::registry::DefinitionStore::open(dir.path().join("definitions")).unwrap());
    let newer = test_state();
    newer.mstore.set_def_registry(definitions());
    newer.mstore.agent_def_insert(&mut test_agent_def("agent-two", "New name", "claude", "host", 1, "")).unwrap();
    let older = test_state();
    older.mstore.agent_def_insert(&mut test_agent_def("agent-two", "Old name", "claude", "host", 1, "")).unwrap();
    older.mstore.set_def_registry(definitions());
    let shared = || definitions().get("agent-two").unwrap().unwrap();
    let default = |content: &str| serde_json::json!({ "agent_id": "agent-two", "content_type": "ui:color", "content": content, "only_if_missing": true });
    let mut expected = serde_json::to_value(shared()).unwrap();

    let given: AgentContent = answer(&call(&older, COMMAND_SET_AGENT_CONTENT, default("#336699")).await);
    assert_eq!(given.content, "#336699");
    expected["data"]["content"] = serde_json::json!([{ "content_type": "ui:color", "content": "#336699" }]);
    assert_eq!(serde_json::to_value(shared()).unwrap(), expected, "the colour is added and the newer name stays");

    let given: AgentContent = answer(&call(&older, COMMAND_SET_AGENT_CONTENT, default("#00afdc")).await);
    assert_eq!(given.content, "#336699", "the answer is the colour in force");
    assert_eq!(serde_json::to_value(shared()).unwrap(), expected);

    let env = serde_json::json!({ "agent_id": "agent-two", "content_type": "env", "content": "A=1", "only_if_missing": true });
    let resp = call(&older, COMMAND_SET_AGENT_CONTENT, env).await;
    assert!(resp.error.starts_with("setagentcontent: "), "an environment has no default: {resp:?}");
}

/// A save from My Agents reaches the pane the agent already has, and the window is told of it.
#[tokio::test]
async fn an_env_save_reaches_the_agents_open_pane() {
    let state = test_state();
    add(&state, "agent-e", 0, 0);
    let save = |text: &str| serde_json::json!({ "agent_id": "agent-e", "content_type": "env", "content": text });
    call(&state, COMMAND_SET_AGENT_CONTENT, save("RUST_LOG=info\nTZ=UTC\n")).await;

    let mut block = crate::backend::obj::Block { oid: uuid::Uuid::new_v4().to_string(), ..Default::default() };
    block.meta.insert("agentId".into(), serde_json::json!("agent-e"));
    block.meta.insert(crate::persist_subscriber::parked::PARKED_META_KEY.into(), serde_json::json!(true));
    block.meta.insert("cmd:env".into(), serde_json::json!({ "RUST_LOG": "info", "TZ": "UTC", "LANG": "provider" }));
    state.mstore.insert(&mut block).unwrap();
    let mut events = state.event_bus.register_ws("env-save", "");

    let resp = call(&state, COMMAND_SET_AGENT_CONTENT, save("RUST_LOG=debug\n")).await;
    assert!(resp.error.is_empty(), "{resp:?}");
    let after = state.mstore.get::<crate::backend::obj::Block>(&block.oid).unwrap().unwrap();
    assert_eq!(after.meta.get("cmd:env"), Some(&serde_json::json!({ "RUST_LOG": "debug", "LANG": "provider" })));
    let mut sent: Vec<String> = std::iter::from_fn(|| events.priority.try_recv().ok()).map(|e| e.to_string()).collect();
    sent.extend(std::iter::from_fn(|| events.background.try_recv().ok()).map(|e| e.to_string()));
    assert!(sent.iter().any(|e| e.contains(&block.oid)), "the window is told: {sent:?}");
}

fn import_row(id: &str, name: &str) -> serde_json::Value {
    serde_json::json!({
        "id": id, "name": name, "icon": "I", "description": "d", "provider": "codex", "shell": "sh",
        "working_directory": "/w", "agent_bus_id": "bus", "agent_type": "host", "environment": "E=1",
        "restart_on_crash": true,
        "content": { "agentmd": "notes" },
        "skills": [{ "name": "s1", "trigger": "t", "skill_type": "prompt", "description": "sd", "content": "sc" }],
    })
}

#[tokio::test]
async fn importagents_skips_a_slug_it_has_and_exportagents_hands_the_rest_back() {
    let state = test_state();
    add(&state, "have-it", 0, 0);
    let body = serde_json::json!({ "agents": [import_row("have-it", "Old"), import_row("new-one", "New One")] });
    let result: ImportAgentDefinitionsResult = answer(&call(&state, COMMAND_IMPORT_AGENTS, body).await);
    assert_eq!((result.imported, result.skipped, result.failed), (vec!["New One".to_string()], vec!["Old".to_string()], Vec::<String>::new()));

    let made = listed(&state).into_iter().find(|a| a.slug == "new-one").expect("imported by its slug");
    assert_eq!((made.is_seeded, made.provider.as_str(), made.restart_on_crash, made.auto_start), (0, "codex", 1, 0));
    assert_eq!(state.mstore.agent_content_get(&made.id, "agentmd").unwrap().unwrap().content, "notes");
    assert_eq!(state.mstore.agent_skill_list(&made.id).unwrap().len(), 1);

    let exported: ExportAgentDefinitionsResult = answer(&call(&state, COMMAND_EXPORT_AGENTS, serde_json::json!({})).await);
    assert_eq!((exported.version, exported.source.as_str()), (4, "agentmux-export"));
    let row = exported.agents.iter().find(|a| a.id == "new-one").expect("exported");
    assert_eq!((row.name.as_str(), row.provider.as_str(), row.restart_on_crash), ("New One", "codex", true));
    assert_eq!(row.content.get("agentmd").map(String::as_str), Some("notes"));
    assert_eq!(row.skills.len(), 1);
    assert_eq!((row.skills[0].name.as_str(), row.skills[0].trigger.as_str()), ("s1", "t"));
}

#[tokio::test]
async fn importagentfromclaw_reads_the_workspace() {
    let state = test_state();
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join(".claude")).unwrap();
    std::fs::write(dir.path().join(".claude").join("settings.json"), r#"{"provider":"codex"}"#).unwrap();
    std::fs::write(dir.path().join("CLAUDE.md"), "claw notes").unwrap();
    std::fs::write(dir.path().join(".mcp.json"), "{\"servers\":{}}").unwrap();
    let path = dir.path().to_string_lossy().to_string();
    let made: AgentDefinition =
        answer(&call(&state, COMMAND_IMPORT_AGENT_FROM_CLAW, serde_json::json!({ "workspace_path": path, "agent_name": "Claw Agent" })).await);
    assert_eq!((made.name.as_str(), made.provider.as_str(), made.agent_type.as_str()), ("Claw Agent", "codex", "standalone"));
    assert_eq!(made.working_directory, path);
    assert_eq!(made.description, format!("Imported from {path}"));
    assert_eq!(state.mstore.agent_content_get(&made.id, "agentmd").unwrap().unwrap().content, "claw notes");
    assert_eq!(state.mstore.agent_content_get(&made.id, "mcp").unwrap().unwrap().content, "{\"servers\":{}}");

    let bare = tempfile::tempdir().unwrap();
    let bare_path = bare.path().to_string_lossy().to_string();
    let plain: AgentDefinition =
        answer(&call(&state, COMMAND_IMPORT_AGENT_FROM_CLAW, serde_json::json!({ "workspace_path": bare_path, "agent_name": "Plain" })).await);
    assert_eq!(plain.provider, "claude", "claude unless the workspace says otherwise");
    assert!(state.mstore.agent_content_get(&plain.id, "agentmd").unwrap().is_none());

    let resp = call(&state, COMMAND_IMPORT_AGENT_FROM_CLAW, serde_json::json!({ "workspace_path": "/no/such/dir/xyz", "agent_name": "X" })).await;
    assert!(resp.data.is_none() && resp.error.contains("importagentfromclaw: path does not exist"), "{resp:?}");
}

#[tokio::test]
async fn reseedagents_replaces_the_seeded_agents_and_leaves_the_users() {
    let state = test_state();
    add(&state, "my-own", 0, 0);
    add(&state, "stale-seed", 1, 0);
    let result: ReseedAgentsResult = answer(&call(&state, COMMAND_RESEED_AGENTS, serde_json::Value::Null).await);
    assert!(result.deleted >= 1, "the stale seeded row is deleted");
    assert!(result.created > 0, "the manifest is seeded again");
    let ids: Vec<String> = listed(&state).into_iter().map(|a| a.id).collect();
    assert!(ids.contains(&"my-own".to_string()));
    assert!(!ids.contains(&"stale-seed".to_string()));
}

#[tokio::test]
async fn deleteagent_removes_the_definition() {
    let state = test_state();
    add(&state, "doomed", 0, 0);
    let resp = call(&state, COMMAND_DELETE_AGENT, serde_json::json!({ "id": "doomed" })).await;
    assert!(resp.error.is_empty(), "{resp:?}");
    assert!(!listed(&state).iter().any(|a| a.id == "doomed"));
}

/// Both ways an agent is deleted end what it asked the person to put in the Vault.
#[tokio::test]
async fn a_deleted_agents_vault_requests_go_with_it() {
    use crate::backend::vault::requests::{requests, VaultRequest};
    let state = test_state();
    for as_instance in [false, true] {
        let uid = format!("asked-{}", uuid::Uuid::new_v4().simple());
        add(&state, &uid, 0, 0);
        let req = VaultRequest {
            id: format!("request-{uid}"),
            agent: uid.clone(),
            agent_uid: String::new(),
            kind: "api-key".into(),
            label: "Example key".into(),
            why: "tests".into(),
            requested_ms: agentmux_common::time::now_ms_u64(),
            block_id: String::new(),
            pane: String::new(),
            vault: String::new(),
            fields: None,
        };
        let id = req.id.clone();
        drop(requests().ask_kept(req, &uid).unwrap());
        assert!(requests().get(&id).is_some());
        if as_instance {
            let cmd = serde_json::from_value(serde_json::json!({ "id": uid })).unwrap();
            assert!(crate::server::agent_handlers::delete_agent_instance(&state, cmd).await.unwrap().deleted);
        } else {
            delete_agent_definition(&state, &uid, "test").await.unwrap();
        }
        assert!(requests().get(&id).is_none(), "the person is still asked for a deleted agent (as_instance: {as_instance})");
    }
}

#[tokio::test]
async fn deleteagent_closes_its_visible_and_parked_blocks_and_unregisters_it() {
    use crate::sagas::park_agents_tests::{in_tab, seed_agent_block, seed_block, seed_workspace, set_always_available};
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    let parked = seed_agent_block(&state, &tabs[0], "doomed-visible").await;
    set_always_available(&state, true);
    crate::sagas::close_pane::run(&state, vec![parked.clone()]).await.unwrap();
    assert_eq!(in_tab(&state, &parked).await.as_deref(), Some(""), "parked");
    let visible = seed_block(&state, &tabs[0], serde_json::json!({ "view": "agent", "agentId": "doomed-visible" })).await;
    assert_eq!(in_tab(&state, &visible).await.as_deref(), Some(tabs[0].as_str()), "visible in the tab");
    state.reactive_handler.register_agent("Doomed", &visible, None).unwrap();
    assert!(!state.reactive_handler.names_for_block(&visible).is_empty());

    let resp = call(&state, COMMAND_DELETE_AGENT, serde_json::json!({ "id": "doomed-visible" })).await;
    assert!(resp.error.is_empty(), "{resp:?}");
    assert!(!listed(&state).iter().any(|a| a.id == "doomed-visible"));
    assert_eq!(in_tab(&state, &visible).await, None, "the visible pane is gone from the layout");
    assert_eq!(in_tab(&state, &parked).await, None, "the parked block is gone");
    assert!(state.mstore.get::<crate::backend::obj::Block>(&visible).unwrap().is_none());
    assert!(state.mstore.get::<crate::backend::obj::Block>(&parked).unwrap().is_none());
    assert!(state.reactive_handler.names_for_block(&visible).is_empty(), "unregistered from local addressing");
    assert!(
        state.reactive_handler.list_agents().iter().all(|a| !a.agent_id.eq_ignore_ascii_case("doomed-visible")),
        "gone from the Swarm's live list"
    );
}

#[tokio::test]
async fn deleteagent_of_a_container_agent_closes_its_visible_pane_too() {
    use crate::sagas::park_agents_tests::{in_tab, seed_block, seed_workspace};
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    let mut def = test_agent_def("ctr-doomed", "ctr-doomed", "claude", "container", 0, "");
    def.agent_type = "container".to_string();
    state.mstore.agent_def_insert(&mut def).unwrap();
    let block = seed_block(&state, &tabs[0], serde_json::json!({ "view": "agent", "agentId": "ctr-doomed" })).await;
    state.reactive_handler.register_agent("ctr-doomed", &block, None).unwrap();

    let resp = call(&state, COMMAND_DELETE_AGENT, serde_json::json!({ "id": "ctr-doomed" })).await;
    assert!(resp.error.is_empty(), "{resp:?}");
    assert!(!listed(&state).iter().any(|a| a.id == "ctr-doomed"));
    assert_eq!(in_tab(&state, &block).await, None);
    assert!(state.mstore.get::<crate::backend::obj::Block>(&block).unwrap().is_none());
    assert!(state.reactive_handler.names_for_block(&block).is_empty());
}

/// The names no agent may have (`backend::reserved_names`): refused at every way an agent is made or renamed.
mod reserved_names {
    use super::*;

    const NAMES: &[&str] = &["operator", "User", "ADMIN", "System", "agentmux", "Unproven", "unknown", "window", "host", "github-consumer", "muxreview", "swarm-forward", "Op3rator"];

    fn created(name: &str) -> serde_json::Value {
        serde_json::json!({ "name": name, "provider": "claude" })
    }

    fn names(state: &AppState) -> Vec<String> {
        state.mstore.agent_def_list().unwrap().into_iter().map(|d| d.name).collect()
    }

    #[tokio::test]
    async fn create_refuses_every_reserved_name_and_accepts_a_nickname() {
        let state = test_state();
        for name in NAMES {
            let resp = call(&state, "createagent", created(name)).await;
            assert!(resp.error.contains("reserved") && resp.error.contains("nickname"), "{name}: {resp:?}");
            assert!(!names(&state).iter().any(|n| n == name), "{name} was made");
        }
        let ok = call(&state, "createagent", created("Winny")).await;
        assert!(ok.error.is_empty(), "{ok:?}");
        assert!(names(&state).contains(&"Winny".to_string()));
    }

    #[tokio::test]
    async fn rename_refuses_every_reserved_name() {
        let state = test_state();
        let made: AgentDefinition = answer(&call(&state, "createagent", created("Winny")).await);
        for name in NAMES {
            let err = crate::server::agent_handlers::rename::rename_title(&state, &made.id, name, true).await.unwrap_err();
            assert!(matches!(err, crate::server::agent_handlers::rename::RenameError::Invalid(_)) && err.to_string().contains("reserved"), "{name}: {err}");
        }
        assert_eq!(state.mstore.agent_def_list().unwrap().iter().find(|d| d.id == made.id).unwrap().name, "Winny");
        assert!(crate::server::agent_handlers::rename::rename_title(&state, &made.id, "Pulp", true).await.is_ok());
    }

    #[tokio::test]
    async fn update_refuses_a_reserved_name_but_leaves_an_existing_one_alone() {
        let state = test_state();
        let made: AgentDefinition = answer(&call(&state, "createagent", created("Winny")).await);
        let update = |id: &str, name: &str| {
            serde_json::json!({ "id": id, "name": name, "icon": "x", "provider": "claude", "agent_type": "standalone" })
        };
        let resp = call(&state, "updateagent", update(&made.id, "Operator")).await;
        assert!(resp.error.contains("reserved"), "{resp:?}");
        // An agent that already has such a name (seeded directly: it was made before the rule) is not broken:
        // saving it without changing the name goes through, and it is still listed.
        let mut old = test_agent_def("old-admin", "Admin", "claude", "agent", 1, "");
        old.slug = "admin-legacy".to_string();
        state.mstore.agent_def_insert(&mut old).unwrap();
        let resp = call(&state, "updateagent", update("old-admin", "Admin")).await;
        assert!(resp.error.is_empty(), "{resp:?}");
        assert!(names(&state).contains(&"Admin".to_string()));
    }

    #[tokio::test]
    async fn an_agent_that_already_has_a_reserved_name_may_be_given_it_again_but_not_another() {
        let state = test_state();
        let mut old = test_agent_def("old-admin", "Admin", "claude", "agent", 1, "");
        old.slug = "admin-legacy".to_string();
        state.mstore.agent_def_insert(&mut old).unwrap();
        assert!(crate::server::agent_handlers::rename::rename_title(&state, "old-admin", "Admin", true).await.is_ok());
        assert!(crate::server::agent_handlers::rename::rename_title(&state, "old-admin", "Operator", true).await.is_err());
    }

    #[tokio::test]
    async fn a_bulk_import_names_the_agent_with_a_reserved_name_and_imports_the_rest() {
        let state = test_state();
        let body = serde_json::json!({ "agents": [import_row("op", "Operator"), import_row("fine", "Winny"), import_row("sys", "System")] });
        let result: ImportAgentDefinitionsResult = answer(&call(&state, COMMAND_IMPORT_AGENTS, body).await);
        assert_eq!(result.imported, vec!["Winny".to_string()]);
        assert_eq!(result.failed.len(), 2, "{:?}", result.failed);
        assert!(result.failed[0].starts_with("Operator: ") && result.failed[0].contains("reserved"), "{:?}", result.failed);
        assert!(result.failed[1].starts_with("System: ") && result.failed[1].contains("reserved"), "{:?}", result.failed);
        assert!(names(&state).contains(&"Winny".to_string()) && !names(&state).contains(&"Operator".to_string()));
    }

    #[tokio::test]
    async fn import_from_a_workspace_refuses_a_reserved_name() {
        let state = test_state();
        let dir = std::env::temp_dir().join(format!("reserved-names-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        let resp = call(&state, "importagentfromclaw", serde_json::json!({ "workspace_path": dir.to_str().unwrap(), "agent_name": "Host" })).await;
        assert!(resp.error.contains("reserved"), "{resp:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
