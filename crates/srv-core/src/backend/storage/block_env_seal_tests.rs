// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::obj::Block;
use serde_json::json;

const SECRET: &str = "pane-env-canary-0123456789abcdef";

fn identity_store() -> Store {
    let store = Store::open_in_memory().unwrap();
    store.apply_identity_schema_for_tests().unwrap();
    store
}

fn block_with_env(oid: &str) -> Block {
    let mut block = Block { oid: oid.to_string(), ..Default::default() };
    block.meta.insert("view".to_string(), json!("agent"));
    block.meta.insert("cmd:env".to_string(), json!({ "ANTHROPIC_AUTH_TOKEN": SECRET, "FOO": "bar", "EMPTY": "" }));
    block
}

/// What `db_block` holds for the block, as stored.
fn stored(store: &Store, oid: &str) -> Vec<u8> {
    store.conn.lock().unwrap().query_row("SELECT data FROM db_block WHERE oid = ?1", params![oid], |r| r.get(0)).unwrap()
}

fn contains(haystack: &[u8], needle: &str) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle.as_bytes())
}

fn env_of_block(block: &Block) -> serde_json::Value {
    block.meta.get("cmd:env").cloned().unwrap()
}

#[test]
fn a_block_is_stored_with_its_environment_sealed_and_read_back_plain() {
    seal::use_test_key();
    let store = Store::open_in_memory().unwrap();
    let mut block = block_with_env("blk-1");
    store.insert(&mut block).unwrap();

    let data = stored(&store, "blk-1");
    assert!(!contains(&data, SECRET) && !contains(&data, "\"bar\""), "no value of the environment is in the row");
    assert!(contains(&data, PREFIX), "the values are sealed");
    assert!(contains(&data, "\"EMPTY\":\"\""), "an empty value stays as it is");
    assert!(contains(&data, "\"view\":\"agent\""), "the rest of the meta is untouched");

    let read: Block = store.must_get("blk-1").unwrap();
    assert_eq!(env_of_block(&read), json!({ "ANTHROPIC_AUTH_TOKEN": SECRET, "FOO": "bar", "EMPTY": "" }));
    let raw = store.get_raw("block", "blk-1").unwrap().unwrap();
    assert_eq!(raw["meta"]["cmd:env"]["ANTHROPIC_AUTH_TOKEN"], SECRET);
    let all: Vec<Block> = store.get_all().unwrap();
    assert_eq!(env_of_block(&all[0])["ANTHROPIC_AUTH_TOKEN"], SECRET);
}

#[test]
fn an_update_and_a_raw_update_keep_the_environment_sealed() {
    seal::use_test_key();
    let store = Store::open_in_memory().unwrap();
    let mut block = block_with_env("blk-1");
    store.insert(&mut block).unwrap();

    // A write-back of what was read (already plain in memory) is sealed again, not stored plain.
    let mut read: Block = store.must_get("blk-1").unwrap();
    read.meta.insert("view".to_string(), json!("term"));
    store.update(&mut read).unwrap();
    assert!(!contains(&stored(&store, "blk-1"), SECRET));

    let mut raw = store.get_raw("block", "blk-1").unwrap().unwrap();
    raw["meta"]["cmd:env"]["FOO"] = json!("changed-value-xyz");
    store.update_raw("block", "blk-1", &raw).unwrap();
    let data = stored(&store, "blk-1");
    assert!(!contains(&data, "changed-value-xyz") && !contains(&data, SECRET));
    let again: Block = store.must_get("blk-1").unwrap();
    assert_eq!(env_of_block(&again)["FOO"], "changed-value-xyz");
    assert_eq!(env_of_block(&again)["ANTHROPIC_AUTH_TOKEN"], SECRET);
}

#[test]
fn a_sealed_value_is_bound_to_its_pane_and_variable() {
    seal::use_test_key();
    let key = seal::cached().unwrap();
    let cell = seal_one(&key, "blk-1", "FOO", SECRET).unwrap();
    assert_eq!(open_one(&key, "blk-1", "FOO", &cell).unwrap(), SECRET);
    assert!(open_one(&key, "blk-2", "FOO", &cell).is_err(), "another pane");
    assert!(open_one(&key, "blk-1", "BAR", &cell).is_err(), "another variable");
}

#[test]
fn a_value_the_key_cannot_open_is_returned_as_stored_not_blank() {
    seal::use_test_key();
    let store = Store::open_in_memory().unwrap();
    let key = seal::cached().unwrap();
    let foreign = seal_one(&key, "other-block", "FOO", SECRET).unwrap();
    let data = serde_json::to_vec(&json!({ "oid": "blk-1", "otype": "block", "version": 1, "meta": { "cmd:env": { "FOO": foreign.clone() } } })).unwrap();
    store.conn.lock().unwrap().execute("INSERT INTO db_block (oid, version, data) VALUES ('blk-1', 1, ?1)", params![data]).unwrap();

    let read: Block = store.must_get("blk-1").unwrap();
    assert_eq!(env_of_block(&read)["FOO"], foreign.as_str(), "kept, so a block written back keeps it");
    let mut write_back = read;
    store.update(&mut write_back).unwrap();
    let after: Block = store.must_get("blk-1").unwrap();
    assert_eq!(env_of_block(&after)["FOO"], foreign.as_str());
}

#[test]
fn the_boot_pass_seals_the_environment_of_blocks_stored_plain_and_does_nothing_twice() {
    seal::use_test_key();
    let store = Store::open_in_memory().unwrap();
    let plain = serde_json::to_vec(&json!({
        "oid": "blk-old", "otype": "block", "version": 1, "meta": { "view": "agent", "cmd:env": { "ANTHROPIC_AUTH_TOKEN": SECRET } }
    }))
    .unwrap();
    store.conn.lock().unwrap().execute("INSERT INTO db_block (oid, version, data) VALUES ('blk-old', 1, ?1)", params![plain]).unwrap();
    let version_before: i64 = store.conn.lock().unwrap().query_row("SELECT version FROM db_block WHERE oid = 'blk-old'", [], |r| r.get(0)).unwrap();

    let vault = identity_store();
    assert_eq!(store.seal_agent_envs(&vault).unwrap(), 1);
    let data = stored(&store, "blk-old");
    assert!(!contains(&data, SECRET) && contains(&data, PREFIX));
    let version_after: i64 = store.conn.lock().unwrap().query_row("SELECT version FROM db_block WHERE oid = 'blk-old'", [], |r| r.get(0)).unwrap();
    assert_eq!(version_before, version_after, "the block is the same: no version bump");
    let read: Block = store.must_get("blk-old").unwrap();
    assert_eq!(env_of_block(&read)["ANTHROPIC_AUTH_TOKEN"], SECRET);
    assert!(
        super::super::seal_boot::compaction_marker_in(&store.conn.lock().unwrap(), super::super::seal_boot::ENV_MARKER_TABLE).unwrap() > 0,
        "the rewrite that scrubs the file is recorded"
    );
    assert_eq!(store.seal_agent_envs(&vault).unwrap(), 0, "a second pass has nothing to do");
}

#[test]
fn a_raw_update_seals_for_the_row_it_is_stored_under_whatever_oid_the_value_says() {
    seal::use_test_key();
    let store = Store::open_in_memory().unwrap();
    let mut block = block_with_env("blk-1");
    store.insert(&mut block).unwrap();

    // A replacement object with no oid, and one naming another pane: both are stored sealed, for blk-1.
    for claimed in [None, Some("some-other-block")] {
        let mut value = json!({ "otype": "block", "version": 1, "meta": { "view": "agent", "cmd:env": { "FOO": "replaced-secret-123" } } });
        if let Some(oid) = claimed {
            value["oid"] = json!(oid);
        }
        store.update_raw("block", "blk-1", &value).unwrap();
        let data = stored(&store, "blk-1");
        assert!(!contains(&data, "replaced-secret-123"), "stored sealed ({claimed:?})");
        assert!(contains(&data, PREFIX));
        let raw = store.get_raw("block", "blk-1").unwrap().unwrap();
        assert_eq!(raw["meta"]["cmd:env"]["FOO"], "replaced-secret-123", "read back plain ({claimed:?})");
        let typed: Block = store.must_get("blk-1").unwrap();
        assert_eq!(typed.oid, "blk-1");
        assert_eq!(env_of_block(&typed)["FOO"], "replaced-secret-123");
    }
}

#[test]
fn a_raw_read_opens_with_the_row_id_not_the_one_in_the_stored_value() {
    seal::use_test_key();
    let store = Store::open_in_memory().unwrap();
    let key = seal::cached().unwrap();
    let cell = seal_one(&key, "blk-1", "FOO", SECRET).unwrap();
    // A row whose stored value carries no oid (or another one): the row id decides.
    let data = serde_json::to_vec(&json!({ "otype": "block", "version": 1, "meta": { "cmd:env": { "FOO": cell } } })).unwrap();
    store.conn.lock().unwrap().execute("INSERT INTO db_block (oid, version, data) VALUES ('blk-1', 1, ?1)", params![data]).unwrap();
    let raw = store.get_raw("block", "blk-1").unwrap().unwrap();
    assert_eq!(raw["meta"]["cmd:env"]["FOO"], SECRET);
}

#[test]
fn the_json_string_form_of_cmd_env_is_sealed_and_kept_a_string() {
    seal::use_test_key();
    let store = Store::open_in_memory().unwrap();
    let mut block = Block { oid: "blk-1".to_string(), ..Default::default() };
    block.meta.insert("cmd:env".to_string(), json!(format!("{{\"ANTHROPIC_AUTH_TOKEN\":\"{SECRET}\"}}")));
    store.insert(&mut block).unwrap();

    let data = stored(&store, "blk-1");
    assert!(!contains(&data, SECRET) && contains(&data, PREFIX));
    let read: Block = store.must_get("blk-1").unwrap();
    let text = read.meta.get("cmd:env").and_then(|v| v.as_str()).expect("still a string");
    let parsed: serde_json::Value = serde_json::from_str(text).unwrap();
    assert_eq!(parsed["ANTHROPIC_AUTH_TOKEN"], SECRET);
}

#[test]
fn a_block_holding_a_sealed_and_a_plain_value_is_still_sealed_by_the_boot_pass() {
    seal::use_test_key();
    let store = Store::open_in_memory().unwrap();
    let key = seal::cached().unwrap();
    let sealed_before = seal_one(&key, "blk-mixed", "OLD", "old-secret-value").unwrap();
    let data = serde_json::to_vec(&json!({
        "oid": "blk-mixed", "otype": "block", "version": 1, "meta": { "cmd:env": { "OLD": sealed_before.clone(), "NEW": SECRET } }
    }))
    .unwrap();
    store.conn.lock().unwrap().execute("INSERT INTO db_block (oid, version, data) VALUES ('blk-mixed', 1, ?1)", params![data]).unwrap();
    let vault = identity_store();
    assert_eq!(store.seal_agent_envs(&vault).unwrap(), 1);
    let data = stored(&store, "blk-mixed");
    assert!(!contains(&data, SECRET), "the plain value is sealed");
    assert!(contains(&data, &sealed_before), "the one sealed earlier is untouched");
}

#[test]
fn a_value_sealed_for_another_pane_is_named_as_unopened() {
    seal::use_test_key();
    let key = seal::cached().unwrap();
    let foreign = seal_one(&key, "other-block", "FOO", SECRET).unwrap();
    let mut meta = crate::backend::obj::MetaMapType::new();
    meta.insert("cmd:env".to_string(), json!({ "A": "plain", "FOO": foreign }));
    assert_eq!(unopened_var(&meta).as_deref(), Some("FOO"));
    meta.insert("cmd:env".to_string(), json!({ "A": "plain" }));
    assert_eq!(unopened_var(&meta), None);
}

#[test]
fn another_kind_of_object_is_never_touched() {
    seal::use_test_key();
    let mut value = json!({ "oid": "t-1", "otype": "tab", "meta": { "cmd:env": { "FOO": "bar" } } });
    assert_eq!(seal_value("tab", "t-1", &mut value), 0);
    assert_eq!(value["meta"]["cmd:env"]["FOO"], "bar");
}
