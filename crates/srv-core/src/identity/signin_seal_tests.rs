// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Tests for the sealed-sign-in module (SPEC_HARNESS_SIGN_IN_ENCRYPTED_AT_REST_2026_12_13.md).

use std::collections::HashSet;

use super::*;
use crate::backend::vault::seal;

fn store() -> Store {
    seal::use_test_key();
    let store = Store::open_identity_store(Path::new(":memory:")).unwrap();
    store
}

fn dir_with_auth(body: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("auth.json"), body).unwrap();
    dir
}

#[test]
fn a_plain_file_is_migrated_and_materialized_with_the_same_bytes() {
    let store = store();
    let dir = dir_with_auth(r#"{"tokens":{"refresh_token":"r1"}}"#);
    assert!(materialize(&store, "codex", "acct-1", dir.path()).unwrap());
    assert_eq!(
        std::fs::read_to_string(dir.path().join("auth.json")).unwrap(),
        r#"{"tokens":{"refresh_token":"r1"}}"#
    );
    assert!(store.sealed_signin_get("codex", "acct-1", "codex-auth").unwrap().is_some());
    assert!(!has_sealed_marker(dir.path()), "materialized: no marker");
}

#[test]
fn release_seals_and_deletes_the_file_and_leaves_a_marker() {
    let store = store();
    let dir = dir_with_auth("{\"tokens\":{}}");
    materialize(&store, "codex", "acct-1", dir.path()).unwrap();
    release(&store, "codex", "acct-1", dir.path()).unwrap();
    assert!(!dir.path().join("auth.json").exists());
    assert!(has_sealed_marker(dir.path()));
    assert!(store.signin_materialized_list().unwrap().is_empty());
    // And it comes back for the next run.
    assert!(materialize(&store, "codex", "acct-1", dir.path()).unwrap());
    assert_eq!(std::fs::read_to_string(dir.path().join("auth.json")).unwrap(), "{\"tokens\":{}}");
}

#[test]
fn a_refresh_write_is_sealed_over_the_record() {
    let store = store();
    let dir = dir_with_auth("{\"tokens\":{\"n\":1}}");
    materialize(&store, "codex", "acct-1", dir.path()).unwrap();
    std::fs::write(dir.path().join("auth.json"), "{\"tokens\":{\"n\":2}}").unwrap();
    resync(&store, "codex", "acct-1", dir.path()).unwrap();
    let sealed = store.sealed_signin_get("codex", "acct-1", "codex-auth").unwrap().unwrap();
    assert_eq!(open_text("codex", "acct-1", "codex-auth", &sealed).unwrap(), "{\"tokens\":{\"n\":2}}");
    assert!(dir.path().join("auth.json").exists(), "stays materialized for the run");
}

#[test]
fn the_startup_sweep_cleans_what_a_crash_left() {
    let store = store();
    let dir = dir_with_auth("{\"tokens\":{}}");
    materialize(&store, "codex", "acct-1", dir.path()).unwrap();
    // A crash: the journal and the file remain.
    assert!(dir.path().join("auth.json").exists());
    std::fs::write(dir.path().join("auth.json"), "{\"tokens\":{\"after\":\"crash\"}}").unwrap();
    assert_eq!(sweep_startup(&store), 1);
    assert!(!dir.path().join("auth.json").exists());
    assert!(has_sealed_marker(dir.path()));
    let sealed = store.sealed_signin_get("codex", "acct-1", "codex-auth").unwrap().unwrap();
    assert_eq!(open_text("codex", "acct-1", "codex-auth", &sealed).unwrap(), "{\"tokens\":{\"after\":\"crash\"}}");
}

#[test]
fn a_file_in_use_stays_and_an_idle_one_is_released() {
    let store = store();
    let a = dir_with_auth("{\"tokens\":{\"a\":1}}");
    let b = dir_with_auth("{\"tokens\":{\"b\":1}}");
    materialize(&store, "codex", "acct-a", a.path()).unwrap();
    materialize(&store, "codex", "acct-b", b.path()).unwrap();
    let mut in_use = HashSet::new();
    in_use.insert(a.path().to_string_lossy().to_string());
    release_unused_after(&store, &in_use, 0);
    assert!(a.path().join("auth.json").exists());
    assert!(!b.path().join("auth.json").exists());
    assert!(has_sealed_marker(b.path()));
}

#[test]
fn the_config_merge_keeps_other_keys_and_forces_the_file_store() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("config.toml"),
        "# mine\nmodel = \"gpt-5\"\ncli_auth_credentials_store = \"keyring\"\n",
    )
    .unwrap();
    ensure_file_store(dir.path());
    let text = std::fs::read_to_string(dir.path().join("config.toml")).unwrap();
    assert!(text.contains("model = \"gpt-5\""), "{text}");
    assert!(text.contains("cli_auth_credentials_store = \"file\""), "{text}");
    assert!(!text.contains("keyring"), "{text}");
    ensure_file_store(dir.path());
    let again = std::fs::read_to_string(dir.path().join("config.toml")).unwrap();
    assert_eq!(text, again);
}

#[test]
fn another_accounts_sealed_value_cannot_be_opened() {
    let store = store();
    let dir = dir_with_auth("{\"tokens\":{}}");
    materialize(&store, "codex", "acct-1", dir.path()).unwrap();
    release(&store, "codex", "acct-1", dir.path()).unwrap();
    let sealed = store.sealed_signin_get("codex", "acct-1", "codex-auth").unwrap().unwrap();
    assert!(open_text("codex", "acct-2", "codex-auth", &sealed).is_err());
    assert!(open_text("codex", "acct-1", "claude-auth", &sealed).is_err());
}

#[test]
fn a_provider_with_no_files_does_nothing() {
    let store = store();
    let dir = dir_with_auth("{}");
    assert!(!materialize(&store, "claude", "acct-1", dir.path()).unwrap());
    assert!(dir.path().join("auth.json").exists());
}

#[test]
fn a_release_with_the_file_gone_is_a_sign_out_and_drops_the_record() {
    let store = store();
    let dir = dir_with_auth("{\"tokens\":{}}");
    materialize(&store, "codex", "acct-1", dir.path()).unwrap();
    std::fs::remove_file(dir.path().join("auth.json")).unwrap();
    forget_if_signed_out(&store, "codex", "acct-1", dir.path());
    assert!(store.sealed_signin_get("codex", "acct-1", "codex-auth").unwrap().is_none());
    assert!(!materialize(&store, "codex", "acct-1", dir.path()).unwrap(), "signed out: nothing to restore");
}

#[test]
fn a_config_with_tables_gets_the_setting_before_the_first_table() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("config.toml"),
        "model = \"gpt-5\"\n\n[mcp_servers.agentmux]\ncli_auth_credentials_store = \"keyring\"\n",
    )
    .unwrap();
    ensure_file_store(dir.path());
    let text = std::fs::read_to_string(dir.path().join("config.toml")).unwrap();
    let top = text.find("cli_auth_credentials_store = \"file\"").expect("a top-level setting");
    let table = text.find("[mcp_servers.agentmux]").expect("the table");
    assert!(top < table, "the setting must be top-level, before the table: {text}");
    assert!(text.contains("cli_auth_credentials_store = \"keyring\""), "the table's own key is kept: {text}");
}

#[test]
fn a_fresh_journal_row_is_not_released_before_the_controller_is_running() {
    let store = store();
    let dir = dir_with_auth("{\"tokens\":{}}");
    materialize(&store, "codex", "acct-1", dir.path()).unwrap();
    release_unused(&store, &HashSet::new());
    assert!(dir.path().join("auth.json").exists(), "the grace period keeps a just-materialized file");
}

#[test]
fn a_file_that_is_back_after_a_removal_event_is_not_a_sign_out() {
    let store = store();
    let dir = dir_with_auth("{\"tokens\":{}}");
    materialize(&store, "codex", "acct-1", dir.path()).unwrap();
    // The CLI replaced the file by remove-and-create, so its removal is not a sign-out.
    forget_if_signed_out(&store, "codex", "acct-1", dir.path());
    assert!(store.sealed_signin_get("codex", "acct-1", "codex-auth").unwrap().is_some());
}

#[test]
fn a_store_without_the_sealed_tables_is_an_error_not_a_silent_pass() {
    // The objects store has neither the sealed tables nor the Vault tables; production passes the
    // identity store (state.identity_store), and this pins the difference.
    let store = Store::open_in_memory().unwrap();
    let dir = dir_with_auth("{\"tokens\":{}}");
    assert!(materialize(&store, "codex", "acct-1", dir.path()).is_err(), "a store without the tables must not look like a sealed sign-in");
}

#[test]
fn a_second_materialize_leaves_a_file_another_run_has_open_alone() {
    let store = store();
    let dir = dir_with_auth("{\"tokens\":{\"v\":1}}");
    materialize(&store, "codex", "acct-1", dir.path()).unwrap();
    std::fs::write(dir.path().join("auth.json"), "{\"tokens\":{\"v\":2}}").unwrap();
    materialize(&store, "codex", "acct-1", dir.path()).unwrap();
    let on_disk = std::fs::read_to_string(dir.path().join("auth.json")).unwrap();
    assert!(on_disk.contains("\"v\":2"), "the open file keeps what the CLI wrote: {on_disk}");
}

#[test]
fn a_journal_row_left_after_a_release_does_not_drop_the_only_sealed_copy() {
    let store = store();
    let dir = dir_with_auth("{\"tokens\":{}}");
    materialize(&store, "codex", "acct-1", dir.path()).unwrap();
    release(&store, "codex", "acct-1", dir.path()).unwrap();
    assert!(has_sealed_marker(dir.path()));
    // A crash after the delete but before the journal clear leaves exactly this row.
    store.signin_materialized_put("codex", "acct-1", "codex-auth", dir.path().to_str().unwrap()).unwrap();
    sweep_startup(&store);
    assert!(store.sealed_signin_get("codex", "acct-1", "codex-auth").unwrap().is_some(), "the marker says the sealed copy is the only one");
    assert!(store.signin_materialized_list().unwrap().is_empty());
}

#[test]
fn a_second_materialize_restarts_the_release_grace() {
    let store = store();
    let dir = dir_with_auth("{\"tokens\":{}}");
    materialize(&store, "codex", "acct-1", dir.path()).unwrap();
    let first = store.signin_materialized_list().unwrap()[0].4;
    std::thread::sleep(std::time::Duration::from_millis(2));
    materialize(&store, "codex", "acct-1", dir.path()).unwrap();
    let second = store.signin_materialized_list().unwrap()[0].4;
    assert!(second >= first, "the row is refreshed for the new run");
    release_unused(&store, &HashSet::new());
    assert!(dir.path().join("auth.json").exists(), "the new run keeps its grace window");
}

#[test]
fn a_row_with_no_file_keeps_the_sealed_record() {
    let store = store();
    let dir = dir_with_auth("{\"tokens\":{}}");
    materialize(&store, "codex", "acct-1", dir.path()).unwrap();
    // A crash after the journal row was written and before the file existed: no file, no marker.
    std::fs::remove_file(dir.path().join("auth.json")).unwrap();
    std::fs::remove_file(dir.path().join("auth.json.sealed")).ok();
    store.signin_materialized_put("codex", "acct-1", "codex-auth", dir.path().to_str().unwrap()).unwrap();
    sweep_startup(&store);
    assert!(store.sealed_signin_get("codex", "acct-1", "codex-auth").unwrap().is_some(), "the sealed record is the only copy");
    assert!(store.signin_materialized_list().unwrap().is_empty(), "the row is cleared");
}

#[test]
fn an_empty_or_unreadable_file_keeps_the_sealed_record_and_the_row() {
    let store = store();
    let dir = dir_with_auth("{\"tokens\":{}}");
    materialize(&store, "codex", "acct-1", dir.path()).unwrap();
    std::fs::write(dir.path().join("auth.json"), "").unwrap();
    sweep_startup(&store);
    assert!(store.sealed_signin_get("codex", "acct-1", "codex-auth").unwrap().is_some(), "an empty file is not a sign-out");
    assert_eq!(store.signin_materialized_list().unwrap().len(), 1, "the row is kept for the next pass");
}

#[test]
fn a_released_codex_sign_in_still_says_which_workspace_it_is_for() {
    let store = store();
    let dir = dir_with_auth(r#"{"tokens":{"account_id":"ws-one"}}"#);
    materialize(&store, "codex", "acct-1", dir.path()).unwrap();
    release(&store, "codex", "acct-1", dir.path()).unwrap();
    assert!(!dir.path().join("auth.json").exists());
    let workspace = crate::identity::account_identity_files::codex_workspace(dir.path().to_str().unwrap());
    assert_eq!(workspace.as_deref(), Some("ws-one"));
}

#[test]
fn a_sign_in_made_just_before_a_run_is_not_written_over() {
    let store = store();
    let dir = dir_with_auth("{\"tokens\":{\"v\":1}}");
    materialize(&store, "codex", "acct-1", dir.path()).unwrap();
    release(&store, "codex", "acct-1", dir.path()).unwrap();
    // Signed in again: the CLI wrote its file, and nothing has sealed it yet.
    std::fs::write(dir.path().join("auth.json"), "{\"tokens\":{\"v\":2}}").unwrap();
    assert!(materialize(&store, "codex", "acct-1", dir.path()).unwrap());
    assert_eq!(std::fs::read_to_string(dir.path().join("auth.json")).unwrap(), "{\"tokens\":{\"v\":2}}");
    let sealed = store.sealed_signin_get("codex", "acct-1", "codex-auth").unwrap().unwrap();
    assert_eq!(open_text("codex", "acct-1", "codex-auth", &sealed).unwrap(), "{\"tokens\":{\"v\":2}}");
    assert!(!has_sealed_marker(dir.path()));
}
