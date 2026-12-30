// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::storage::agents::test_agent_def;
use crate::backend::storage::content::AgentContent;
use crate::registry::DefinitionStore;
use std::sync::Arc;

const KEY_LINE: &str = "ANTHROPIC_AUTH_TOKEN=canary-env-value-0123456789abcdef";

fn identity_store() -> Store {
    let store = Store::open_in_memory().unwrap();
    store.apply_identity_schema_for_tests().unwrap();
    store
}

/// A store with a shared definition registry and one local agent, `agent-1`.
fn store_with_agent(id: &str) -> (Store, Arc<DefinitionStore>, tempfile::TempDir) {
    let store = Store::open_in_memory().unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let registry = Arc::new(DefinitionStore::open(tmp.path().join("definitions")).unwrap());
    store.set_def_registry(registry.clone());
    let mut def = test_agent_def(id, "Env Agent", "claude", "host", 1, "");
    store.agent_def_insert(&mut def).unwrap();
    (store, registry, tmp)
}

fn put(store: &Store, id: &str, content: &str) {
    store
        .agent_content_set(&AgentContent { agent_id: id.into(), content_type: "env".into(), content: content.into(), updated_at: 5 })
        .unwrap();
}

/// What `db_agent_content` holds for the agent's environment, as stored.
fn cell(store: &Store, id: &str) -> String {
    store
        .conn
        .lock()
        .unwrap()
        .query_row("SELECT content FROM db_agent_content WHERE agent_id = ?1 AND content_type = 'env'", params![id], |r| r.get(0))
        .unwrap()
}

/// The environment in the shared definition record, as stored there.
fn registry_cell(registry: &DefinitionStore, id: &str) -> String {
    registry.get(id).unwrap().unwrap().data.content.iter().find(|c| c.content_type == "env").map(|c| c.content.clone()).unwrap_or_default()
}

fn text(store: &Store, id: &str) -> String {
    store.agent_content_get(id, "env").unwrap().unwrap().content
}

#[test]
fn a_write_with_a_value_is_stored_sealed_and_read_back_as_written() {
    seal::use_test_key();
    let (store, registry, _tmp) = store_with_agent("agent-1");
    let written = format!("# my keys\n{KEY_LINE}\nFOO=bar\n");
    put(&store, "agent-1", &written);

    let stored = cell(&store, "agent-1");
    assert!(is_sealed(&stored), "{stored}");
    assert!(!stored.contains("canary-env-value") && !stored.contains("FOO"), "no text of it in the cell");
    assert_eq!(text(&store, "agent-1"), written);
    // Every blob read gives the same text, and the shared record holds the sealed cell too.
    let all = store.agent_content_get_all("agent-1").unwrap();
    assert_eq!(all.iter().find(|c| c.content_type == "env").unwrap().content, written);
    let shared = registry_cell(&registry, "agent-1");
    assert_eq!(shared, stored);
    assert!(!shared.contains("canary-env-value"));
}

#[test]
fn an_environment_with_nothing_to_protect_stays_plain() {
    seal::use_test_key();
    let (store, _registry, _tmp) = store_with_agent("agent-1");
    for plain in ["", "# only a note\n\n", "ANTHROPIC_API_KEY=vault:entry-1\nEMPTY=\n"] {
        put(&store, "agent-1", plain);
        assert_eq!(cell(&store, "agent-1"), plain);
        assert_eq!(text(&store, "agent-1"), plain);
    }
    // A commented-out credential is still one.
    put(&store, "agent-1", "# ANTHROPIC_API_KEY=sk-ant-api03-abcdefghijklmnopqrstuvwxyz0123456789\n");
    assert!(is_sealed(&cell(&store, "agent-1")));
}

#[test]
fn other_blobs_are_never_sealed() {
    seal::use_test_key();
    let (store, _registry, _tmp) = store_with_agent("agent-1");
    let blob = AgentContent { agent_id: "agent-1".into(), content_type: "agentmd".into(), content: KEY_LINE.into(), updated_at: 1 };
    store.agent_content_set(&blob).unwrap();
    let stored: String = store
        .conn
        .lock()
        .unwrap()
        .query_row("SELECT content FROM db_agent_content WHERE content_type = 'agentmd'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(stored, KEY_LINE);
}

#[test]
fn a_sealed_environment_moved_to_another_agent_does_not_open() {
    seal::use_test_key();
    let (store, _registry, _tmp) = store_with_agent("agent-1");
    put(&store, "agent-1", KEY_LINE);
    let key = seal::cached().unwrap();
    let moved = cell(&store, "agent-1");
    assert!(open_cell(&key, "agent-2", &moved).is_err(), "bound to its agent");
    assert_eq!(open_cell(&key, "agent-1", &moved).unwrap(), KEY_LINE);
    // A changed cell does not open either.
    let mut damaged = moved.clone();
    let last = damaged.pop().unwrap();
    damaged.push(if last == '0' { '1' } else { '0' });
    assert!(open_cell(&key, "agent-1", &damaged).is_err());
}

#[test]
fn the_boot_pass_seals_a_plain_row_clears_it_and_refreshes_the_shared_record() {
    seal::use_test_key();
    let (store, registry, _tmp) = store_with_agent("agent-1");
    // A row an earlier build wrote: plain in the table and in the shared record.
    store
        .conn
        .lock()
        .unwrap()
        .execute("INSERT INTO db_agent_content (agent_id, content_type, content, updated_at) VALUES ('agent-1', 'env', ?1, 1)", params![KEY_LINE])
        .unwrap();
    let mut record = registry.get("agent-1").unwrap().unwrap();
    record.data.content.push(crate::registry::DefContentBlob { content_type: "env".into(), content: KEY_LINE.into() });
    registry.upsert(&record).unwrap();
    assert_eq!(registry_cell(&registry, "agent-1"), KEY_LINE);

    assert_eq!(store.seal_agent_envs(&identity_store()).unwrap(), 1);

    let stored = cell(&store, "agent-1");
    assert!(is_sealed(&stored));
    assert!(!stored.contains("canary-env-value"));
    assert_eq!(text(&store, "agent-1"), KEY_LINE, "the launch reads the same text");
    assert_eq!(registry_cell(&registry, "agent-1"), stored, "the shared record holds the sealed cell, not the old text");
    assert!(compaction_marker_in(&store.conn.lock().unwrap(), ENV_MARKER_TABLE).unwrap() > 0, "the rewrite that scrubs the file is recorded");
    assert_eq!(secure_delete(&store.conn.lock().unwrap()).unwrap(), 0, "secure_delete is put back as it was");
    assert_eq!(store.seal_agent_envs(&identity_store()).unwrap(), 0, "a second pass has nothing to do");
}

#[test]
fn a_shared_record_still_holding_the_text_is_rewritten_at_a_later_start() {
    seal::use_test_key();
    let (store, registry, _tmp) = store_with_agent("agent-1");
    put(&store, "agent-1", KEY_LINE);
    let stored = cell(&store, "agent-1");
    assert!(is_sealed(&stored));
    // The refresh that should have followed the seal failed: the record still has the readable text.
    let mut record = registry.get("agent-1").unwrap().unwrap();
    record.data.content.retain(|c| c.content_type != "env");
    record.data.content.push(crate::registry::DefContentBlob { content_type: "env".into(), content: KEY_LINE.into() });
    registry.upsert(&record).unwrap();
    assert_eq!(registry_cell(&registry, "agent-1"), KEY_LINE);

    // Nothing is left to seal, and the next start still puts the record right.
    assert_eq!(store.seal_agent_envs(&identity_store()).unwrap(), 0);
    assert_eq!(registry_cell(&registry, "agent-1"), stored);
}

#[test]
fn the_boot_pass_leaves_a_row_alone_when_no_key_is_available() {
    let (store, _registry, _tmp) = store_with_agent("agent-1");
    store
        .conn
        .lock()
        .unwrap()
        .execute("INSERT INTO db_agent_content (agent_id, content_type, content, updated_at) VALUES ('agent-1', 'env', ?1, 1)", params![KEY_LINE])
        .unwrap();
    assert_eq!(store.seal_agent_envs_with_key(None).unwrap(), 0);
    assert_eq!(cell(&store, "agent-1"), KEY_LINE, "the data is where it was");
    assert_eq!(compaction_marker_in(&store.conn.lock().unwrap(), ENV_MARKER_TABLE).unwrap(), 0);
}

#[test]
fn a_row_edited_while_the_pass_ran_is_not_replaced_by_the_older_text() {
    seal::use_test_key();
    let (store, _registry, _tmp) = store_with_agent("agent-1");
    store
        .conn
        .lock()
        .unwrap()
        .execute("INSERT INTO db_agent_content (agent_id, content_type, content, updated_at) VALUES ('agent-1', 'env', 'A=old-value', 1)", [])
        .unwrap();
    let key = seal::cached().unwrap();
    let sealed_old = seal_text(&key, "agent-1", "A=old-value").unwrap();
    // The write the pass would make is guarded by the text it read.
    store.conn.lock().unwrap().execute("UPDATE db_agent_content SET content = 'A=new-value' WHERE agent_id = 'agent-1'", []).unwrap();
    let n = store
        .conn
        .lock()
        .unwrap()
        .execute(
            "UPDATE db_agent_content SET content = ?3 WHERE agent_id = ?1 AND content_type = 'env' AND content = ?2",
            params!["agent-1", "A=old-value", sealed_old],
        )
        .unwrap();
    assert_eq!(n, 0);
    assert_eq!(cell(&store, "agent-1"), "A=new-value");
}

#[test]
fn a_cell_that_is_not_a_sealed_environment_is_returned_as_it_is() {
    assert_eq!(text_from_storage("agent-1", "agentmd", "x".to_string()).unwrap(), "x");
    assert_eq!(text_from_storage("agent-1", "env", "A=b".to_string()).unwrap(), "A=b");
    seal::use_test_key();
    let damaged = format!("{ENVELOPE_PREFIX}00ff");
    assert!(text_from_storage("agent-1", "env", damaged).is_err(), "a damaged cell is an error, never an empty environment");
}

#[test]
fn a_copy_to_a_new_agent_is_sealed_for_the_new_agent() {
    seal::use_test_key();
    let (store, _registry, _tmp) = store_with_agent("agent-1");
    let mut other = test_agent_def("agent-2", "Copy", "claude", "host", 1, "");
    store.agent_def_insert(&mut other).unwrap();
    put(&store, "agent-1", KEY_LINE);
    // The way a template copy reads and writes: through the store, so the text is sealed again for its own row.
    let read = store.agent_content_get("agent-1", "env").unwrap().unwrap();
    store.agent_content_set(&AgentContent { agent_id: "agent-2".into(), ..read }).unwrap();
    assert_eq!(text(&store, "agent-2"), KEY_LINE);
    assert_ne!(cell(&store, "agent-1"), cell(&store, "agent-2"));
}

#[test]
fn a_cross_channel_agent_reads_its_sealed_environment_from_the_shared_record() {
    seal::use_test_key();
    let store = Store::open_in_memory().unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let registry = Arc::new(DefinitionStore::open(tmp.path().join("definitions")).unwrap());
    store.set_def_registry(registry.clone());
    let key = seal::cached().unwrap();
    let sealed = seal_text(&key, "remote-1", KEY_LINE).unwrap();
    let mut record = crate::registry::DefinitionRecord {
        schema_version: crate::registry::DEF_MAX_SUPPORTED_SCHEMA,
        data: crate::registry::DefinitionRecordV1 { id: "remote-1".into(), name: "Remote".into(), provider: "claude".into(), is_seeded: 0, ..Default::default() },
    };
    record.data.content.push(crate::registry::DefContentBlob { content_type: "env".into(), content: sealed });
    registry.upsert(&record).unwrap();
    assert_eq!(text(&store, "remote-1"), KEY_LINE);
    let all = store.agent_content_get_all("remote-1").unwrap();
    assert_eq!(all[0].content, KEY_LINE);
}

/// Puts into the agent's row a cell sealed for another agent: the key is held and the cell still does not open.
fn put_unopenable(store: &Store, id: &str) {
    let key = seal::cached().unwrap();
    let foreign = seal_text(&key, "someone-else", KEY_LINE).unwrap();
    store
        .conn
        .lock()
        .unwrap()
        .execute(
            "INSERT INTO db_agent_content (agent_id, content_type, content, updated_at) VALUES (?1, 'env', ?2, 1) ON CONFLICT(agent_id, content_type) DO UPDATE SET content = ?2",
            params![id, foreign],
        )
        .unwrap();
}

#[test]
fn an_environment_that_cannot_be_opened_shows_as_sealed_and_is_not_overwritten() {
    seal::use_test_key();
    let (store, _registry, _tmp) = store_with_agent("agent-1");
    put_unopenable(&store, "agent-1");
    let before = cell(&store, "agent-1");

    // A single read is an error, never an empty environment.
    assert!(store.agent_content_get("agent-1", "env").is_err());
    // The editor's read shows the placeholder, not nothing.
    let all = store.agent_content_get_all("agent-1").unwrap();
    let shown = all.iter().find(|c| c.content_type == "env").unwrap();
    assert!(shown.content.contains("sealed with the Vault key"), "{}", shown.content);

    // Saving the placeholder back changes nothing; typing over it is refused.
    put(&store, "agent-1", &shown.content);
    assert_eq!(cell(&store, "agent-1"), before);
    let refused = store
        .agent_content_set(&AgentContent { agent_id: "agent-1".into(), content_type: "env".into(), content: "A=typed-over".into(), updated_at: 9 })
        .unwrap_err()
        .to_string();
    assert!(refused.contains("Vault key") && refused.contains("nothing was changed"), "{refused}");
    assert_eq!(cell(&store, "agent-1"), before);
}

#[test]
fn a_sealed_environment_only_in_the_shared_registry_is_counted() {
    seal::use_test_key();
    let store = Store::open_in_memory().unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let registry = Arc::new(DefinitionStore::open(tmp.path().join("definitions")).unwrap());
    store.set_def_registry(registry.clone());
    assert_eq!(store.sealed_env_count(), 0);
    let key = seal::cached().unwrap();
    let mut record = crate::registry::DefinitionRecord {
        schema_version: crate::registry::DEF_MAX_SUPPORTED_SCHEMA,
        data: crate::registry::DefinitionRecordV1 { id: "remote-9".into(), name: "Remote".into(), provider: "claude".into(), is_seeded: 0, ..Default::default() },
    };
    record.data.content.push(crate::registry::DefContentBlob { content_type: "env".into(), content: seal_text(&key, "remote-9", KEY_LINE).unwrap() });
    registry.upsert(&record).unwrap();
    assert_eq!(store.sealed_env_count(), 1, "another channel's sealed environment makes the key load at boot");
}

#[test]
fn a_start_that_sealed_environments_and_tokens_rewrites_the_file_once() {
    seal::use_test_key();
    let (store, _registry, _tmp) = store_with_agent("agent-1");
    store
        .conn
        .lock()
        .unwrap()
        .execute("INSERT INTO db_agent_content (agent_id, content_type, content, updated_at) VALUES ('agent-1', 'env', ?1, 1)", params![KEY_LINE])
        .unwrap();
    store
        .conn
        .lock()
        .unwrap()
        .execute("INSERT INTO db_agent_tokens (agent_id, token, created_at) VALUES ('agent-1', 'a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f90', 1)", [])
        .unwrap();
    let vault = identity_store();

    // The environment pass runs first and leaves the rewrite to the token pass, which stamps both markers.
    assert_eq!(store.seal_agent_envs(&vault).unwrap(), 1);
    assert_eq!(compaction_marker_in(&store.conn.lock().unwrap(), ENV_MARKER_TABLE).unwrap(), 0, "no rewrite yet: tokens follow");
    assert_eq!(store.seal_agent_tokens(&vault).unwrap(), 1);
    assert!(compaction_marker_in(&store.conn.lock().unwrap(), ENV_MARKER_TABLE).unwrap() > 0, "the token pass's rewrite covers the environments");
    assert!(!rewrite_pending(&store.conn.lock().unwrap()).unwrap());
}

#[test]
fn a_dreams_pass_is_held_when_the_agents_environment_cannot_be_opened() {
    use crate::backend::memory::native_files::{agent_dream_account, DreamAccount};
    seal::use_test_key();
    let (store, _registry, _tmp) = store_with_agent("agent-1");
    put_unopenable(&store, "agent-1");
    // The environment may hold the agent's own config folder: not read as "none", so not the machine's default sign-in.
    match agent_dream_account(&store, "agent-1") {
        DreamAccount::Unresolved(why) => assert!(why.contains("environment can't be read"), "{why}"),
        other => panic!("expected the pass to be held, got {other:?}"),
    }
}

#[test]
fn a_memory_write_is_refused_when_the_agents_environment_cannot_be_opened() {
    use crate::backend::memory::native_files::{
        agent_claude_config_dir_checked, memory_dir_for_write_by_id, resolve_memory_dir_with, MemoryDirProvenance,
    };
    seal::use_test_key();
    let (store, _registry, _tmp) = store_with_agent("agent-1");
    let mut locked = test_agent_def("agent-locked", "Locked", "claude", "host", 1, "");
    locked.working_directory = "/work/locked".into();
    store.agent_def_insert(&mut locked).unwrap();
    put_unopenable(&store, "agent-locked");
    let mut open = test_agent_def("agent-open", "Open", "claude", "host", 1, "");
    open.working_directory = "/work/open".into();
    store.agent_def_insert(&mut open).unwrap();
    put(&store, "agent-open", "CLAUDE_CONFIG_DIR=/cfg-open");

    // The folder under the default config dir is still listed, so a read has something to show; it is not a verified one.
    assert!(agent_claude_config_dir_checked(&store, "agent-locked").is_err());
    let resolved = resolve_memory_dir_with(&store, &locked, None).unwrap();
    assert_eq!(resolved.provenance, MemoryDirProvenance::ConfigDirUnreadable);
    assert!(!resolved.provenance.is_verified());

    // A write or a revert goes through this: it refuses, and says why, rather than writing into another account's folder.
    let err = memory_dir_for_write_by_id(&store, &locked).unwrap_err();
    assert!(err.contains("environment can't be read") && err.contains("Vault key") && err.contains("nothing is written"), "{err}");

    // An agent whose environment opens is unaffected.
    assert_eq!(agent_claude_config_dir_checked(&store, "agent-open").unwrap(), "/cfg-open");
    let ok = memory_dir_for_write_by_id(&store, &open).unwrap();
    assert!(ok.starts_with("/cfg-open"), "{ok:?}");
}

#[test]
fn an_agent_of_another_harness_with_an_unopenable_environment_is_not_written_to_either() {
    use crate::backend::memory::native_files::{memory_dir_for_write_by_id, resolve_memory_dir_with, MemoryDirProvenance};
    seal::use_test_key();
    let (store, _registry, _tmp) = store_with_agent("agent-1");
    put_unopenable(&store, "agent-1");
    let def = store.agent_def_get("agent-1").unwrap().unwrap();
    let fs = crate::backend::storage::filestore::FileStore::open_in_memory().unwrap();
    crate::backend::continuity_segments::record_start(
        &fs,
        crate::backend::continuity_segments::Start {
            segment_id: String::new(),
            agent_uid: "agent-1".into(),
            definition_id: Some("agent-1".into()),
            provider: "codex".into(),
            config_dir: None,
            provider_session_id: None,
            cwd: "/work/codex".into(),
            channel: "test".into(),
            agentmux_version: "test".into(),
            block_id: "block-1".into(),
            zone: None,
            byte_start: None,
            started_at_ms: 1_000,
            continuity_rung: crate::backend::continuity_segments::rung_for_spawn(false, false),
            predecessor_segment_id: None,
            lease_epoch: None,
            identity_key: None,
            forked_from: None,
        },
    )
    .unwrap();
    let r = resolve_memory_dir_with(&store, &def, Some(&fs)).unwrap();
    assert_eq!(r.provenance, MemoryDirProvenance::ConfigDirUnreadable, "a spawn of another harness does not make it verified");
    assert!(memory_dir_for_write_by_id(&store, &def).is_err());
}

#[test]
fn the_placeholder_is_the_text_the_pane_launch_checks_for() {
    // frontend/app/view/agent/agent-env.ts (SEALED_ENV_PLACEHOLDER) refuses a pane launch from exactly this text: change both together.
    assert_eq!(
        SEALED_PLACEHOLDER,
        "# This environment is sealed with the Vault key, which is not available to AgentMux right now, so it can't be shown.\n# Saving this text unchanged keeps it as it is.\n"
    );
}

#[test]
fn the_placeholder_is_never_saved_as_an_environment_where_there_is_none_to_keep() {
    seal::use_test_key();
    let (store, _registry, _tmp) = store_with_agent("agent-1");
    let mut copy = test_agent_def("agent-2", "Copy", "claude", "host", 1, "");
    store.agent_def_insert(&mut copy).unwrap();
    put_unopenable(&store, "agent-1");
    // A fork reads the source through the editor's read and writes it under the new agent: that must fail, not leave the copy without an environment.
    let shown = store.agent_content_get_all("agent-1").unwrap().into_iter().find(|c| c.content_type == "env").unwrap();
    assert!(shown.is_unreadable_env_placeholder(), "an export sees it as one");
    let err = store.agent_content_set(&AgentContent { agent_id: "agent-2".into(), ..shown }).unwrap_err().to_string();
    assert!(err.contains("placeholder") && err.contains("nothing was saved"), "{err}");
    assert!(store.agent_content_get("agent-2", "env").unwrap().is_none(), "no environment was written");
    let plain = AgentContent { agent_id: "agent-1".into(), content_type: "agentmd".into(), content: SEALED_PLACEHOLDER.into(), updated_at: 1 };
    assert!(!plain.is_unreadable_env_placeholder(), "only an environment");
}

#[test]
fn a_sealed_environment_only_in_the_shared_record_is_not_overwritten_when_it_cannot_be_opened() {
    seal::use_test_key();
    let store = Store::open_in_memory().unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let registry = Arc::new(DefinitionStore::open(tmp.path().join("definitions")).unwrap());
    store.set_def_registry(registry.clone());
    let key = seal::cached().unwrap();
    let mut record = crate::registry::DefinitionRecord {
        schema_version: crate::registry::DEF_MAX_SUPPORTED_SCHEMA,
        data: crate::registry::DefinitionRecordV1 { id: "remote-2".into(), name: "Remote".into(), provider: "claude".into(), is_seeded: 0, ..Default::default() },
    };
    // Sealed for another agent id: the key is held, and the cell still does not open here.
    record.data.content.push(crate::registry::DefContentBlob { content_type: "env".into(), content: seal_text(&key, "someone-else", KEY_LINE).unwrap() });
    registry.upsert(&record).unwrap();
    let before = registry_cell(&registry, "remote-2");

    let err = store
        .agent_content_set(&AgentContent { agent_id: "remote-2".into(), content_type: "env".into(), content: "A=typed-over".into(), updated_at: 3 })
        .unwrap_err()
        .to_string();
    assert!(err.contains("Vault key") && err.contains("nothing was changed"), "{err}");
    assert_eq!(registry_cell(&registry, "remote-2"), before, "the shared record keeps its sealed cell");
}

#[test]
fn a_running_agent_known_only_by_its_pane_is_not_written_to_when_its_environment_cannot_be_opened() {
    use crate::backend::memory::native_files::{memory_dir_for_write_by_id, resolve_memory_dir_with, MemoryDirProvenance};
    seal::use_test_key();
    let (store, _registry, _tmp) = store_with_agent("agent-1");
    let mut pane = crate::backend::obj::Block { oid: "block-1".into(), ..Default::default() };
    pane.meta.insert("agentId".into(), serde_json::json!("agent-1"));
    pane.meta.insert("cmd:cwd".into(), serde_json::json!("/work/container"));
    store.insert(&mut pane).unwrap();
    assert!(store.instance_record_launch("agent-1", "block-1", 1_000, "").unwrap());
    let def = store.agent_def_get("agent-1").unwrap().unwrap();
    assert_eq!(resolve_memory_dir_with(&store, &def, None).unwrap().provenance, MemoryDirProvenance::Spawn, "its pane says where it runs");

    put_unopenable(&store, "agent-1");
    assert_eq!(resolve_memory_dir_with(&store, &def, None).unwrap().provenance, MemoryDirProvenance::ConfigDirUnreadable);
    let err = memory_dir_for_write_by_id(&store, &def).unwrap_err();
    assert!(err.contains("environment can't be read") && err.contains("nothing is written"), "{err}");
}
