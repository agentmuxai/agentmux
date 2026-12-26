// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! The person's ops on a Vault's cloud copy. No run is made here: the runs have their own tests, against a stand-in of
//! the service (`vault::cloud::run`). Every value is invented.

use serde_json::json;

use super::*;
use crate::backend::storage::vault::VaultInfoRow;
use crate::server::tests::test_state;

const VAULT: &str = "vault-made-up";

fn with_vault(on: bool) -> AppState {
    let state = test_state();
    let row = VaultInfoRow { id: VAULT.into(), name: "Work".into(), agents: "all".into(), agent_ids: "[]".into(), position: 1, created_at: 1 };
    state.identity_store.vault_add(&row).unwrap();
    let mut settings = state.config_watcher.get_settings();
    settings.extra.insert(client::SETTING_KEY.to_string(), json!(on));
    state.config_watcher.update_settings(settings);
    state
}

fn vaults(state: &AppState) -> Value {
    op(state, "cloud_status", "").unwrap().0["vaults"].clone()
}

#[tokio::test]
async fn with_the_switch_off_nothing_is_asked_for() {
    let state = with_vault(false);
    for name in ["cloud_once", "cloud_keep"] {
        assert!(op(&state, name, VAULT).unwrap_err().contains(client::SETTING_KEY));
    }
    assert_eq!(vaults(&state), json!([]));
    assert_eq!(op(&state, "cloud_status", "").unwrap().0["available"], false);
}

#[tokio::test]
async fn what_is_asked_of_a_vault_shows_until_it_is_stopped() {
    let state = with_vault(true);
    assert!(op(&state, "cloud_once", "vault-none").unwrap_err().contains("no such Vault"));
    op(&state, "cloud_keep", VAULT).unwrap();
    let line = vaults(&state)[0].clone();
    assert_eq!((&line["id"], &line["keep"], &line["owed"], &line["outcome"]), (&json!(VAULT), &json!(true), &json!(true), &json!("")));
    op(&state, "cloud_stop", VAULT).unwrap();
    let line = vaults(&state)[0].clone();
    assert_eq!((&line["keep"], &line["owed"]), (&json!(false), &json!(false)));
}
