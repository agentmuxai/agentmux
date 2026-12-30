// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! An agent start-up left stopped because its sign-in was refused starts when that sign-in works again.

use super::*;
use crate::backend::agent_state::RUN_ACCOUNT_META_KEY;
use crate::backend::blockcontroller;
use crate::backend::storage::identities::{IdentityAccount, SecretRef};
use crate::sagas::park_agents_tests::{seed_agent_block, seed_workspace};
use crate::server::app_api::agent_attach::{set_desired, DESIRED_STOPPED};
use crate::server::tests::test_state;

fn signed_out_on(state: &AppState, block_id: &str, account: &str) {
    let meta = serde_json::json!({
        RUN_ACCOUNT_META_KEY: account,
        "agent:last_failure": { "code": "auth", "title": "Login expired", "detail": "d", "retryable": false },
    });
    let map: obj::MetaMapType = serde_json::from_value(meta).unwrap();
    crate::server::service::update_object_meta(&state.mstore, &format!("block:{block_id}"), &map).unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_left_signed_out_at_start_up_starts_when_its_login_works_again() {
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    let dir = tempfile::tempdir().unwrap();
    state
        .id_store
        .identity_upsert(&IdentityAccount {
            id: "acct-back".into(),
            name: "acct-back".into(),
            provider: "claude".into(),
            kind: "oauth".into(),
            display_name: String::new(),
            secret_ref: SecretRef::OAuthConfigDir { dir: dir.path().to_string_lossy().into_owned() },
            context: serde_json::json!({}),
            status: "needs_reauth".into(),
            created_at: 0,
            updated_at: 0,
        })
        .unwrap();
    let back = seed_agent_block(&state, &tabs[0], "ag-signed-out-back").await;
    let stopped = seed_agent_block(&state, &tabs[0], "ag-signed-out-stopped").await;
    for block in [&back, &stopped] {
        signed_out_on(&state, block, "acct-back");
    }
    assert_eq!(crate::server::controller_backstop::run_once(&state).await, 0, "a turn would only fail");
    set_desired(&state, &stopped, DESIRED_STOPPED);

    // The sign-in comes back on disk only, as one made by another program does.
    std::fs::write(dir.path().join(".credentials.json"), r#"{"claudeAiOauth":{"accessToken":"a","refreshToken":"r","expiresAt":4102444800000}}"#).unwrap();
    login_recheck::run(&state, &scan(&state, agentmux_common::time::now_ms_u64()));

    for _ in 0..100 {
        if blockcontroller::get_controller(&back).is_some() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert!(blockcontroller::get_controller(&back).is_some(), "it starts by itself");
    assert!(blockcontroller::get_controller(&stopped).is_none(), "one stopped since stays stopped");
    blockcontroller::delete_controller(&back);
}
