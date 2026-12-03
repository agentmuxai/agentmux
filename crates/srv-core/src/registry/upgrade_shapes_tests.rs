// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Every shape an agent registry record and an agent definition file has had in a release since 0.55.0, written as the JSON a
//! build of that release left on disk, and loaded, saved and loaded again by this build with nothing the person set lost.
//!
//! The shapes (found with `git show <tag>:.../schema.rs` and `def_schema.rs` over every release tag from v0.55.0 to v0.60.53;
//! neither envelope's number changed in that span, so each new field was an additive `#[serde(default)]` one):
//!
//! | what | first release | what it adds |
//! |------|---------------|--------------|
//! | registry record, envelope 1 | before 0.55.0 | the base record |
//! | registry record, envelope 2 | before 0.55.0 | `session_id` |
//! | registry record, envelope 3 | before 0.55.0 | `source_agents_base` |
//! | definition, 0.55.0 | 0.55.0 | the base record, container fields, `use_ambient_login`, content and skills |
//! | definition, 0.55.10 | 0.55.10 | `auto_continue_enabled` (the warden opt-in; no longer a field, so it is an unknown key now) |
//! | definition, 0.59.39 | 0.59.39 | `former_slugs` |
//! | definition, 0.59.41 | 0.59.41 | `seat` |
//! | definition, 0.60.50 | 0.60.50 | `handover` |
//!
//! A new shape (a bumped envelope or a new field) gets its fixture here in the PR that adds it.

use super::def_schema::{DefinitionRecord, DEF_MAX_SUPPORTED_SCHEMA, DEF_MIN_SUPPORTED_SCHEMA};
use super::def_store::DefinitionStore;
use super::schema::{NamedAgentRecord, MAX_SUPPORTED_SCHEMA, MIN_SUPPORTED_SCHEMA};
use super::store::Registry;
use serde_json::{json, Value};

/// Every key of `fixture` (objects recursively; anything else by equality) is in `now` with the same value: a key `now` has
/// besides (a default this build filled in) does not matter, a key it lost or changed does.
pub(crate) fn assert_kept(what: &str, fixture: &Value, now: &Value, skip: &[&str]) {
    match (fixture, now) {
        (Value::Object(f), Value::Object(n)) => {
            for (key, value) in f {
                if skip.contains(&key.as_str()) {
                    continue;
                }
                let kept = n.get(key).unwrap_or_else(|| panic!("{what}: `{key}` was lost: {now}"));
                assert_kept(&format!("{what}.{key}"), value, kept, skip);
            }
        }
        _ => assert_eq!(fixture, now, "{what}"),
    }
}

// ---- the registry record ----

/// A record as it was written at `envelope`: envelope 1 has neither the session nor the source base, 2 adds the session, 3 the base.
fn registry_fixture(scenario: &str, envelope: u32) -> (String, Value) {
    let (id, name, definition, identity, memory, version, base) = match scenario {
        "host" => ("0a11", "scribe", "claude-code", Some("work-account"), Some("default"), "0.55.0", r"C:\Users\pat\.agentmux\agents"),
        "container" => ("0a12", "boxed", "claude-container", Some("work-account"), None, "0.55.10", "/home/pat/.agentmux/agents"),
        "route" => ("0a13", "routed", "claude-code", None, Some("notes"), "0.57.2", "/Users/pat/.agentmux/agents"),
        "bundles" => ("0a14", "kitted", "codex", Some("other-account"), Some("bundle-set"), "0.58.0", r"C:\Users\pat\.agentmux\agents"),
        // Made on another computer, then moved or imported: its base is that computer's, and its versions are older than here.
        "moved" => ("0a15", "arrived", "claude-code", Some("work-account"), Some("default"), "0.55.3", "/home/other/.agentmux/channels/stable/agents"),
        "removed-harness" => ("0a16", "gooser", "goose", None, None, "0.56.1", "/home/pat/.agentmux/agents"),
        other => panic!("{other}"),
    };
    let mut data = json!({
        "instance_id": id,
        "instance_name": name,
        "definition_id": definition,
        "identity_id": identity,
        "memory_id": memory,
        "working_dir": format!("{name}-0512a"),
        "created_at_ms": 1_760_000_000_000_i64,
        "last_launched_at_ms": 1_761_000_000_000_i64,
        "created_by_version": version,
        "last_launched_by_version": version,
    });
    if envelope >= 2 {
        data["session_id"] = json!(format!("session-{id}"));
    }
    if envelope >= 3 {
        data["source_agents_base"] = json!(base);
    }
    (id.to_string(), json!({ "schema_version": envelope, "data": data }))
}

const SCENARIOS: [&str; 6] = ["host", "container", "route", "bundles", "moved", "removed-harness"];

fn registry_with(fixture_file: &Value, id: &str) -> (tempfile::TempDir, Registry) {
    let dir = tempfile::tempdir().unwrap();
    let reg = Registry::open(dir.path().join("registry")).unwrap();
    std::fs::write(reg.root().join(format!("{id}.json")), serde_json::to_vec_pretty(fixture_file).unwrap()).unwrap();
    (dir, reg)
}

#[test]
fn the_registry_envelopes_this_build_reads_are_the_ones_with_a_fixture() {
    // If this fails the envelope moved: add the new shape to `registry_fixture` and to the table above.
    assert_eq!((MIN_SUPPORTED_SCHEMA, MAX_SUPPORTED_SCHEMA), (1, 3));
}

#[test]
fn every_released_registry_shape_loads_with_every_field_and_loading_twice_changes_nothing() {
    for scenario in SCENARIOS {
        for envelope in 1..=3 {
            let (id, file) = registry_fixture(scenario, envelope);
            let (_dir, reg) = registry_with(&file, &id);
            let what = format!("registry {scenario} envelope {envelope}");
            let first = reg.get(&id).unwrap().unwrap_or_else(|| panic!("{what}: not found"));
            assert_eq!(first.schema_version, envelope, "{what}");
            assert_kept(&what, &file["data"], &serde_json::to_value(&first.data).unwrap(), &[]);
            let listed = reg.list_active().unwrap();
            assert_eq!(listed.len(), 1, "{what}: listed");
            assert_eq!(listed[0], first, "{what}");
            assert_eq!(reg.get(&id).unwrap().unwrap(), first, "{what}: a second load is the same");
            assert!(reg.list_unreadable().unwrap().is_empty(), "{what}: not reported as unreadable");
        }
    }
}

#[test]
fn saving_a_registry_record_of_any_shape_loses_nothing_and_a_second_save_changes_nothing() {
    for scenario in SCENARIOS {
        for envelope in 1..=3 {
            let (id, file) = registry_fixture(scenario, envelope);
            let (_dir, reg) = registry_with(&file, &id);
            let what = format!("registry {scenario} envelope {envelope}");
            // A launch: the record is read, stamped and written back.
            let mut rec: NamedAgentRecord = reg.get(&id).unwrap().unwrap();
            rec.data.last_launched_at_ms += 5;
            rec.data.last_launched_by_version = "0.60.53".to_string();
            reg.upsert(&rec).unwrap();
            let path = reg.root().join(format!("{id}.json"));
            let saved: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            assert_kept(&what, &file["data"], &saved["data"], &["last_launched_at_ms", "last_launched_by_version"]);
            assert_eq!(saved["data"]["last_launched_at_ms"], file["data"]["last_launched_at_ms"].as_i64().unwrap() + 5, "{what}");
            assert!(saved["schema_version"].as_u64().unwrap() >= u64::from(envelope), "{what}: the envelope never goes down");
            // Reloading gives the record that was saved, and saving it again changes no byte.
            assert_eq!(reg.get(&id).unwrap().unwrap().data, rec.data, "{what}");
            let once = std::fs::read(&path).unwrap();
            reg.upsert(&reg.get(&id).unwrap().unwrap()).unwrap();
            assert_eq!(std::fs::read(&path).unwrap(), once, "{what}: idempotent");
        }
    }
}

// ---- the definition ----

/// A definition file as the release `release` wrote it (only its own fields), for `scenario`.
pub(crate) fn definition_fixture(scenario: &str, release: &str) -> (String, Value) {
    let at = |r: &str| release_at_least(release, r);
    let id = format!("def-{scenario}");
    let mut data = json!({
        "id": id,
        "slug": scenario,
        "name": format!("Agent {scenario}"),
        "icon": "robot",
        "provider": "claude",
        "description": format!("the {scenario} one"),
        "working_directory": "work/demo",
        "shell": "",
        "provider_flags": "--model sonnet --effort high",
        "auto_start": 1,
        "restart_on_crash": 1,
        "idle_timeout_minutes": 30,
        "created_at": 1_755_000_000_000_i64,
        "updated_at": 1_756_000_000_000_i64,
        "agent_type": "host",
        "environment": r#"{"EDITOR":"vim","NOTES_DIR":"/home/pat/notes"}"#,
        "agent_bus_id": "bus-1",
        "is_seeded": 0,
        "accounts": r#"{"github":"acct-1","anthropic":"acct-2"}"#,
        "parent_id": "",
        "branch_label": "",
        "user_hidden": 0,
        "container_image": "",
        "container_volumes": "[]",
        "container_name": "",
        "use_ambient_login": 0,
        "content": [
            { "content_type": "system_prompt", "content": "Be brief." },
            { "content_type": "env", "content": "TOKEN_FILE=/run/secrets/t" },
        ],
        "skills": [
            { "id": "sk-1", "name": "review", "trigger": "/review", "skill_type": "slash", "description": "review a diff", "content": "Read the diff." },
        ],
    });
    match scenario {
        "host" => {}
        "container" => {
            data["agent_type"] = json!("container");
            data["container_image"] = json!("ghcr.io/agentmuxai/agent-base:developer");
            data["container_volumes"] = json!(r#"[{"host":"/home/pat/code","container":"/work","mode":"ro"}]"#);
            data["container_name"] = json!("agentmux-agent-boxed");
        }
        // On a model route: the route's endpoint and key name travel in the environment, the model in the flags.
        "route" => {
            data["provider_flags"] = json!("--model deepseek/deepseek-v4.1-flash --effort medium");
            data["environment"] = json!(r#"{"ANTHROPIC_BASE_URL":"http://127.0.0.1:1234/api/v1/model/openrouter","ANTHROPIC_MODEL":"deepseek/deepseek-v4.1-flash"}"#);
        }
        "seat" => {}
        "bundles" => {
            data["environment"] = json!(r#"{"A":"1","B":"two words","C":"3"}"#);
            data["content"] = json!([
                { "content_type": "system_prompt", "content": "Use the notes bundle." },
                { "content_type": "mcp", "content": "{\"servers\":{\"notes\":{\"command\":\"notes-mcp\"}}}" },
                { "content_type": "soul", "content": "Calm." },
                { "content_type": "startup", "content": "Read TODO.md first." },
            ]);
        }
        // Forked, then moved or imported from another computer.
        "moved" => {
            data["parent_id"] = json!("def-host");
            data["branch_label"] = json!("imported-from-starpower");
            data["is_seeded"] = json!(0);
        }
        "removed-harness" => {
            data["provider"] = json!("goose");
            data["provider_flags"] = json!("--profile work");
        }
        other => panic!("{other}"),
    }
    if at("0.55.10") {
        data["auto_continue_enabled"] = json!(1);
    }
    if at("0.59.39") {
        data["former_slugs"] = json!([{ "slug": "first-name", "retired_at": 1_754_000_000_000_i64 }]);
    }
    if at("0.59.41") && scenario == "seat" {
        data["seat"] = json!({ "role": "worker", "qualifier": "spawned", "lead": "agenty", "area": "compat", "lane": "beta", "prior_role": "specialist", "set_at_ms": 1_757_000_000_000_i64 });
    }
    if at("0.60.50") && scenario == "moved" {
        data["handover"] = json!({ "state": "moved", "to": "Starpower", "at_ms": 1_758_000_000_000_i64, "manifest_hash": "abc123" });
    }
    (id, json!({ "schema_version": 1, "data": data }))
}

/// The releases a definition shape is named for, oldest first.
pub(crate) const RELEASES: [&str; 5] = ["0.55.0", "0.55.10", "0.59.39", "0.59.41", "0.60.50"];
pub(crate) const DEF_SCENARIOS: [&str; 7] = ["host", "container", "route", "seat", "bundles", "moved", "removed-harness"];

fn release_at_least(release: &str, wanted: &str) -> bool {
    let key = |s: &str| s.split('.').map(|p| p.parse::<u32>().unwrap()).collect::<Vec<_>>();
    key(release) >= key(wanted)
}

fn definitions_with(fixture_file: &Value, id: &str) -> (tempfile::TempDir, DefinitionStore) {
    let dir = tempfile::tempdir().unwrap();
    let store = DefinitionStore::open(dir.path().join("definitions")).unwrap();
    std::fs::write(store.root().join(format!("{id}.json")), serde_json::to_vec_pretty(fixture_file).unwrap()).unwrap();
    (dir, store)
}

/// Keys of an old file that no struct holds now: they are kept on disk, not loaded.
const GONE_FROM_THE_STRUCT: [&str; 1] = ["auto_continue_enabled"];

#[test]
fn the_definition_envelope_this_build_reads_is_the_one_with_a_fixture() {
    // If this fails the envelope moved: add the new shape to `definition_fixture` and to the table above.
    assert_eq!((DEF_MIN_SUPPORTED_SCHEMA, DEF_MAX_SUPPORTED_SCHEMA), (1, 1));
}

#[test]
fn every_released_definition_shape_loads_with_every_field_and_loading_twice_changes_nothing() {
    for scenario in DEF_SCENARIOS {
        for release in RELEASES {
            let (id, file) = definition_fixture(scenario, release);
            let (_dir, store) = definitions_with(&file, &id);
            let what = format!("definition {scenario} as of {release}");
            let first = store.get(&id).unwrap().unwrap_or_else(|| panic!("{what}: not found"));
            assert_kept(&what, &file["data"], &serde_json::to_value(&first.data).unwrap(), &GONE_FROM_THE_STRUCT);
            let listed = store.list_active().unwrap();
            assert_eq!(listed.len(), 1, "{what}: listed");
            assert_eq!(listed[0], first, "{what}");
            assert_eq!(store.get(&id).unwrap().unwrap(), first, "{what}: a second load is the same");
            assert!(store.list_unreadable().unwrap().is_empty(), "{what}: not reported as unreadable");
        }
    }
}

#[test]
fn saving_a_definition_of_any_shape_loses_nothing_and_a_second_save_changes_nothing() {
    for scenario in DEF_SCENARIOS {
        for release in RELEASES {
            let (id, file) = definition_fixture(scenario, release);
            let (_dir, store) = definitions_with(&file, &id);
            let what = format!("definition {scenario} as of {release}");
            let path = store.root().join(format!("{id}.json"));
            // An edit of the description: read, changed, written back (the keys an old build wrote, and this one no longer
            // knows, stay with it).
            let mut rec: DefinitionRecord = store.get(&id).unwrap().unwrap();
            rec.data.description = "changed by the person".to_string();
            store.upsert(&rec).unwrap();
            let saved: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            assert_kept(&what, &file["data"], &saved["data"], &["description", "updated_at"]);
            assert_eq!(saved["data"]["description"], "changed by the person", "{what}");
            assert_eq!(saved["schema_version"], 1, "{what}");
            // The other writer: the mirror from the database row, which knows no seat, handover or former slugs. It must not
            // take them away.
            let mut mirror = rec.clone();
            mirror.data.seat = None;
            mirror.data.handover = None;
            mirror.data.former_slugs = Vec::new();
            store.upsert(&mirror).unwrap();
            let after_mirror: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            assert_kept(&format!("{what} after a mirror write"), &file["data"], &after_mirror["data"], &["description", "updated_at"]);
            // Reloading is the same, and writing what was loaded changes no byte.
            let again = store.get(&id).unwrap().unwrap();
            assert_eq!(again.data.description, "changed by the person", "{what}");
            let once = std::fs::read(&path).unwrap();
            store.upsert(&again).unwrap();
            assert_eq!(std::fs::read(&path).unwrap(), once, "{what}: idempotent");
        }
    }
}

#[test]
fn an_agent_on_a_removed_harness_is_loaded_kept_and_said_to_be_unusable_not_dropped() {
    for release in RELEASES {
        let (id, file) = definition_fixture("removed-harness", release);
        let (_dir, store) = definitions_with(&file, &id);
        let rec = store.get(&id).unwrap().unwrap();
        assert_eq!(rec.data.provider, "goose", "{release}");
        let why = crate::backend::providers::harness_unusable_reason(&rec.data.provider).unwrap_or_else(|| panic!("{release}: said usable"));
        assert!(why.contains("no longer available"), "{release}: {why}");
        // It is still listed (so it shows, with the reason) and a save keeps its provider and flags.
        assert_eq!(store.list_active().unwrap().len(), 1, "{release}");
        store.upsert(&rec).unwrap();
        let saved = store.get(&id).unwrap().unwrap();
        assert_eq!((saved.data.provider.as_str(), saved.data.provider_flags.as_str()), ("goose", "--profile work"), "{release}");
    }
}

#[test]
#[should_panic(expected = "was lost")]
fn the_check_fails_when_a_key_is_lost() {
    assert_kept("probe", &json!({ "name": "a", "seat": { "role": "worker" } }), &json!({ "name": "a" }), &[]);
}

#[test]
#[should_panic(expected = "probe.seat.role")]
fn the_check_fails_when_a_value_is_changed() {
    assert_kept("probe", &json!({ "seat": { "role": "worker" } }), &json!({ "seat": { "role": "lead" } }), &[]);
}
