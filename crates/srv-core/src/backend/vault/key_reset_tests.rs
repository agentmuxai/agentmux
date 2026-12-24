// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use std::cell::RefCell;

use zeroize::Zeroizing;

use super::*;
use crate::backend::storage::seal_discard::tests::sealed_home;

#[test]
fn only_a_key_that_cannot_be_had_is_reset() {
    let key: Key = Zeroizing::new([1u8; 32]);
    assert!(refusal(true, None).is_some(), "this process still holds it");
    assert!(refusal(false, Some(&key)).is_some(), "the secret store still has it");
    assert!(refusal(false, None).is_none());
}

#[test]
fn a_reset_is_refused_while_another_agentmux_runs_on_the_same_data() {
    assert!(beside_refusal(&[]).is_none());
    let refused = beside_refusal(&["AgentMux 0.60.1 (stable)".to_string()]).unwrap();
    assert!(refused.contains("AgentMux 0.60.1 (stable)") && refused.contains("back the key up"), "{refused}");
}

#[test]
fn only_a_server_that_shares_this_channels_key_is_counted() {
    let record = |pid: u32, channel: &str| (pid, channel.to_string(), format!("on {channel}"));
    let records = [record(1, "stable"), record(2, "headless"), record(3, "local-a"), record(4, "local-b")];
    assert_eq!(holders("stable", &records, &[]), ["on headless", "on stable"]);
    assert_eq!(holders("local-a", &records, &[]), ["on local-a"]);
    assert!(holders("local-c", &records, &[]).is_empty());

    // One with a record is judged by it; one that names no channel shares with stable; one nothing names is counted.
    let writer = |pid: u32, channel: Option<&str>, label: &str| (pid, channel.map(str::to_string), label.to_string());
    let writers = [writer(3, Some(""), "recorded"), writer(9, Some(""), "unnamed"), writer(10, None, "unknown")];
    assert_eq!(holders("", &records, &writers), ["on headless", "on stable", "unknown", "unnamed"]);
    assert_eq!(holders("local-a", &records, &writers), ["on local-a", "unknown"]);
}

#[test]
fn a_reset_without_the_persons_yes_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let identity = Store::open(&dir.path().join("identity-store.db")).unwrap();
    let mstore = Store::open(&dir.path().join("objects.db")).unwrap();
    let refused = reset(&identity, &mstore, false).unwrap_err();
    assert!(refused.contains("yes"), "{refused}");
}

#[test]
fn the_sealed_text_is_kept_before_it_is_removed_and_then_the_new_key_is_made() {
    let (dir, paths) = sealed_home();
    let keep_dir = dir.path().join("shared");
    let installed: RefCell<Option<Key>> = RefCell::new(None);
    let done = reset_in(&paths, None, &keep_dir, 1, &|key| {
        *installed.borrow_mut() = Some(key.clone());
        Ok(())
    })
    .unwrap();
    assert!(installed.borrow().is_some());
    assert_eq!(done.vault_entries, 1);
    assert_eq!(done.discarded.get(&What::AgentToken), Some(&1));
    let kept = std::fs::read_to_string(keep_dir.join(done.kept_file.unwrap())).unwrap();
    let kept: serde_json::Value = serde_json::from_str(&kept).unwrap();
    let items = kept["items"].as_array().unwrap();
    assert!(items.iter().any(|i| i["table"] == "db_agent_tokens" && i["sealed"] == "BgE="));
}

#[test]
fn nothing_is_removed_when_the_discarded_text_cannot_be_kept() {
    let (dir, paths) = sealed_home();
    let before = seal_discard::find(&paths, None).unwrap().len();
    let missing = dir.path().join("no-such-folder");
    let result = reset_in(&paths, None, &missing, 1, &|_| panic!("no key is made"));
    assert!(result.is_err());
    assert_eq!(seal_discard::find(&paths, None).unwrap().len(), before);
}

#[test]
fn a_backup_of_the_new_key_is_not_checked_against_the_entries_left_behind() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("identity-store.db");
    let old: Key = Zeroizing::new([1u8; 32]);
    let conn = rusqlite::Connection::open(&file).unwrap();
    conn.execute_batch(
        "CREATE TABLE db_vault_entries (id TEXT PRIMARY KEY, sealed BLOB NOT NULL);
         CREATE TABLE db_vault_versions (entry_id TEXT, sealed BLOB NOT NULL);",
    )
    .unwrap();
    let add = |table: &str, key: &Key, id: &str| {
        let sealed = seal::seal(key, id, &Default::default()).unwrap();
        conn.execute(&format!("INSERT INTO {table} VALUES (?1, ?2)"), rusqlite::params![id, sealed]).unwrap();
    };
    add("db_vault_entries", &old, "e1");
    add("db_vault_versions", &old, "e1");
    let paths = ProbePaths { home_dir: None, shared_dir: None, extra: vec![file.clone()] };
    let installed: RefCell<Option<Key>> = RefCell::new(None);
    reset_in(&paths, None, dir.path(), 1, &|key| {
        *installed.borrow_mut() = Some(key.clone());
        Ok(())
    })
    .unwrap();
    let new = installed.into_inner().unwrap();
    let probe = |key: &Key| seal_probe::probe_connection(&conn, key).unwrap();

    assert!(probe(&new).passed());
    assert_eq!(probe(&new).checked, 0);
    assert_eq!(probe(&old).checked, 2, "the old key still opens what was left");

    add("db_vault_entries", &new, "e2");
    assert!(probe(&new).passed());
    assert_eq!(probe(&new).checked, 1);
    assert!(!probe(&old).passed(), "what is sealed after the reset is checked");
}
