// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Gives every existing agent its backdrop, once (`docs/specs/SPEC_PANE_BACKGROUND_THEMES_2026_11_15.md` §9.1).
//!
//! An agent that has one on a saved pane keeps it: every pane keeps its own, and the one most of its panes have is
//! saved with the agent (between equals, the one on the first pane by id). Every other agent follows its border
//! colour, and its saved panes that have none get that hue. A pane with a `bg` of its own counts as having one.
//! Templates, terminals and other panes get nothing. A pane whose backdrop was removed before this can't be told
//! from one that never had one, so it gets one once; from then on None is saved with the agent.
//!
//! It never stops the start: what can't be read or written is skipped and logged, and opening the agent saves the
//! same default. An agent's shared definition may be newer than this data folder's copy of it, so nothing in it
//! changes but the backdrop, and only where it has none; where it has one, that is the agent's choice here too.

use std::collections::HashMap;
use std::sync::Arc;

use serde_json::Value;

use crate::backend::agent_backdrop::{own_pick, readable, record_for, CONTENT_TYPE, FOLLOW_BORDER, META_KEY};
use crate::backend::obj::{self, Block};
use crate::backend::palette::slot_by_id;
use crate::backend::storage::agents::AgentDefinition;
use crate::backend::storage::store::{AgentContent, Store};
use crate::backend::storage::StoreError;
use crate::registry::{resolve_shared_definitions_dir, DefinitionStore};

use super::{Migration, MigrationContext, MigrationError, MigrationScope};

pub struct M0061AgentBackdrop;

impl Migration for M0061AgentBackdrop {
    fn id(&self) -> &'static str {
        "0061_agent_backdrop"
    }
    fn scope(&self) -> MigrationScope {
        MigrationScope::Channel
    }
    fn description(&self) -> &'static str {
        "Give every agent that has none a backdrop"
    }

    fn up(&self, ctx: &MigrationContext) -> Result<(), MigrationError> {
        if !ctx.channel_store_path.exists() {
            return Ok(());
        }
        let done = Store::open(&ctx.channel_store_path).and_then(|store| {
            attach_shared_definitions(&store);
            apply(&store, &|content| store.agent_content_give(content))
        });
        if let Err(e) = done {
            tracing::warn!(error = %e, "agent_backdrop: not done; an agent gets its backdrop when it is next opened");
        }
        Ok(())
    }
}

/// So that agents made in other channels are seen (the same attach as `m0020_agent_color_backfill`).
fn attach_shared_definitions(store: &Store) {
    let Some(dir) = resolve_shared_definitions_dir() else {
        return;
    };
    match DefinitionStore::open(dir) {
        Ok(definitions) => store.set_def_registry(Arc::new(definitions)),
        Err(e) => tracing::warn!(error = %e, "agent_backdrop: shared definitions unavailable, this channel's agents only"),
    }
}

/// `save` gives an agent its backdrop and says which is then in force; a test makes it fail for one agent.
fn apply(store: &Store, save: &dyn Fn(&AgentContent) -> Result<String, StoreError>) -> Result<(), StoreError> {
    let agents = store.agent_def_list()?;
    // All the panes are read before any agent is given one: a pick that can't be seen must not be written over.
    let mut blocks = store.get_all::<Block>()?;
    blocks.sort_by(|a, b| a.oid.cmp(&b.oid));
    let mut panes: HashMap<String, Vec<Block>> = HashMap::new();
    for block in blocks {
        if obj::meta_get_string(&block.meta, "view", "") == "agent" {
            let agent_id = obj::meta_get_string(&block.meta, "agentId", "");
            panes.entry(agent_id).or_default().push(block);
        }
    }
    for agent in agents.iter().filter(|a| a.is_seeded == 0) {
        let own = panes.remove(&agent.id).unwrap_or_default();
        if let Err(e) = give(store, agent, own, save) {
            tracing::warn!(agent_id = %agent.id, error = %e, "agent_backdrop: skipped an agent");
        }
    }
    Ok(())
}

fn give(
    store: &Store,
    agent: &AgentDefinition,
    panes: Vec<Block>,
    save: &dyn Fn(&AgentContent) -> Result<String, StoreError>,
) -> Result<(), StoreError> {
    let content = |content_type: &str| -> Result<Option<String>, StoreError> {
        Ok(store
            .agent_content_get(&agent.id, content_type)?
            .map(|c| c.content.trim().to_string())
            .filter(|c| !c.is_empty()))
    };
    let value = content(CONTENT_TYPE)?.or_else(|| common_pick(&panes)).unwrap_or_else(|| FOLLOW_BORDER.to_string());
    let saved = save(&AgentContent {
        agent_id: agent.id.clone(),
        content_type: CONTENT_TYPE.to_string(),
        content: value.clone(),
        updated_at: agentmux_common::time::now_ms(),
    })?;
    // With a pick of its own, or none, the panes stay as the person has them; one the shared definition already had
    // reaches the panes with none.
    if saved != FOLLOW_BORDER && saved == value {
        return Ok(());
    }
    let color = content("ui:color")?.unwrap_or_default();
    for mut pane in panes {
        if pane.meta.contains_key(META_KEY) || !obj::meta_get_string(&pane.meta, "bg", "").is_empty() {
            continue;
        }
        if let Some(record) = record_for(&saved, &border_color(&pane, &color)) {
            pane.meta.insert(META_KEY.to_string(), record);
            if let Err(e) = store.update(&mut pane) {
                tracing::warn!(block_id = %pane.oid, error = %e, "agent_backdrop: skipped a pane");
            }
        }
    }
    Ok(())
}

/// The colour of the border the pane shows: its own pick, the colour it was opened with, then the agent's.
fn border_color(pane: &Block, agent_color: &str) -> String {
    own_pick(&pane.meta).unwrap_or_else(|| {
        let opened = obj::meta_get_string(&pane.meta, "frame:activebordercolor", "");
        if opened.is_empty() {
            return agent_color.to_string();
        }
        slot_by_id(&opened).map_or(opened, |slot| slot.hex.clone())
    })
}

/// The pick most of the panes have, as `ui:backdrop` holds it; between equals, the first pane's.
fn common_pick(panes: &[Block]) -> Option<String> {
    let picks: Vec<String> = panes
        .iter()
        .filter_map(|p| p.meta.get(META_KEY).and_then(readable))
        .map(|record: Value| record.to_string())
        .collect();
    picks
        .iter()
        .enumerate()
        .max_by_key(|(i, pick)| (picks.iter().filter(|other| other == pick).count(), std::cmp::Reverse(*i)))
        .map(|(_, pick)| pick.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::agent_backdrop::{for_new_pane, NONE};
    use crate::backend::storage::skills::AgentSkill;
    use crate::backend::obj::MetaMapType;
    use crate::backend::storage::agents::test_agent_def;
    use serde_json::json;

    fn hex(id: &str) -> String {
        slot_by_id(id).unwrap().hex.clone()
    }

    fn hue(id: &str) -> Value {
        json!({ "kind": "builtin", "id": id, "polarity": "follow", "version": 1 })
    }

    fn agent(store: &Store, name: &str, color: &str, is_seeded: i64) -> String {
        let mut def = test_agent_def(&format!("test-{name}"), name, "claude", "host", 1, "");
        def.slug = String::new();
        def.is_seeded = is_seeded;
        store.agent_def_insert(&mut def).unwrap();
        set(store, &def.id, "ui:color", &hex(color));
        def.id
    }

    fn set(store: &Store, agent_id: &str, content_type: &str, content: &str) {
        store
            .agent_content_set(&AgentContent {
                agent_id: agent_id.to_string(),
                content_type: content_type.to_string(),
                content: content.to_string(),
                updated_at: 1,
            })
            .unwrap();
    }

    fn saved(store: &Store, agent_id: &str) -> Option<String> {
        store.agent_content_get(agent_id, CONTENT_TYPE).unwrap().map(|c| c.content)
    }

    fn pane(store: &Store, id: &str, meta: Value) {
        let meta: MetaMapType = serde_json::from_value(meta).unwrap();
        let mut block = Block { oid: id.to_string(), meta, ..Default::default() };
        store.insert(&mut block).unwrap();
    }

    fn agent_pane(store: &Store, id: &str, agent_id: &str, extra: Value) {
        let mut meta = json!({ "view": "agent", "agentId": agent_id });
        meta.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        pane(store, id, meta);
    }

    fn backdrop(store: &Store, id: &str) -> Option<Value> {
        store.must_get::<Block>(id).unwrap().meta.get(META_KEY).cloned()
    }

    fn run(store: &Store) {
        apply(store, &|content| store.agent_content_give(content)).unwrap();
    }

    #[test]
    fn every_agent_with_none_follows_its_border_with_or_without_a_pane() {
        let store = Store::open_in_memory().unwrap();
        let shown = agent(&store, "shown", "teal", 0);
        let closed = agent(&store, "closed", "rose", 0);
        agent_pane(&store, "p1", &shown, json!({}));
        agent_pane(&store, "p2", &shown, json!({ "frame:color": "amber" }));

        run(&store);

        assert_eq!(saved(&store, &shown).as_deref(), Some(FOLLOW_BORDER));
        assert_eq!(saved(&store, &closed).as_deref(), Some(FOLLOW_BORDER));
        assert_eq!(backdrop(&store, "p1"), Some(hue("teal")));
        // The pane's own border colour, where it has one.
        assert_eq!(backdrop(&store, "p2"), Some(hue("amber")));
    }

    #[test]
    fn the_hue_is_that_of_the_border_the_pane_shows() {
        let store = Store::open_in_memory().unwrap();
        let id = agent(&store, "one", "teal", 0);
        // The panes were opened while the agent was rose; 222 is an older HSL pick that reads as blue.
        let rose = hex("rose");
        agent_pane(&store, "p1", &id, json!({ "frame:hue": 222, "frame:activebordercolor": rose }));
        agent_pane(&store, "p2", &id, json!({ "frame:activebordercolor": rose }));
        agent_pane(&store, "p3", &id, json!({ "frame:color": "amber", "frame:hue": 222 }));

        run(&store);

        assert_eq!(backdrop(&store, "p1"), Some(hue("blue")));
        assert_eq!(backdrop(&store, "p2"), Some(hue("rose")));
        assert_eq!(backdrop(&store, "p3"), Some(hue("amber")));
    }

    #[test]
    fn panes_keep_their_own_and_the_most_common_one_is_copied_to_the_agent() {
        let store = Store::open_in_memory().unwrap();
        let mixed = agent(&store, "mixed", "teal", 0);
        agent_pane(&store, "p1", &mixed, json!({ "backdrop": hue("rose") }));
        agent_pane(&store, "p2", &mixed, json!({ "backdrop": hue("amber") }));
        agent_pane(&store, "p3", &mixed, json!({ "backdrop": hue("amber") }));
        agent_pane(&store, "p4", &mixed, json!({}));
        let tied = agent(&store, "tied", "teal", 0);
        agent_pane(&store, "q1", &tied, json!({ "backdrop": hue("rose") }));
        agent_pane(&store, "q2", &tied, json!({ "backdrop": hue("amber") }));

        run(&store);

        assert_eq!(saved(&store, &mixed), Some(hue("amber").to_string()));
        assert_eq!(saved(&store, &tied), Some(hue("rose").to_string()));
        assert_eq!(backdrop(&store, "p1"), Some(hue("rose")));
        assert_eq!(backdrop(&store, "p2"), Some(hue("amber")));
        assert_eq!(backdrop(&store, "p4"), None);
    }

    #[test]
    fn templates_terminals_and_other_panes_get_none() {
        let store = Store::open_in_memory().unwrap();
        let template = agent(&store, "template", "teal", 1);
        let own = agent(&store, "own", "teal", 0);
        agent_pane(&store, "t1", &template, json!({}));
        pane(&store, "term", json!({ "view": "term", "agentId": own }));
        pane(&store, "files", json!({ "view": "files" }));
        agent_pane(&store, "old-bg", &own, json!({ "bg": "#101010" }));

        run(&store);

        assert_eq!(saved(&store, &template), None);
        for id in ["t1", "term", "files", "old-bg"] {
            assert_eq!(backdrop(&store, id), None, "{id}");
        }
    }

    #[test]
    fn a_second_run_gives_nothing_more_and_none_stays_none() {
        let store = Store::open_in_memory().unwrap();
        let id = agent(&store, "one", "teal", 0);
        agent_pane(&store, "p1", &id, json!({}));
        run(&store);
        // The person chooses None on the pane.
        set(&store, &id, CONTENT_TYPE, NONE);
        let mut block = store.must_get::<Block>("p1").unwrap();
        block.meta.remove(META_KEY);
        store.update(&mut block).unwrap();

        run(&store);

        assert_eq!(saved(&store, &id).as_deref(), Some(NONE));
        assert_eq!(backdrop(&store, "p1"), None);
    }

    #[test]
    fn a_failure_halfway_leaves_what_was_set_and_the_rest_done() {
        let store = Store::open_in_memory().unwrap();
        let first = agent(&store, "a-first", "teal", 0);
        let failing = agent(&store, "b-failing", "teal", 0);
        let last = agent(&store, "c-last", "teal", 0);
        agent_pane(&store, "p-failing", &failing, json!({}));

        apply(&store, &|content| {
            if content.agent_id == failing {
                return Err(StoreError::NotFound);
            }
            store.agent_content_give(content)
        })
        .unwrap();

        assert_eq!(saved(&store, &first).as_deref(), Some(FOLLOW_BORDER));
        assert_eq!(saved(&store, &last).as_deref(), Some(FOLLOW_BORDER));
        assert_eq!(saved(&store, &failing), None);
        assert_eq!(backdrop(&store, "p-failing"), None);
    }

    #[test]
    fn a_store_it_cannot_open_does_not_stop_the_start() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("objects.db");
        std::fs::write(&path, b"not a database").unwrap();
        let ctx = MigrationContext {
            home: dir.path().to_path_buf(),
            data_dir: dir.path().to_path_buf(),
            shared_store_path: dir.path().join("shared.db"),
            channel_store_path: path,
        };
        M0061AgentBackdrop.up(&ctx).unwrap();
    }

    /// A definition as one data folder has it, at the version of the app that last wrote it.
    fn copy_of_agent(store: &Store, version: &str, provider: &str, color: &str) -> String {
        let mut def = test_agent_def("shared-agent", &format!("{version} name"), provider, "host", 1, "");
        def.slug = String::new();
        def.working_directory = format!("/{version}");
        def.environment = format!("X={version}");
        store.agent_def_insert(&mut def).unwrap();
        set(store, &def.id, "ui:color", &hex(color));
        set(store, &def.id, "agentmd", &format!("{version} instructions"));
        store
            .agent_skill_insert(&AgentSkill {
                id: format!("{version}-skill"),
                agent_id: def.id.clone(),
                name: version.to_string(),
                trigger: String::new(),
                skill_type: "prompt".to_string(),
                description: String::new(),
                content: format!("{version} skill"),
                created_at: 1,
            })
            .unwrap();
        def.id
    }

    fn definitions(dir: &std::path::Path) -> Arc<DefinitionStore> {
        Arc::new(DefinitionStore::open(dir.to_path_buf()).unwrap())
    }

    /// Two data folders sharing one definitions folder: the first published the agent, the second has an older copy of it.
    fn two_folders(dir: &std::path::Path) -> (Store, Store, String) {
        let first = Store::open_in_memory().unwrap();
        first.set_def_registry(definitions(dir));
        let id = copy_of_agent(&first, "new", "codex", "teal");
        let second = Store::open_in_memory().unwrap();
        copy_of_agent(&second, "old", "claude", "rose");
        second.set_def_registry(definitions(dir));
        (first, second, id)
    }

    fn record_bytes(dir: &std::path::Path, id: &str) -> Vec<u8> {
        std::fs::read(dir.join(format!("{id}.json"))).unwrap()
    }

    fn record(dir: &std::path::Path, id: &str) -> Value {
        serde_json::from_slice(&record_bytes(dir, id)).unwrap()
    }

    /// `record` with the backdrop taken out, and the backdrop it had.
    fn split_backdrop(mut record: Value) -> (Value, Option<String>) {
        fn take(value: &mut Value, found: &mut Option<String>) {
            let Some(map) = value.as_object_mut() else { return };
            for (key, inner) in map.iter_mut() {
                match inner {
                    Value::Array(blobs) if key == "content" => blobs.retain(|blob| {
                        let ours = blob["content_type"] == CONTENT_TYPE;
                        if ours {
                            *found = blob["content"].as_str().map(str::to_string);
                        }
                        !ours
                    }),
                    other => take(other, found),
                }
            }
        }
        let mut found = None;
        take(&mut record, &mut found);
        (record, found)
    }

    #[test]
    fn an_older_data_folder_adds_only_the_backdrop_to_the_shared_record() {
        let dir = tempfile::tempdir().unwrap();
        let (_first, second, id) = two_folders(dir.path());
        let before = record(dir.path(), &id);

        run(&second);

        let (rest, added) = split_backdrop(record(dir.path(), &id));
        assert_eq!(rest, before);
        assert_eq!(added.as_deref(), Some(FOLLOW_BORDER));
        assert_eq!(saved(&second, &id).as_deref(), Some(FOLLOW_BORDER));
    }

    #[test]
    fn a_backdrop_chosen_in_one_data_folder_is_kept_and_used_in_the_other() {
        let dir = tempfile::tempdir().unwrap();
        let (first, second, id) = two_folders(dir.path());
        set(&first, &id, CONTENT_TYPE, &hue("amber").to_string());
        agent_pane(&second, "p1", &id, json!({}));
        let before = record_bytes(dir.path(), &id);

        run(&second);

        assert_eq!(record_bytes(dir.path(), &id), before);
        assert_eq!(saved(&second, &id), Some(hue("amber").to_string()));
        assert_eq!(backdrop(&second, "p1"), Some(hue("amber")));
    }

    #[test]
    fn an_agent_known_only_by_its_shared_record_gets_only_the_backdrop() {
        let dir = tempfile::tempdir().unwrap();
        let (_first, _second, id) = two_folders(dir.path());
        let elsewhere = Store::open_in_memory().unwrap();
        elsewhere.set_def_registry(definitions(dir.path()));
        let before = record(dir.path(), &id);

        run(&elsewhere);

        let (rest, added) = split_backdrop(record(dir.path(), &id));
        assert_eq!(rest, before);
        assert_eq!(added.as_deref(), Some(FOLLOW_BORDER));
    }

    #[test]
    fn a_shared_record_that_cannot_be_read_is_left_as_it_is() {
        let dir = tempfile::tempdir().unwrap();
        let (_first, second, id) = two_folders(dir.path());
        std::fs::write(dir.path().join(format!("{id}.json")), b"{").unwrap();

        run(&second);

        assert_eq!(record_bytes(dir.path(), &id), b"{");
        assert_eq!(saved(&second, &id), None);
    }

    #[test]
    fn opening_an_agent_writes_no_more_of_the_shared_record_than_the_migration() {
        let dir = tempfile::tempdir().unwrap();
        let (_first, second, id) = two_folders(dir.path());
        let before = record(dir.path(), &id);

        assert_eq!(for_new_pane(&second, &id, false, &hex("teal")), Some(hue("teal")));

        let (rest, added) = split_backdrop(record(dir.path(), &id));
        assert_eq!(rest, before);
        assert_eq!(added.as_deref(), Some(FOLLOW_BORDER));
    }
}
