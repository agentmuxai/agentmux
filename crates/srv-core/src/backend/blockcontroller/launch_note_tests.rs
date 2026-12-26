// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use std::collections::HashMap;
use std::sync::Arc;

use super::*;
use crate::backend::agent_session::{global_transcript_store, set_global_transcript_store};
use crate::backend::blockcontroller::core::persist_session_id;
use crate::backend::obj::{Block, MetaMapType};
use crate::backend::storage::filestore::FileStore;

fn installed() -> &'static Arc<FileStore> {
    set_global_transcript_store(Arc::new(FileStore::open_in_memory().unwrap()));
    global_transcript_store().unwrap()
}

/// A pane of `provider` for an agent: its store and its block id.
fn pane(provider: &str) -> (Arc<Store>, String, String) {
    let store = Arc::new(Store::open_in_memory().unwrap());
    let (block_id, def) = (uuid::Uuid::new_v4().to_string(), format!("def-{}", uuid::Uuid::new_v4()));
    let mut meta = MetaMapType::new();
    meta.insert("agentProvider".to_string(), serde_json::json!(provider));
    meta.insert("agentId".to_string(), serde_json::json!(def));
    let mut block = Block { oid: block_id.clone(), parentoref: String::new(), version: 1, runtimeopts: None, stickers: None, meta, subblockids: None };
    store.insert(&mut block).unwrap();
    (store, block_id, def)
}

fn env_of(provider: &str, uid: &str, home: &str) -> HashMap<String, String> {
    let var = crate::backend::providers::get_provider(provider).unwrap().auth_config_dir_env_var;
    HashMap::from([("AGENTMUX_AGENT_UID".to_string(), uid.to_string()), (var.to_string(), home.to_string())])
}

fn sessions_of(uid: &str) -> Vec<segs::Segment> {
    segs::segments(installed(), uid)
}

#[test]
fn a_session_of_every_harness_but_claude_is_recorded_once_with_where_its_files_are() {
    let gfs = installed();
    for p in crate::backend::providers::all_providers().filter(|p| p.id != "claude") {
        let (store, block, def) = pane(p.id);
        let uid = format!("uid-{}", uuid::Uuid::new_v4());
        let home = format!("/homes/{}", p.id);
        note(&block, &Some(store.clone()), &env_of(p.id, &uid, &home), "/work/dir");
        let sid = format!("session-{}", uuid::Uuid::new_v4());
        persist_session_id(&block, &sid, &Some(store.clone()), &None);
        let got = segs::segments(gfs, &uid);
        assert_eq!(got.len(), 1, "{}: one segment for the session", p.id);
        let start = &got[0].start;
        assert_eq!((start.provider.as_str(), start.provider_session_id.as_deref()), (p.id, Some(sid.as_str())), "{}", p.id);
        assert_eq!((start.config_dir.as_deref(), start.cwd.as_str()), (Some(home.as_str()), "/work/dir"), "{}: where its files are", p.id);
        assert_eq!((start.definition_id.as_deref(), start.block_id.as_str()), (Some(def.as_str()), block.as_str()), "{}", p.id);
        // The same id again (every turn reports it) is not a second segment; a new id is.
        persist_session_id(&block, &sid, &Some(store.clone()), &None);
        assert_eq!(segs::segments(gfs, &uid).len(), 1, "{}: a session id reported twice is one segment", p.id);
        let next = format!("session-{}", uuid::Uuid::new_v4());
        persist_session_id(&block, &next, &Some(store.clone()), &None);
        let got = segs::segments(gfs, &uid);
        assert_eq!(got.len(), 2, "{}: a new session is a new segment", p.id);
        assert_eq!(got[1].start.provider_session_id.as_deref(), Some(next.as_str()), "{}", p.id);
        // Back to the earlier session: recorded again, so the newest segment is the session the agent resumes.
        persist_session_id(&block, &sid, &Some(store.clone()), &None);
        let got = segs::segments(gfs, &uid);
        assert_eq!(got.len(), 3, "{}: a session gone back to is the latest again", p.id);
        assert_eq!(got[2].start.provider_session_id.as_deref(), Some(sid.as_str()), "{}", p.id);
    }
}

#[test]
fn nothing_is_recorded_without_a_note_for_an_empty_id_for_claude_or_for_an_agent_with_no_uid() {
    let gfs = installed();
    // Claude records its own segments at its spawn: the note is not left for it.
    let (store, block, _) = pane("claude");
    let uid = format!("uid-{}", uuid::Uuid::new_v4());
    note(&block, &Some(store.clone()), &env_of("claude", &uid, "/h"), "/w");
    assert!(launch_of(&block).is_none());
    persist_session_id(&block, "claude-session-1", &Some(store), &None);
    assert!(segs::segments(gfs, &uid).is_empty());
    // A spawn that carries no agent uid (a quick-launch pane).
    let (store, block, _) = pane("codex");
    note(&block, &Some(store.clone()), &HashMap::from([("CODEX_HOME".to_string(), "/h".to_string())]), "/w");
    assert!(launch_of(&block).is_none());
    // No note at all, and an empty id (a cleared session).
    let (store, block, _) = pane("codex");
    persist_session_id(&block, "never-noted", &Some(store.clone()), &None);
    let uid = format!("uid-{}", uuid::Uuid::new_v4());
    note(&block, &Some(store.clone()), &env_of("codex", &uid, "/h"), "/w");
    persist_session_id(&block, "", &Some(store), &None);
    assert!(sessions_of(&uid).is_empty());
}

#[test]
fn a_pane_that_became_another_harness_keeps_no_stale_provider_and_a_closed_pane_keeps_no_note() {
    installed();
    let (store, block, _) = pane("codex");
    let uid = format!("uid-{}", uuid::Uuid::new_v4());
    note(&block, &Some(store.clone()), &env_of("codex", &uid, "/h"), "/w");
    // The pane's agent is now another provider (Claude's controller leaves no note of its own).
    let mut meta = MetaMapType::new();
    meta.insert("agentProvider".to_string(), serde_json::json!("claude"));
    crate::backend::wcore::object_meta::update_object_meta(&store, &format!("block:{block}"), &meta).unwrap();
    persist_session_id(&block, &format!("session-{}", uuid::Uuid::new_v4()), &Some(store.clone()), &None);
    assert!(sessions_of(&uid).is_empty(), "no segment under the provider the pane no longer runs");
    forget(&block);
    assert!(launch_of(&block).is_none());
}

#[test]
fn a_later_spawn_replaces_the_note_of_the_pane() {
    installed();
    let (store, block, _) = pane("codex");
    let uid = format!("uid-{}", uuid::Uuid::new_v4());
    note(&block, &Some(store.clone()), &env_of("codex", &uid, "/first"), "/w1");
    note(&block, &Some(store.clone()), &env_of("codex", &uid, "/second"), "/w2");
    persist_session_id(&block, &format!("session-{}", uuid::Uuid::new_v4()), &Some(store), &None);
    let got = sessions_of(&uid);
    assert_eq!((got[0].start.config_dir.as_deref(), got[0].start.cwd.as_str()), (Some("/second"), "/w2"), "the newest spawn's files");
}
