// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::widget::packages::{read_approvals, write_approvals, Approval, WidgetKind};
use crate::backend::widget::signature::{read_pins, write_pins};
use serde_json::json;

fn approval(hash: &str) -> Approval {
    Approval { hash: hash.into(), kind: WidgetKind::Sandboxed, permissions: vec!["storage".into()], files: Default::default(), approved_at: 7, enabled: true, signer: None }
}

fn on_disk(path: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

#[test]
fn an_approval_this_build_cannot_read_is_left_out_of_the_answer_and_kept_on_disk_through_a_save() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("widget-approvals.json");
    let from_newer = json!({ "hash": "h9", "kind": "a-kind-from-the-future", "permissions": [], "files": {}, "approved_at": 3, "extra_field": [1, 2] });
    let ours = serde_json::to_value(approval("h1")).unwrap();
    std::fs::write(&path, serde_json::to_vec_pretty(&json!({ "pub.new": from_newer, "pub.old": ours })).unwrap()).unwrap();
    let mut read = read_approvals(&path);
    assert_eq!(read.keys().map(String::as_str).collect::<Vec<_>>(), ["pub.old"], "the readable one is not lost with the other");
    // Another widget is approved and the file saved: the entry from the newer build is still there, as it was.
    read.insert("pub.third".into(), approval("h3"));
    write_approvals(&path, &read).unwrap();
    let after = on_disk(&path);
    assert_eq!(after["pub.new"], from_newer, "byte for byte as a value, unknown field included");
    assert_eq!(after["pub.old"], ours);
    assert!(after.get("pub.third").is_some());
    // A readable one that is forgotten is gone; the unreadable one still stays.
    read.remove("pub.old");
    write_approvals(&path, &read).unwrap();
    let after = on_disk(&path);
    assert!(after.get("pub.old").is_none() && after.get("pub.new").is_some());
}

#[test]
fn a_pin_of_the_wrong_type_is_kept_through_a_save_and_a_file_that_is_not_records_is_copied_aside() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("widget-publishers.json");
    std::fs::write(&path, br#"{ "good": "key-a", "odd": { "key": "from a newer build" } }"#).unwrap();
    let mut pins = read_pins(&path);
    assert_eq!(pins.len(), 1);
    pins.insert("added".into(), "key-b".into());
    write_pins(&path, &pins).unwrap();
    let after = on_disk(&path);
    assert_eq!(after["odd"], json!({ "key": "from a newer build" }));
    assert_eq!((after["good"].as_str(), after["added"].as_str()), (Some("key-a"), Some("key-b")));

    // A file that is not a set of records at all is read as empty, and the save does not destroy it.
    std::fs::write(&path, b"[ not, a, map").unwrap();
    assert!(read_pins(&path).is_empty());
    write_pins(&path, &BTreeMap::from([("new".to_string(), "key-c".to_string())])).unwrap();
    assert_eq!(std::fs::read(path.with_file_name("widget-publishers.json.unreadable")).unwrap(), b"[ not, a, map");
    assert_eq!(on_disk(&path)["new"], json!("key-c"));
}

#[test]
fn a_file_that_reads_fine_is_not_copied_aside() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.json");
    std::fs::write(&path, br#"{ "a": "b" }"#).unwrap();
    set_aside_if_unreadable::<BTreeMap<String, String>>(&path);
    assert!(!path.with_file_name("x.json.unreadable").exists());
    set_aside_if_unreadable::<BTreeMap<String, String>>(&dir.path().join("missing.json"));
}

/// A file the person's AgentMux wrote, edited the way a newer AgentMux would: a key on the file, and a key on one record.
fn with_newer_keys(path: &Path, file_key: &str, list_at: Option<&str>) {
    let mut v = on_disk(path);
    v[file_key] = json!({ "from": "a newer AgentMux" });
    if let Some(list) = list_at {
        let first = v[list].as_array_mut().unwrap().first_mut().unwrap();
        first["later_field"] = json!([1, 2, 3]);
    }
    std::fs::write(path, serde_json::to_vec_pretty(&v).unwrap()).unwrap();
}

#[test]
fn recent_ssh_connections_keep_a_newer_builds_keys_through_a_save_and_a_corrupt_file_is_copied_aside() {
    use crate::backend::remote::remotes::record_recent_in;
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let file = home.join("remote-recent.json");
    assert!(record_recent_in(home, "me@alpha", 1_000).unwrap());
    with_newer_keys(&file, "added_later", Some("recent"));
    assert!(record_recent_in(home, "me@beta", 2_000).unwrap());
    let after = on_disk(&file);
    assert_eq!(after["added_later"], json!({ "from": "a newer AgentMux" }));
    let alpha = after["recent"].as_array().unwrap().iter().find(|e| e["name"].as_str().unwrap().contains("alpha")).unwrap();
    assert_eq!(alpha["later_field"], json!([1, 2, 3]), "a key on an entry is kept");
    assert_eq!(after["recent"].as_array().unwrap().len(), 2);

    std::fs::write(&file, b"{ \"recent\": [ { \"name\": ").unwrap();
    assert!(record_recent_in(home, "me@gamma", 3_000).unwrap());
    assert_eq!(std::fs::read(home.join("remote-recent.json.unreadable")).unwrap(), b"{ \"recent\": [ { \"name\": ");
}

#[test]
fn helper_hosts_keep_a_newer_builds_keys_through_a_save() {
    use crate::backend::remote::helper_hosts::remember_in;
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let file = home.join("remote-helper-hosts.json");
    remember_in(home, "me@alpha", "0.60.1").unwrap();
    let mut v = on_disk(&file);
    v["added_later"] = json!(true);
    let host = v["info"].as_object_mut().unwrap().values_mut().next().unwrap();
    host["later_field"] = json!({ "x": 1 });
    std::fs::write(&file, serde_json::to_vec_pretty(&v).unwrap()).unwrap();
    remember_in(home, "me@alpha", "0.60.2").unwrap();
    let after = on_disk(&file);
    assert_eq!(after["added_later"], json!(true));
    let host = after["info"].as_object().unwrap().values().next().unwrap();
    assert_eq!((host["later_field"].clone(), host["helper_version"].as_str()), (json!({ "x": 1 }), Some("0.60.2")), "the known field changes, the unknown one stays");
}

#[test]
fn browser_profiles_keep_a_field_a_newer_build_put_on_a_profile_through_a_save() {
    use crate::backend::browser_profiles_store::{read_profiles, write_profiles, BrowserProfile};
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("browser-profiles.json");
    let mut profile = BrowserProfile { id: "work".into(), name: "Work".into(), color: "#112233".into(), created_at: 5, agents_allowed: false, owner_agent: None };
    write_profiles(&file, &[profile.clone()]).unwrap();
    let mut v = on_disk(&file);
    v[0]["proxy"] = json!({ "host": "proxy.example" });
    std::fs::write(&file, serde_json::to_vec_pretty(&v).unwrap()).unwrap();
    profile.agents_allowed = true;
    profile.name = "Work (renamed)".into();
    write_profiles(&file, &[profile.clone()]).unwrap();
    let after = on_disk(&file);
    assert_eq!(after[0]["proxy"], json!({ "host": "proxy.example" }), "the unknown field is kept");
    assert_eq!((after[0]["name"].as_str(), after[0]["agents_allowed"].as_bool()), (Some("Work (renamed)"), Some(true)));
    assert_eq!(read_profiles(&file).unwrap(), vec![profile]);
}

#[test]
fn a_record_that_is_removed_on_purpose_goes_even_when_this_build_cannot_read_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("widget-approvals.json");
    let from_newer = json!({ "hash": "h9", "kind": "a-kind-from-the-future" });
    let other_newer = json!({ "hash": "h8", "kind": "another-kind" });
    std::fs::write(&path, serde_json::to_vec_pretty(&json!({ "pub.new": from_newer, "pub.other": other_newer })).unwrap()).unwrap();
    assert!(has_record(&path, "pub.new") && !has_record(&path, "pub.nobody"));
    write_entries_removing(&path, &read_approvals(&path), &["pub.new"]).unwrap();
    let after = on_disk(&path);
    assert!(after.get("pub.new").is_none(), "uninstalled: revoked, not kept");
    assert_eq!(after["pub.other"], other_newer, "an unrelated record this build cannot read stays");
}
