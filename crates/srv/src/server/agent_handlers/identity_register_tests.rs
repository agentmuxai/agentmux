// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What the identity and named-agent RPCs answer, through the engine that routes them.

use std::sync::Arc;

use serde_json::json;

use super::identity::register;
use crate::backend::obj::{Block, Tab};
use crate::backend::rpc::engine::WshRpcEngine;
use crate::backend::rpc_types::*;
use crate::backend::storage::store::{AgentInstance, IdentityAccount, SecretRef};
use crate::server::tests::test_state;
use crate::server::AppState;

struct Harness {
    state: AppState,
    engine: Arc<WshRpcEngine>,
    rx: tokio::sync::mpsc::UnboundedReceiver<RpcMessage>,
}

fn harness() -> Harness {
    let state = test_state();
    let (engine, rx) = WshRpcEngine::new();
    register(&engine, &state);
    Harness { state, engine, rx }
}

impl Harness {
    async fn call(&mut self, command: &str, data: serde_json::Value) -> Result<serde_json::Value, String> {
        self.engine.handle_message(RpcMessage {
            command: command.to_string(),
            reqid: "req-1".to_string(),
            data: Some(data),
            ..Default::default()
        });
        let resp = tokio::time::timeout(std::time::Duration::from_secs(10), self.rx.recv()).await.unwrap().unwrap();
        if resp.error.is_empty() {
            Ok(resp.data.unwrap_or_default())
        } else {
            Err(resp.error)
        }
    }

    fn agent(&self, id: &str, name: &str) {
        let mut def = crate::backend::storage::agents::test_agent_def(id, name, "claude", "host", 1, "");
        self.state.mstore.agent_def_insert(&mut def).unwrap();
    }

    fn named_instance(&self, id: &str, definition_id: &str, name: &str, started_at: i64) {
        let inst = AgentInstance {
            instance_name: name.to_string(),
            working_directory: format!("/work/{name}"),
            ..crate::backend::storage::agents::test_agent_instance(id, definition_id, &format!("block-{id}"), started_at)
        };
        self.state.mstore.instance_create(&inst).unwrap();
    }
}

fn key_account(name: &str, provider: &str) -> serde_json::Value {
    json!({
        "id": "",
        "name": name,
        "provider": provider,
        "kind": "api_key",
        "secret_ref": { "backend": "env", "env_var": "SOME_KEY" },
    })
}

#[tokio::test]
async fn an_upserted_account_gets_an_id_and_times_and_is_listed_and_fetched() {
    let mut h = harness();
    let before = agentmux_common::time::now_ms();
    let saved = h.call(COMMAND_UPSERT_IDENTITY_ACCOUNT, key_account("work", "anthropic")).await.unwrap();
    let id = saved["id"].as_str().unwrap().to_string();
    assert!(!id.is_empty(), "an empty id is minted");
    assert!(saved["created_at"].as_i64().unwrap() >= before);
    assert_eq!(saved["created_at"], saved["updated_at"]);

    let got = h.call(COMMAND_GET_IDENTITY_ACCOUNT, json!({ "id": id })).await.unwrap();
    assert_eq!(got["name"], "work");

    h.call(COMMAND_UPSERT_IDENTITY_ACCOUNT, key_account("other", "openai")).await.unwrap();
    let all = h.call(COMMAND_LIST_IDENTITY_ACCOUNTS, json!({})).await.unwrap();
    assert_eq!(all.as_array().unwrap().len(), 2);
    let only = h.call(COMMAND_LIST_IDENTITY_ACCOUNTS, json!({ "provider": "openai" })).await.unwrap();
    let only = only.as_array().unwrap();
    assert_eq!(only.len(), 1);
    assert_eq!(only[0]["name"], "other");
}

#[tokio::test]
async fn an_account_that_does_not_exist_is_not_found() {
    let mut h = harness();
    let err = h.call(COMMAND_GET_IDENTITY_ACCOUNT, json!({ "id": "ghost" })).await.unwrap_err();
    assert!(err.contains("getidentityaccount: not found id=ghost"), "{err}");
}

#[tokio::test]
async fn an_upsert_that_is_not_an_account_is_refused() {
    let mut h = harness();
    let err = h.call(COMMAND_UPSERT_IDENTITY_ACCOUNT, json!({ "name": 3 })).await.unwrap_err();
    assert!(err.starts_with("upsertidentityaccount:"), "{err}");
}

#[tokio::test]
async fn an_agent_is_linked_to_an_account_listed_and_unlinked() {
    let mut h = harness();
    let account = h.call(COMMAND_UPSERT_IDENTITY_ACCOUNT, key_account("work", "anthropic")).await.unwrap();
    let account_id = account["id"].as_str().unwrap().to_string();
    h.agent("a-1", "Loap");
    h.call(COMMAND_LINK_AGENT_IDENTITY, json!({ "agent_id": "a-1", "account_id": account_id, "provider": "anthropic" }))
        .await
        .unwrap();

    let mine = h.call(COMMAND_LIST_AGENT_IDENTITIES, json!({ "agent_id": "a-1" })).await.unwrap();
    assert_eq!(mine.as_array().unwrap().len(), 1);
    assert_eq!(mine[0]["account_id"], json!(account_id));
    let theirs = h.call(COMMAND_LIST_AGENT_IDENTITIES, json!({ "agent_id": "a-2" })).await.unwrap();
    assert!(theirs.as_array().unwrap().is_empty());
    let all = h.call(COMMAND_LIST_ALL_AGENT_IDENTITIES, json!({})).await.unwrap();
    assert_eq!(all.as_array().unwrap().len(), 1);

    let gone = h.call(COMMAND_UNLINK_AGENT_IDENTITY, json!({ "agent_id": "a-1", "provider": "anthropic" })).await.unwrap();
    assert_eq!(gone["unlinked"], true);
    let again = h.call(COMMAND_UNLINK_AGENT_IDENTITY, json!({ "agent_id": "a-1", "provider": "anthropic", "silent": true })).await.unwrap();
    assert_eq!(again["unlinked"], false, "nothing left to unlink");
    let all = h.call(COMMAND_LIST_ALL_AGENT_IDENTITIES, json!({})).await.unwrap();
    assert!(all.as_array().unwrap().is_empty());
}

#[tokio::test]
async fn named_agents_list_newest_first_with_their_definition_and_can_be_filtered_and_hidden() {
    let mut h = harness();
    h.agent("def-1", "Loap");
    h.agent("def-2", "Korp");
    h.named_instance("inst-old", "def-1", "old one", 10);
    h.named_instance("inst-new", "def-2", "new one", 20);

    let rows = h.call(COMMAND_LIST_NAMED_AGENTS, json!({})).await.unwrap();
    let rows = rows.as_array().unwrap();
    let ids: Vec<&str> = rows.iter().map(|r| r["instance_id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["def-2", "def-1"], "a row is keyed by its agent");
    assert_eq!(rows[0]["definition_name"], "new one", "the instance row is the agent's own definition row");
    assert_eq!(rows[0]["provider"], "claude");
    assert_eq!(rows[0]["memory_name"], "(vanilla CLI)");
    assert_eq!(rows[0]["status"], "running");
    assert_eq!(rows[0]["definition_id"], "def-2");
    assert_eq!(rows[0]["working_directory"], "/work/new one");

    let one = h.call(COMMAND_LIST_NAMED_AGENTS, json!({ "limit": 1 })).await.unwrap();
    assert_eq!(one.as_array().unwrap().len(), 1);
    let of_def = h.call(COMMAND_LIST_NAMED_AGENTS, json!({ "definition_id": "def-1" })).await.unwrap();
    assert_eq!(of_def[0]["instance_id"], "def-1");
    assert_eq!(of_def.as_array().unwrap().len(), 1);
    let garbled = h.call(COMMAND_LIST_NAMED_AGENTS, json!("not an object")).await.unwrap();
    assert_eq!(garbled.as_array().unwrap().len(), 2, "a malformed request means the defaults");

    let hidden = h.call(COMMAND_HIDE_NAMED_AGENT, json!({ "id": "def-2" })).await.unwrap();
    assert_eq!(hidden["hidden"], true);
    let rows = h.call(COMMAND_LIST_NAMED_AGENTS, json!({})).await.unwrap();
    assert_eq!(rows.as_array().unwrap().len(), 1);
    let missing = h.call(COMMAND_HIDE_NAMED_AGENT, json!({ "id": "inst-ghost" })).await.unwrap();
    assert_eq!(missing["hidden"], false);
}

#[tokio::test]
async fn a_named_agents_identity_name_is_its_linked_account() {
    let mut h = harness();
    h.agent("def-1", "Loap");
    h.named_instance("inst-1", "def-1", "one", 10);
    let account = h.call(COMMAND_UPSERT_IDENTITY_ACCOUNT, key_account("work-account", "claude")).await.unwrap();
    let account_id = account["id"].as_str().unwrap().to_string();
    let before = h.call(COMMAND_LIST_NAMED_AGENTS, json!({})).await.unwrap();
    assert!(!before[0]["identity_name"].as_str().unwrap().contains("work-account"), "{before}");
    h.call(COMMAND_LINK_AGENT_IDENTITY, json!({ "agent_id": "def-1", "account_id": account_id, "provider": "claude" })).await.unwrap();
    let after = h.call(COMMAND_LIST_NAMED_AGENTS, json!({})).await.unwrap();
    assert!(after[0]["identity_name"].as_str().unwrap().contains("work-account"), "{after}");
}

#[tokio::test]
async fn an_oauth_session_that_does_not_exist_cannot_be_polled_and_cancels_to_false() {
    let mut h = harness();
    let err = h.call(COMMAND_ACCOUNT_OAUTH_POLL, json!({ "sessionId": "nope" })).await.unwrap_err();
    assert!(err.contains("account.oauth.poll: unknown session nope"), "{err}");
    let cancelled = h.call(COMMAND_ACCOUNT_OAUTH_CANCEL, json!({ "sessionId": "nope" })).await.unwrap();
    assert_eq!(cancelled["cancelled"], false);
}

#[tokio::test]
async fn an_oauth_client_of_an_unknown_provider_is_refused() {
    let mut h = harness();
    let err = h.call(COMMAND_ACCOUNT_OAUTH_CLIENT_CLEAR, json!({ "provider": "nowhere" })).await.unwrap_err();
    assert!(err.contains("account.oauth.client.clear: unknown OAuth provider: nowhere"), "{err}");
    assert!(h.call(COMMAND_ACCOUNT_OAUTH_CLIENT_GET, json!({ "provider": "nowhere" })).await.is_err());
}

#[tokio::test]
async fn an_oauth_start_that_cannot_begin_answers_with_an_error_field_not_a_failure() {
    let mut h = harness();
    let got = h.call(COMMAND_ACCOUNT_OAUTH_START, json!({ "provider": "nowhere" })).await.unwrap();
    assert_eq!(got["error"], "unknown OAuth provider: nowhere");
    assert!(got["session_id"].is_null());
    let err = h.call(COMMAND_ACCOUNT_OAUTH_START, json!(7)).await.unwrap_err();
    assert!(err.starts_with("account.oauth.start:"), "{err}");
}

#[tokio::test]
async fn a_key_that_is_not_a_request_is_refused_before_anything_is_stored() {
    let mut h = harness();
    let err = h.call(COMMAND_ACCOUNT_KEY_VERIFY, json!(7)).await.unwrap_err();
    assert!(err.starts_with("account.key.verify:"), "{err}");
    let all = h.call(COMMAND_LIST_IDENTITY_ACCOUNTS, json!({})).await.unwrap();
    assert!(all.as_array().unwrap().is_empty());
}

/// Putting a moved agent on an account is a choice: the route it was waiting to take is not put over it when that route's key
/// is added later.
#[tokio::test]
async fn linking_an_account_drops_the_route_a_moved_agent_waits_for() {
    use crate::backend::model_gateway::{launch, pending_route};
    let mut h = harness();
    let account = h.call(COMMAND_UPSERT_IDENTITY_ACCOUNT, key_account("work", "claude")).await.unwrap();
    let account_id = account["id"].as_str().unwrap().to_string();
    h.agent("moved-1", "Moved");
    let waiting = pending_route::Pending { harness: "claude".into(), route: "openrouter".into(), model: "deepseek/deepseek-v4-pro-0813".into(), key_label: "OpenRouter API key".into() };
    pending_route::set_pending(&h.state.mstore, "moved-1", &waiting).unwrap();

    h.call(COMMAND_LINK_AGENT_IDENTITY, json!({ "agent_id": "moved-1", "account_id": account_id, "provider": "claude" })).await.unwrap();

    pending_route::settle(&h.state.mstore, "moved-1", |_| true);
    assert!(launch::choice_of(&h.state.mstore, "moved-1").is_none(), "the account was chosen");
    assert!(pending_route::pending_of(&h.state.mstore, "moved-1").is_none());
}

/// An account the harness does not sign in with says nothing about what the agent's model runs on.
#[tokio::test]
async fn linking_or_unlinking_github_keeps_the_route_a_moved_agent_waits_for() {
    use crate::backend::model_gateway::pending_route;
    let mut h = harness();
    let account = h.call(COMMAND_UPSERT_IDENTITY_ACCOUNT, key_account("code", "github")).await.unwrap();
    let account_id = account["id"].as_str().unwrap().to_string();
    h.agent("moved-2", "Moved Too");
    let waiting = pending_route::Pending { harness: "claude".into(), route: "openrouter".into(), model: "deepseek/deepseek-v4-pro-0813".into(), key_label: "OpenRouter API key".into() };
    pending_route::set_pending(&h.state.mstore, "moved-2", &waiting).unwrap();

    h.call(COMMAND_LINK_AGENT_IDENTITY, json!({ "agent_id": "moved-2", "account_id": account_id, "provider": "github" })).await.unwrap();
    assert_eq!(pending_route::pending_of(&h.state.mstore, "moved-2"), Some(waiting.clone()), "linked");
    h.call(COMMAND_UNLINK_AGENT_IDENTITY, json!({ "agent_id": "moved-2", "provider": "github" })).await.unwrap();
    assert_eq!(pending_route::pending_of(&h.state.mstore, "moved-2"), Some(waiting), "unlinked");
}

#[tokio::test]
async fn linking_an_account_to_an_agent_with_an_open_pane_updates_config_folder_and_respects_sealed_env() {
    let mut h = harness();
    let account = IdentityAccount {
        id: "acct-claude".into(),
        name: "acct-claude".into(),
        provider: "claude".into(),
        kind: "oauth".into(),
        display_name: String::new(),
        secret_ref: SecretRef::OAuthConfigDir { dir: "/home/u/.claude-custom".into() },
        context: json!({}),
        status: "ok".into(),
        created_at: 0,
        updated_at: 0,
    };
    h.state.mstore.identity_upsert(&account).unwrap();
    h.state.identity_store.identity_upsert(&account).unwrap();

    h.agent("agent-open", "Open Agent");

    // An open pane for this agent (using real UUIDs so update_object_meta's ORef::parse succeeds):
    let blk_open_id = uuid::Uuid::new_v4().to_string();
    let mut block = Block { oid: blk_open_id.clone(), ..Default::default() };
    block.meta.insert("view".to_string(), json!("agent"));
    block.meta.insert("agentId".to_string(), json!("agent-open"));
    block.meta.insert("cmd:env".to_string(), json!({ "EXISTING": "1" }));
    h.state.mstore.insert(&mut block).unwrap();

    // A pane with a sealed env value that cannot be opened:
    let blk_sealed_id = uuid::Uuid::new_v4().to_string();
    let mut block_sealed = Block { oid: blk_sealed_id.clone(), ..Default::default() };
    block_sealed.meta.insert("view".to_string(), json!("agent"));
    block_sealed.meta.insert("agentId".to_string(), json!("agent-open"));
    block_sealed.meta.insert("cmd:env".to_string(), json!({
        "UNOPENED": "agentmux-sealed-block-env:1:unopened_ciphertext",
    }));
    h.state.mstore.insert(&mut block_sealed).unwrap();

    let tab = Tab { oid: "tab-open".to_string(), blockids: vec![blk_open_id.clone(), blk_sealed_id.clone()], ..Default::default() };
    h.state.mstore.insert(&mut tab.clone()).unwrap();

    // Path 1: link_agent_identity RPC
    h.call(COMMAND_LINK_AGENT_IDENTITY, json!({ "agent_id": "agent-open", "account_id": "acct-claude", "provider": "claude" }))
        .await
        .unwrap();

    let after_p1: Block = h.state.mstore.must_get(&blk_open_id).unwrap();
    assert_eq!(after_p1.meta["cmd:env"]["CLAUDE_CONFIG_DIR"], "/home/u/.claude-custom");
    assert_eq!(after_p1.meta["cmd:env"]["EXISTING"], "1");

    let sealed_p1: Block = h.state.mstore.must_get(&blk_sealed_id).unwrap();
    assert!(sealed_p1.meta["cmd:env"].get("CLAUDE_CONFIG_DIR").is_none(), "sealed env is left as it is");
    assert_eq!(sealed_p1.meta["cmd:env"]["UNOPENED"], "agentmux-sealed-block-env:1:unopened_ciphertext");

    // Path 2: app_api::identity::link_account
    let account2 = IdentityAccount {
        id: "acct-claude-2".into(),
        name: "acct-claude-2".into(),
        provider: "claude".into(),
        kind: "oauth".into(),
        display_name: String::new(),
        secret_ref: SecretRef::OAuthConfigDir { dir: "/home/u/.claude-updated".into() },
        context: json!({}),
        status: "ok".into(),
        created_at: 0,
        updated_at: 0,
    };
    h.state.mstore.identity_upsert(&account2).unwrap();
    h.state.identity_store.identity_upsert(&account2).unwrap();

    crate::server::app_api::link_account(&h.state, "agent-open", ("acct-claude-2", true), "claude", false)
        .await
        .unwrap();

    let after_p2: Block = h.state.mstore.must_get(&blk_open_id).unwrap();
    assert_eq!(after_p2.meta["cmd:env"]["CLAUDE_CONFIG_DIR"], "/home/u/.claude-updated");

    let sealed_p2: Block = h.state.mstore.must_get(&blk_sealed_id).unwrap();
    assert!(sealed_p2.meta["cmd:env"].get("CLAUDE_CONFIG_DIR").is_none(), "sealed env is still left as it is");
    assert_eq!(sealed_p2.meta["cmd:env"]["UNOPENED"], "agentmux-sealed-block-env:1:unopened_ciphertext");

    // Agy account: both AGENTMUX_AGY_HOME and AGY_CLI_FORCE_FILE_TOKEN_STORAGE are set
    let account_agy = IdentityAccount {
        id: "acct-agy".into(),
        name: "acct-agy".into(),
        provider: "agy".into(),
        kind: "oauth".into(),
        display_name: String::new(),
        secret_ref: SecretRef::OAuthConfigDir { dir: "/home/u/.agy-custom".into() },
        context: json!({}),
        status: "ok".into(),
        created_at: 0,
        updated_at: 0,
    };
    h.state.mstore.identity_upsert(&account_agy).unwrap();
    h.state.identity_store.identity_upsert(&account_agy).unwrap();

    h.agent("agent-agy", "Agy Agent");
    let blk_agy_id = uuid::Uuid::new_v4().to_string();
    let mut block_agy = Block { oid: blk_agy_id.clone(), ..Default::default() };
    block_agy.meta.insert("view".to_string(), json!("agent"));
    block_agy.meta.insert("agentId".to_string(), json!("agent-agy"));
    block_agy.meta.insert("cmd:env".to_string(), json!({}));
    h.state.mstore.insert(&mut block_agy).unwrap();

    let tab_agy = Tab { oid: "tab-agy".to_string(), blockids: vec![blk_agy_id.clone()], ..Default::default() };
    h.state.mstore.insert(&mut tab_agy.clone()).unwrap();

    h.call(COMMAND_LINK_AGENT_IDENTITY, json!({ "agent_id": "agent-agy", "account_id": "acct-agy", "provider": "agy" }))
        .await
        .unwrap();

    let after_agy: Block = h.state.mstore.must_get(&blk_agy_id).unwrap();
    assert_eq!(after_agy.meta["cmd:env"]["AGENTMUX_AGY_HOME"], "/home/u/.agy-custom");
    assert_eq!(after_agy.meta["cmd:env"]["AGY_CLI_FORCE_FILE_TOKEN_STORAGE"], "1");
}

async fn held_wake_notified() -> bool {
    tokio::time::timeout(std::time::Duration::from_millis(50), crate::backend::reactive::held_jekt_wake().notified()).await.is_ok()
}

#[tokio::test]
async fn linking_an_invalid_or_expired_api_key_keeps_failure_and_held_message_while_valid_unknown_and_plan_clear_both() {
    let mut h = harness();

    let accounts = vec![
        ("acct-key-invalid", "anthropic", "api_key", "invalid"),
        ("acct-key-expired", "anthropic", "api_key", "expired"),
        ("acct-key-valid", "anthropic", "api_key", "valid"),
        ("acct-key-unknown", "anthropic", "api_key", "unknown"),
        ("acct-plan-oauth", "claude", "oauth", "valid"),
    ];
    for (id, provider, kind, status) in accounts {
        let account = IdentityAccount {
            id: id.into(),
            name: id.into(),
            provider: provider.into(),
            kind: kind.into(),
            display_name: id.into(),
            secret_ref: SecretRef::PlaintextDev { plaintext_dev: "secret".into() },
            context: json!({}),
            status: status.into(),
            created_at: 0,
            updated_at: 0,
        };
        h.state.mstore.identity_upsert(&account).unwrap();
        h.state.identity_store.identity_upsert(&account).unwrap();
    }

    // Helper to create an agent pane with a stored auth failure
    let make_pane = |h: &Harness, agent_id: &str| -> String {
        h.agent(agent_id, agent_id);
        let blk_id = uuid::Uuid::new_v4().to_string();
        let mut block = Block { oid: blk_id.clone(), ..Default::default() };
        block.meta.insert("view".to_string(), json!("agent"));
        block.meta.insert("agentId".to_string(), json!(agent_id));
        block.meta.insert("agentProvider".to_string(), json!("claude"));
        block.meta.insert("agent:last_failure".to_string(), json!({ "code": "auth", "title": "Not signed in" }));
        h.state.mstore.insert(&mut block).unwrap();

        let tab = Tab { oid: format!("tab-{agent_id}"), blockids: vec![blk_id.clone()], ..Default::default() };
        h.state.mstore.insert(&mut tab.clone()).unwrap();
        blk_id
    };

    // 1. Linking an invalid key keeps stored failure and held message
    let blk_invalid = make_pane(&h, "agent-bad-invalid");
    let _ = held_wake_notified().await;
    h.call(COMMAND_LINK_AGENT_IDENTITY, json!({ "agent_id": "agent-bad-invalid", "account_id": "acct-key-invalid", "provider": "anthropic" }))
        .await
        .unwrap();
    let after_invalid: Block = h.state.mstore.must_get(&blk_invalid).unwrap();
    assert!(after_invalid.meta.get("agent:last_failure").is_some(), "an invalid key link keeps stored auth failure");
    assert!(!held_wake_notified().await, "an invalid key link does not wake held messages");

    // 2. Linking an expired key keeps stored failure and held message
    let blk_expired = make_pane(&h, "agent-bad-expired");
    let _ = held_wake_notified().await;
    h.call(COMMAND_LINK_AGENT_IDENTITY, json!({ "agent_id": "agent-bad-expired", "account_id": "acct-key-expired", "provider": "anthropic" }))
        .await
        .unwrap();
    let after_expired: Block = h.state.mstore.must_get(&blk_expired).unwrap();
    assert!(after_expired.meta.get("agent:last_failure").is_some(), "an expired key link keeps stored auth failure");
    assert!(!held_wake_notified().await, "an expired key link does not wake held messages");

    // 3. Linking a working key clears failure and wakes held message
    let blk_valid = make_pane(&h, "agent-good-valid");
    let _ = held_wake_notified().await;
    h.call(COMMAND_LINK_AGENT_IDENTITY, json!({ "agent_id": "agent-good-valid", "account_id": "acct-key-valid", "provider": "anthropic" }))
        .await
        .unwrap();
    let after_valid: Block = h.state.mstore.must_get(&blk_valid).unwrap();
    assert!(after_valid.meta.get("agent:last_failure").is_none(), "a valid key link clears stored auth failure");
    assert!(held_wake_notified().await, "a valid key link wakes held messages");

    // 4. Linking an unchecked (unknown) key clears failure and wakes held message
    let blk_unknown = make_pane(&h, "agent-good-unknown");
    let _ = held_wake_notified().await;
    h.call(COMMAND_LINK_AGENT_IDENTITY, json!({ "agent_id": "agent-good-unknown", "account_id": "acct-key-unknown", "provider": "anthropic" }))
        .await
        .unwrap();
    let after_unknown: Block = h.state.mstore.must_get(&blk_unknown).unwrap();
    assert!(after_unknown.meta.get("agent:last_failure").is_none(), "an unchecked key link clears stored auth failure");
    assert!(held_wake_notified().await, "an unchecked key link wakes held messages");

    // 5. Plan sign-in is unchanged: linking an oauth plan clears failure and wakes held message
    let blk_plan = make_pane(&h, "agent-good-plan");
    let _ = held_wake_notified().await;
    h.call(COMMAND_LINK_AGENT_IDENTITY, json!({ "agent_id": "agent-good-plan", "account_id": "acct-plan-oauth", "provider": "claude" }))
        .await
        .unwrap();
    let after_plan: Block = h.state.mstore.must_get(&blk_plan).unwrap();
    assert!(after_plan.meta.get("agent:last_failure").is_none(), "a plan sign-in clears stored auth failure");
    assert!(held_wake_notified().await, "a plan sign-in wakes held messages");

    // 6. Call site 2 (app_api::identity::link_account) with an invalid key keeps failure and held message
    let blk_api_invalid = make_pane(&h, "agent-api-invalid");
    let _ = held_wake_notified().await;
    crate::server::app_api::link_account(&h.state, "agent-api-invalid", ("acct-key-invalid", false), "anthropic", false)
        .await
        .unwrap();
    let after_api_invalid: Block = h.state.mstore.must_get(&blk_api_invalid).unwrap();
    assert!(after_api_invalid.meta.get("agent:last_failure").is_some(), "link_account with an invalid key keeps stored auth failure");
    assert!(!held_wake_notified().await, "link_account with an invalid key does not wake held messages");

    // 7. Call site 2 (app_api::identity::link_account) with a working key clears failure and wakes held message
    let blk_api_valid = make_pane(&h, "agent-api-valid");
    let _ = held_wake_notified().await;
    crate::server::app_api::link_account(&h.state, "agent-api-valid", ("acct-key-valid", true), "anthropic", false)
        .await
        .unwrap();
    let after_api_valid: Block = h.state.mstore.must_get(&blk_api_valid).unwrap();
    assert!(after_api_valid.meta.get("agent:last_failure").is_none(), "link_account with a working key clears stored auth failure");
    assert!(held_wake_notified().await, "link_account with a working key wakes held messages");

    // 8. Call site 2 (app_api::identity::link_account) with an unchecked key clears failure and wakes held message
    let blk_api_unknown = make_pane(&h, "agent-api-unknown");
    let _ = held_wake_notified().await;
    crate::server::app_api::link_account(&h.state, "agent-api-unknown", ("acct-key-unknown", false), "anthropic", false)
        .await
        .unwrap();
    let after_api_unknown: Block = h.state.mstore.must_get(&blk_api_unknown).unwrap();
    assert!(after_api_unknown.meta.get("agent:last_failure").is_none(), "link_account with an unchecked key clears stored auth failure");
    assert!(held_wake_notified().await, "link_account with an unchecked key wakes held messages");
}

#[tokio::test]
async fn an_agent_pane_blocked_at_launch_on_sign_in_updates_state_on_link_and_key_replacement() {
    let mut h = harness();

    let accounts = vec![
        ("acct-key-valid-lb", "anthropic", "api_key", "valid"),
        ("acct-key-unknown-lb", "anthropic", "api_key", "unknown"),
        ("acct-key-invalid-lb", "anthropic", "api_key", "invalid"),
        ("acct-plan-oauth-lb", "claude", "oauth", "valid"),
    ];
    for (id, provider, kind, status) in accounts {
        let account = IdentityAccount {
            id: id.into(),
            name: id.into(),
            provider: provider.into(),
            kind: kind.into(),
            display_name: id.into(),
            secret_ref: SecretRef::PlaintextDev { plaintext_dev: "secret".into() },
            context: json!({}),
            status: status.into(),
            created_at: 0,
            updated_at: 0,
        };
        h.state.mstore.identity_upsert(&account).unwrap();
        h.state.identity_store.identity_upsert(&account).unwrap();
    }

    let make_blocked_pane = |h: &Harness, agent_id: &str, provider: &str| -> String {
        h.agent(agent_id, agent_id);
        let blk_id = uuid::Uuid::new_v4().to_string();
        let mut block = Block { oid: blk_id.clone(), ..Default::default() };
        block.meta.insert("view".to_string(), json!("agent"));
        block.meta.insert("agentId".to_string(), json!(agent_id));
        block.meta.insert("agentProvider".to_string(), json!(provider));
        block.meta.insert(crate::backend::agent_state::LAUNCH_BLOCKED_META_KEY.to_string(), json!(crate::backend::agent_state::LAUNCH_BLOCKED_SIGN_IN));
        block.meta.insert(crate::backend::agent_state::LAUNCH_BLOCKED_AT_META_KEY.to_string(), json!(1_000_u64));
        h.state.mstore.insert(&mut block).unwrap();

        let tab = Tab { oid: format!("tab-{agent_id}"), blockids: vec![blk_id.clone()], ..Default::default() };
        h.state.mstore.insert(&mut tab.clone()).unwrap();
        crate::backend::agent_state::test_support::register_stub(&blk_id, crate::backend::blockcontroller::BLOCK_CONTROLLER_PERSISTENT, crate::backend::blockcontroller::STATUS_INIT, false);
        blk_id
    };

    let now = 2_000_u64;

    // 1. Linking a key (unchecked/unknown or valid) clears the mark; state is not SignedOut
    let blk_key = make_blocked_pane(&h, "agent-key-lb", "claude");
    assert_eq!(crate::backend::agent_state::current_state_at(&h.state.mstore, &blk_key, now), Some(crate::backend::agent_state::AgentState::SignedOut));
    h.call(COMMAND_LINK_AGENT_IDENTITY, json!({ "agent_id": "agent-key-lb", "account_id": "acct-key-unknown-lb", "provider": "anthropic" })).await.unwrap();
    assert_ne!(crate::backend::agent_state::current_state_at(&h.state.mstore, &blk_key, now), Some(crate::backend::agent_state::AgentState::SignedOut));
    let after_key: Block = h.state.mstore.must_get(&blk_key).unwrap();
    assert!(after_key.meta.get(crate::backend::agent_state::LAUNCH_BLOCKED_META_KEY).is_none(), "mark removed on key link");

    // 2. Plan sign-in (linking oauth plan account) clears the mark; state is not SignedOut
    let blk_plan = make_blocked_pane(&h, "agent-plan-lb", "claude");
    assert_eq!(crate::backend::agent_state::current_state_at(&h.state.mstore, &blk_plan, now), Some(crate::backend::agent_state::AgentState::SignedOut));
    h.call(COMMAND_LINK_AGENT_IDENTITY, json!({ "agent_id": "agent-plan-lb", "account_id": "acct-plan-oauth-lb", "provider": "claude" })).await.unwrap();
    assert_ne!(crate::backend::agent_state::current_state_at(&h.state.mstore, &blk_plan, now), Some(crate::backend::agent_state::AgentState::SignedOut));
    let after_plan: Block = h.state.mstore.must_get(&blk_plan).unwrap();
    assert!(after_plan.meta.get(crate::backend::agent_state::LAUNCH_BLOCKED_META_KEY).is_none(), "mark removed on plan sign-in");

    // 3. Linking a bad key keeps the mark; state still is SignedOut
    let blk_bad = make_blocked_pane(&h, "agent-bad-lb", "claude");
    assert_eq!(crate::backend::agent_state::current_state_at(&h.state.mstore, &blk_bad, now), Some(crate::backend::agent_state::AgentState::SignedOut));
    h.call(COMMAND_LINK_AGENT_IDENTITY, json!({ "agent_id": "agent-bad-lb", "account_id": "acct-key-invalid-lb", "provider": "anthropic" })).await.unwrap();
    assert_eq!(crate::backend::agent_state::current_state_at(&h.state.mstore, &blk_bad, now), Some(crate::backend::agent_state::AgentState::SignedOut));
    let after_bad: Block = h.state.mstore.must_get(&blk_bad).unwrap();
    assert!(after_bad.meta.get(crate::backend::agent_state::LAUNCH_BLOCKED_META_KEY).is_some(), "bad key keeps mark");

    // 4. Unlink keeps the mark; state still is SignedOut
    let blk_unlink = make_blocked_pane(&h, "agent-unlink-lb", "claude");
    assert_eq!(crate::backend::agent_state::current_state_at(&h.state.mstore, &blk_unlink, now), Some(crate::backend::agent_state::AgentState::SignedOut));
    h.call(COMMAND_UNLINK_AGENT_IDENTITY, json!({ "agent_id": "agent-unlink-lb", "provider": "claude" })).await.unwrap();
    assert_eq!(crate::backend::agent_state::current_state_at(&h.state.mstore, &blk_unlink, now), Some(crate::backend::agent_state::AgentState::SignedOut));
    let after_unlink: Block = h.state.mstore.must_get(&blk_unlink).unwrap();
    assert!(after_unlink.meta.get(crate::backend::agent_state::LAUNCH_BLOCKED_META_KEY).is_some(), "unlink keeps mark");

    // 5. Replacing a refused key on the SAME account lifts the refused sign-in; state is not SignedOut
    let blk_same = make_blocked_pane(&h, "agent-same-lb", "claude");
    let acct_refused = IdentityAccount {
        id: "acct-key-refused-lb".into(),
        name: "acct-key-refused-lb".into(),
        provider: "anthropic".into(),
        kind: "api_key".into(),
        display_name: "acct-key-refused-lb".into(),
        secret_ref: SecretRef::PlaintextDev { plaintext_dev: "bad-secret".into() },
        context: json!({}),
        status: "invalid".into(),
        created_at: 0,
        updated_at: 0,
    };
    h.state.mstore.identity_upsert(&acct_refused).unwrap();
    h.state.identity_store.identity_upsert(&acct_refused).unwrap();
    h.state.identity_store.agent_identity_link("agent-same-lb", "acct-key-refused-lb", "anthropic").unwrap();
    let mut b: Block = h.state.mstore.must_get(&blk_same).unwrap();
    b.meta.insert("agent:run_account".to_string(), json!("acct-key-refused-lb"));
    b.meta.insert("agent:last_failure".to_string(), json!({ "code": "auth", "title": "Refused key" }));
    h.state.mstore.update(&mut b).unwrap();
    assert_eq!(crate::backend::agent_state::current_state_at(&h.state.mstore, &blk_same, now), Some(crate::backend::agent_state::AgentState::SignedOut));

    let caller_ctx = crate::backend::rpc::context::RpcContext {
        agent_id: "agent-same-lb".into(),
        ..Default::default()
    };
    let upsert_req = crate::backend::rpc_types::IdentityAccountUpsertReq {
        agent_id: "agent-same-lb".into(),
        account_id: "acct-key-refused-lb".into(),
        provider: "anthropic".into(),
        name: "acct-key-refused-lb".into(),
        kind: "api_key".into(),
        secret: "new-working-key".into(),
        validate: false,
    };
    crate::server::app_api::identity_account_upsert(&h.state, &caller_ctx, upsert_req).await.unwrap();
    assert_ne!(crate::backend::agent_state::current_state_at(&h.state.mstore, &blk_same, now), Some(crate::backend::agent_state::AgentState::SignedOut));
    let after_same: Block = h.state.mstore.must_get(&blk_same).unwrap();
    assert!(after_same.meta.get("agent:last_failure").is_none(), "stored failure lifted on same-account key replacement");
    assert!(after_same.meta.get(crate::backend::agent_state::LAUNCH_BLOCKED_META_KEY).is_none(), "launch_blocked lifted on same-account key replacement");
}
