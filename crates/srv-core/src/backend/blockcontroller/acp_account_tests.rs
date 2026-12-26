// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! An agent with a linked account starts on that account's folder or not at all, however it is started.
//! `agent.open`, a click, a restart and a reconnect start through `resync_controller`; a message that finds the
//! agent not running starts it through `ensure_started`.

use std::sync::Arc;

use super::*;
use crate::backend::blockcontroller::msp::MspController;
use crate::backend::blockcontroller::{delete_controller, resync_controller};
use crate::backend::obj::{Block, MetaMapType};
use crate::backend::storage::agents::{test_agent_def, test_agent_instance};
use crate::backend::storage::store::{IdentityAccount, SecretRef, Store};

/// A pane as `agent.open` writes it, for an agent linked to an account: `cmd:env` names the harness's shared
/// folder. `account_here`: whether this channel has the account's row. `recorded`: whether the agent has its
/// definition and launch records (without, only the pane names it). Returns the account's folder too.
fn opened(provider: &str, controller: &str, block_id: &str, account_here: bool, recorded: bool) -> (tempfile::TempDir, Arc<Store>, Arc<Store>, Block, String) {
    let home = tempfile::tempdir().unwrap();
    let mstore = Arc::new(Store::open_in_memory().unwrap());
    // The identity store has its own schema: its links name agents it keeps no row for.
    let identity_store = Arc::new(Store::open_identity_store(&home.path().join("identity-store.db")).unwrap());
    let var = crate::backend::providers::get_provider(provider).unwrap().auth_config_dir_env_var;
    let mut meta = MetaMapType::new();
    for (key, value) in [("view", "agent"), ("agentId", block_id), ("agentProvider", provider), ("controller", controller), ("cmd", "/nonexistent/harness")] {
        meta.insert(key.to_string(), serde_json::json!(value));
    }
    meta.insert("cmd:env".to_string(), serde_json::json!({ var: "/shared/providers/made-up" }));
    let mut block = Block { oid: block_id.to_string(), parentoref: String::new(), version: 0, runtimeopts: None, stickers: None, meta, subblockids: None };
    mstore.insert(&mut block).unwrap();
    if recorded {
        let mut def = test_agent_def(block_id, "Linked", provider, "host", 1, "");
        mstore.agent_def_insert(&mut def).unwrap();
        mstore.instance_create(&test_agent_instance(&format!("inst-{block_id}"), block_id, block_id, 0)).unwrap();
    }
    let dir = home.path().join("account").to_string_lossy().into_owned();
    let account = IdentityAccount {
        id: format!("acct-{block_id}"),
        name: "made-up".to_string(),
        provider: provider.to_string(),
        kind: "oauth".to_string(),
        display_name: String::new(),
        secret_ref: SecretRef::OAuthConfigDir { dir: dir.clone() },
        context: serde_json::json!({}),
        status: "unknown".to_string(),
        created_at: 0,
        updated_at: 0,
    };
    identity_store.identity_upsert(&account).unwrap();
    identity_store.agent_identity_link(block_id, &account.id, provider).unwrap();
    if account_here {
        mstore.identity_upsert(&account).unwrap();
    }
    (home, mstore, identity_store, block, dir)
}

fn controller(mstore: &Arc<Store>, identity_store: &Arc<Store>, block_id: &str) -> AcpController {
    AcpController::new("tab".to_string(), block_id.to_string(), None, None, Some(mstore.clone()), None)
        .with_identity_store(Some(identity_store.clone()))
        .with_id_store(Some(mstore.clone()))
}

fn resync(block: &Block, mstore: &Arc<Store>, identity_store: &Arc<Store>, force: bool) -> Result<(), String> {
    resync_controller(
        block, "tab", None, force, true, None, None, Some(mstore.clone()), None, Some(mstore.clone()), Some(identity_store.clone()),
        None, Arc::from("test-boot"), "test-key", None,
    )
}

#[test]
fn a_start_runs_on_the_linked_folder_not_on_the_one_the_pane_was_opened_with() {
    for (recorded, block_id) in [(true, "linked-folder"), (false, "linked-folder-unrecorded")] {
        let (_home, mstore, identity_store, block, dir) = opened("agy", "acp", block_id, true, recorded);
        let env = controller(&mstore, &identity_store, block_id).start_env(&block.meta).unwrap();
        assert_eq!(env.get("AGENTMUX_AGY_HOME"), Some(&dir), "recorded={recorded}");
        assert_eq!(env.get(crate::backend::agy_signin::FILE_STORAGE_VAR).map(String::as_str), Some("1"), "recorded={recorded}");
    }
}

#[test]
fn a_muse_start_runs_on_the_linked_folder_not_on_the_one_the_pane_was_opened_with() {
    for (recorded, block_id) in [(true, "muse-linked-folder"), (false, "muse-linked-folder-unrecorded")] {
        let (_home, mstore, identity_store, block, dir) = opened("muse", "msp", block_id, true, recorded);
        let ctrl = MspController::new(block_id.to_string(), None, None, Some(mstore.clone()), None)
            .with_identity_store(Some(identity_store.clone()))
            .with_id_store(Some(mstore.clone()));
        let env = ctrl.start_env(&block.meta).unwrap();
        assert_eq!(env.get("XDG_CONFIG_HOME"), Some(&dir), "recorded={recorded}");
        // A later message compares against the same folder, so it does not restart the process.
        assert!(!ctrl.on_another_auth_dir(&block.meta), "recorded={recorded}");
    }
}

#[test]
fn no_way_of_starting_runs_an_agent_whose_linked_account_does_not_resolve() {
    for (provider, session, recorded) in [("agy", "acp", true), ("agy", "acp", false), ("muse", "msp", true), ("muse", "msp", false)] {
        let block_id = format!("unresolved-{provider}-{recorded}");
        let (_home, mstore, identity_store, block, _) = opened(provider, session, &block_id, false, recorded);
        let refused = format!("no credentials for {provider}");
        // `agent.open`, a click and a reconnect (`force` false), then a restart (`force` true).
        for force in [false, true] {
            let why = resync(&block, &mstore, &identity_store, force).unwrap_err();
            assert!(why.contains(&refused), "{block_id} force={force}: {why}");
            delete_controller(&block_id);
        }
        // A message that finds the agent not running.
        if session == "acp" {
            let ctrl = controller(&mstore, &identity_store, &block_id);
            let why = ctrl.ensure_started(block.meta.clone()).unwrap_err();
            assert!(why.contains(&refused), "{why}");
            assert!(!ctrl.is_running());
        }
    }
}
