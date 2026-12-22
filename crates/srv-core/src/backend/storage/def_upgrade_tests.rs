// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The definition files of every released shape (`registry::upgrade_shapes_tests` lists them) read and edited through the
//! `Store`, the way the app does: the file is another channel's, or an older build's, and this channel lists it, shows its
//! instructions, and saves an edit of it. Nothing the person set may be lost on the way.

use super::content::AgentContent;
use super::skills::AgentSkill;
use super::store::Store;
use crate::registry::upgrade_shapes_tests::{assert_kept, definition_fixture, DEF_SCENARIOS, RELEASES};
use crate::registry::DefinitionStore;
use serde_json::Value;
use std::sync::Arc;

/// Keys of the file that are not a column of the row: the content and skills have their own tables, the hand-over mark and
/// former slugs are the file's own, and the warden opt-in is no longer a field anywhere.
const NOT_A_COLUMN: [&str; 5] = ["content", "skills", "former_slugs", "handover", "auto_continue_enabled"];

fn store_over(file: &Value, id: &str) -> (tempfile::TempDir, Store, Arc<DefinitionStore>) {
    let tmp = tempfile::tempdir().unwrap();
    let defs = Arc::new(DefinitionStore::open(tmp.path().join("definitions")).unwrap());
    std::fs::write(defs.root().join(format!("{id}.json")), serde_json::to_vec_pretty(file).unwrap()).unwrap();
    let store = Store::open_in_memory().unwrap();
    store.set_def_registry(defs.clone());
    (tmp, store, defs)
}

/// A saved definition with its environment opened. Saving seals an environment when this process holds the Vault key,
/// and another test in the same process (the nightly's `cargo test` runs them all in one) may have left it held: the
/// words are what is compared, not whether the key was held.
fn opened_env(id: &str, data: &Value) -> Value {
    let mut data = data.clone();
    for c in data["content"].as_array_mut().unwrap() {
        let (content_type, stored) = (c["content_type"].as_str().unwrap().to_string(), c["content"].as_str().unwrap().to_string());
        c["content"] = Value::String(super::env_seal::text_from_storage(id, &content_type, stored).unwrap());
    }
    data
}

fn on_disk(defs: &DefinitionStore, id: &str) -> Value {
    serde_json::from_slice(&std::fs::read(defs.root().join(format!("{id}.json"))).unwrap()).unwrap()
}

#[test]
fn another_channels_or_an_older_builds_definition_is_listed_with_every_field_and_its_instructions() {
    for scenario in DEF_SCENARIOS {
        for release in RELEASES {
            let (id, file) = definition_fixture(scenario, release);
            let (_tmp, store, _defs) = store_over(&file, &id);
            let what = format!("{scenario} as of {release}");
            let listed = store.agent_def_list().unwrap();
            let def = listed.iter().find(|d| d.id == id).unwrap_or_else(|| panic!("{what}: not listed"));
            assert_kept(&what, &file["data"], &serde_json::to_value(def).unwrap(), &NOT_A_COLUMN);
            // The instructions and the skills come with it, in the order they were saved.
            let content: Vec<(String, String)> = store.agent_content_get_all(&id).unwrap().into_iter().map(|c| (c.content_type, c.content)).collect();
            let wanted: Vec<(String, String)> = file["data"]["content"].as_array().unwrap().iter().map(|c| (c["content_type"].as_str().unwrap().to_string(), c["content"].as_str().unwrap().to_string())).collect();
            assert_eq!(content, wanted, "{what}: content");
            let skills = store.agent_skill_list(&id).unwrap();
            assert_eq!(skills.len(), file["data"]["skills"].as_array().unwrap().len(), "{what}: skills");
            assert_eq!(skills[0].name, "review", "{what}");
        }
    }
}

#[test]
fn editing_another_channels_or_an_older_builds_definition_keeps_everything_it_holds() {
    for scenario in DEF_SCENARIOS {
        for release in RELEASES {
            let (id, file) = definition_fixture(scenario, release);
            let (_tmp, store, defs) = store_over(&file, &id);
            let what = format!("{scenario} as of {release}");
            let mut def = store.agent_def_list().unwrap().into_iter().find(|d| d.id == id).unwrap();
            def.description = "changed by the person".to_string();
            assert!(store.agent_def_update(&mut def).unwrap(), "{what}: the edit was taken");
            let saved = on_disk(&defs, &id);
            assert_eq!(saved["data"]["description"], "changed by the person", "{what}");
            assert_kept(&what, &file["data"], &saved["data"], &["description", "updated_at"]);
        }
    }
}

#[test]
fn an_edit_in_a_channel_that_has_its_own_row_keeps_what_only_the_file_holds() {
    for scenario in DEF_SCENARIOS {
        for release in RELEASES {
            let (id, file) = definition_fixture(scenario, release);
            let (_tmp, store, defs) = store_over(&file, &id);
            let what = format!("{scenario} as of {release}");
            // This channel has a row of its own for the agent, with its instructions and skills, as a channel that was upgraded
            // from the build that wrote the file does (its database came with the upgrade).
            let mut local = store.agent_def_list().unwrap().into_iter().find(|d| d.id == id).unwrap();
            store.agent_def_insert(&mut local).unwrap_or_else(|e| panic!("{what}: the channel's own row: {e}"));
            for c in file["data"]["content"].as_array().unwrap() {
                let (content_type, content) = (c["content_type"].as_str().unwrap().to_string(), c["content"].as_str().unwrap().to_string());
                store.agent_content_set(&AgentContent { agent_id: id.clone(), content_type, content, updated_at: 1 }).unwrap();
            }
            for k in file["data"]["skills"].as_array().unwrap() {
                let text = |key: &str| k[key].as_str().unwrap().to_string();
                let skill = AgentSkill { id: text("id"), agent_id: id.clone(), name: text("name"), trigger: text("trigger"), skill_type: text("skill_type"), description: text("description"), content: text("content"), created_at: 1 };
                store.agent_skill_insert(&skill).unwrap();
            }
            local.description = "changed by the person".to_string();
            assert!(store.agent_def_update(&mut local).unwrap(), "{what}");
            let saved = on_disk(&defs, &id);
            assert_kept(&what, &file["data"], &saved["data"], &["description", "updated_at", "slug", "content", "skills"]);
            // The instructions and skills are keyed by their type and id, so the database hands them back in its own order:
            // the same set, none lost.
            let saved_data = opened_env(&id, &saved["data"]);
            for key in ["content", "skills"] {
                let sorted = |v: &Value| {
                    let mut items: Vec<String> = v[key].as_array().unwrap().iter().map(Value::to_string).collect();
                    items.sort();
                    items
                };
                assert_eq!(sorted(&saved_data), sorted(&file["data"]), "{what}: {key}");
            }
        }
    }
}
