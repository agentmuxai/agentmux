// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::registry::{DefinitionRecord, DefinitionRecordV1, DefinitionStore, Registry};
use serde_json::json;

fn defs() -> (tempfile::TempDir, DefinitionStore) {
    let tmp = tempfile::tempdir().unwrap();
    let store = DefinitionStore::open(tmp.path().join("definitions")).unwrap();
    (tmp, store)
}

fn put(store: &DefinitionStore, id: &str, value: &Value) -> Vec<u8> {
    let bytes = serde_json::to_vec_pretty(value).unwrap();
    std::fs::write(store.root().join(format!("{id}.json")), &bytes).unwrap();
    bytes
}

fn on_disk(store: &DefinitionStore, id: &str) -> Vec<u8> {
    std::fs::read(store.root().join(format!("{id}.json"))).unwrap()
}

/// A record a newer AgentMux wrote: a format this build does not read, and a field it has never seen.
fn newer() -> Value {
    json!({ "schema_version": 2, "data": { "id": "newer", "name": "Nova", "provider": "claude", "added_later": { "x": [1, 2, 3] } } })
}

#[test]
fn a_definition_from_a_newer_agentmux_is_listed_with_why_and_is_left_exactly_as_it_was() {
    let (_t, store) = defs();
    let bytes = put(&store, "newer", &newer());
    assert!(store.list_active().unwrap().is_empty(), "this build does not load it");
    let listed = store.list_unreadable().unwrap();
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_eq!((listed[0].id.as_str(), listed[0].name.as_str(), listed[0].provider.as_str(), listed[0].schema_version), ("newer", "Nova", "claude", Some(2)));
    assert!(listed[0].reason.contains("newer AgentMux") && listed[0].reason.contains("record format 2"), "{}", listed[0].reason);
    assert_eq!(store.unreadable_reason("newer"), Some(listed[0].reason.clone()));
    // Reading it, asking for it and trying to save it again leave the file as the newer build wrote it.
    assert!(store.get("newer").is_err());
    let mut ours = DefinitionRecord { schema_version: 1, data: DefinitionRecordV1 { id: "newer".into(), name: "Renamed".into(), provider: "claude".into(), ..Default::default() } };
    ours.data.slug = "newer".into();
    store.upsert(&ours).unwrap();
    assert_eq!(on_disk(&store, "newer"), bytes, "byte for byte, unknown fields included");
}

#[test]
fn a_damaged_or_incomplete_definition_is_listed_with_why_and_not_touched() {
    let (_t, store) = defs();
    std::fs::write(store.root().join("broken.json"), b"{ \"schema_version\": 1, \"data\": ").unwrap();
    let incomplete = put(&store, "nameless", &json!({ "schema_version": 1, "data": { "id": "nameless", "provider": "claude" } }));
    let listed = store.list_unreadable().unwrap();
    let by_id = |id: &str| listed.iter().find(|r| r.id == id).unwrap_or_else(|| panic!("{id} in {listed:?}"));
    assert!(by_id("broken").reason.contains("damaged"), "{}", by_id("broken").reason);
    assert_eq!(by_id("nameless").provider, "claude");
    assert!(by_id("nameless").reason.contains("incomplete"), "{}", by_id("nameless").reason);
    assert_eq!(on_disk(&store, "nameless"), incomplete);
}

#[test]
fn a_definition_with_an_unknown_field_or_harness_still_loads_and_is_not_called_unreadable() {
    let (_t, store) = defs();
    let bytes = put(&store, "odd", &json!({ "schema_version": 1, "data": { "id": "odd", "name": "Odd", "provider": "a-harness-from-the-future", "future_field": true } }));
    assert_eq!(store.list_active().unwrap().len(), 1);
    assert!(store.list_unreadable().unwrap().is_empty());
    assert_eq!(store.unreadable_reason("odd"), None);
    assert_eq!(on_disk(&store, "odd"), bytes);
}

#[test]
fn an_instance_record_from_a_newer_agentmux_names_the_version_that_wrote_it() {
    let tmp = tempfile::tempdir().unwrap();
    let reg = Registry::open(tmp.path().join("registry")).unwrap();
    let value = json!({ "schema_version": 9, "data": { "instance_id": "inst-1", "instance_name": "Nova", "last_launched_by_version": "0.99.1", "created_by_version": "0.70.0", "later": 1 } });
    let bytes = serde_json::to_vec_pretty(&value).unwrap();
    let path = tmp.path().join("registry").join("inst-1.json");
    std::fs::write(&path, &bytes).unwrap();
    assert!(reg.list_active().unwrap().is_empty());
    let listed = reg.list_unreadable().unwrap();
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_eq!((listed[0].id.as_str(), listed[0].name.as_str()), ("inst-1", "Nova"));
    assert!(listed[0].reason.contains("version 0.99.1") && listed[0].reason.contains("record format 9"), "{}", listed[0].reason);
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
}

#[test]
fn a_record_with_no_format_is_said_to_be_left_alone_and_a_temp_file_is_not_a_record() {
    let (_t, store) = defs();
    put(&store, "formless", &json!({ "data": { "id": "formless", "name": "F", "provider": "claude" } }));
    std::fs::write(store.root().join(".registry-tmp-formless.json"), b"half a write").unwrap();
    let listed = store.list_unreadable().unwrap();
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert!(listed[0].reason.contains("does not touch it"), "{}", listed[0].reason);
}
