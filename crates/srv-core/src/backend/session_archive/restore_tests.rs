// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//! A Restore never replaces a transcript that has newer output without saying so, and a session that writes output
//! again is not an archived one.

use super::*;
use crate::backend::obj::{Block, MetaMapType};
use crate::backend::storage::filestore::{FileMeta, FileOpts};

const DEF: &str = "def-restore-guard";
const DAY_MS: i64 = 86_400_000;

struct Rig {
    dir: tempfile::TempDir,
    mstore: Arc<Store>,
    block_fs: Arc<FileStore>,
    global: FileStore,
    block_id: String,
}

/// A defined agent's block with a store for its own copy and a global transcript store, all in memory.
fn rig() -> Rig {
    rig_for(Some(DEF))
}

/// The same for a block whose `agentId` is `agent_id` (none: a block of no agent).
fn rig_for(agent_id: Option<&str>) -> Rig {
    let dir = tempfile::tempdir().expect("tempdir");
    let mstore = Arc::new(Store::open(&dir.path().join("objects.db")).expect("mstore"));
    let block_id = uuid::Uuid::new_v4().to_string();
    let mut meta = MetaMapType::new();
    if let Some(id) = agent_id {
        meta.insert("agentId".to_string(), serde_json::json!(id));
    }
    let mut block = Block { oid: block_id.clone(), parentoref: String::new(), version: 1, runtimeopts: None, stickers: None, meta, subblockids: None };
    mstore.insert(&mut block).expect("insert block");
    Rig { dir, mstore, block_fs: Arc::new(FileStore::open_in_memory().unwrap()), global: FileStore::open_in_memory().unwrap(), block_id }
}

impl Rig {
    fn zone(&self) -> String {
        crate::backend::agent_session::agent_current_zone(DEF)
    }
    /// The block says it was archived `archived_at_ms` with `archive` as the archive's content.
    fn archived(&self, archived_at_ms: i64, archive: &[u8]) {
        let path = self.dir.path().join(format!("{}.jsonl.gz", self.block_id));
        write_gz(archive, &path).unwrap();
        let mut meta = MetaMapType::new();
        meta.insert(META_SESSION_ARCHIVED_AT.to_string(), serde_json::json!(archived_at_ms));
        meta.insert(META_SESSION_ARCHIVE_PATH.to_string(), serde_json::json!(path.to_string_lossy().as_ref()));
        crate::backend::wcore::object_meta::update_object_meta(&self.mstore, &format!("block:{}", self.block_id), &meta).unwrap();
    }
    fn marked(&self) -> bool {
        let block: Block = self.mstore.get(&self.block_id).unwrap().unwrap();
        block.meta.get(META_SESSION_ARCHIVED_AT).and_then(|v| v.as_i64()).is_some_and(|v| v > 0)
    }
    fn restore(&self) -> Result<RestoreOutcome, String> {
        restore_session_output_with(&self.mstore, &self.block_fs, Some(&self.global), &self.block_id)
    }
    fn own(&self) -> Option<Vec<u8>> {
        self.block_fs.read_file(&self.block_id, OUTPUT_FILENAME).ok().flatten()
    }
}

fn put(fs: &FileStore, zone: &str, bytes: &[u8]) {
    fs.make_file(zone, OUTPUT_FILENAME, FileMeta::default(), FileOpts::default()).unwrap();
    fs.append_data(zone, OUTPUT_FILENAME, bytes).unwrap();
}

#[test]
fn a_restore_keeps_a_live_transcript_that_is_newer_than_the_archive() {
    let r = rig();
    // Archived a day ago; the agent's zone has been written since.
    r.archived(now_ms() - DAY_MS, b"old\n");
    put(&r.global, &r.zone(), b"new one\nnew two\n");
    let outcome = r.restore().unwrap();
    assert!(matches!(outcome, RestoreOutcome::KeptLive { live_lines: 2, archive_lines: 1, .. }), "{outcome:?}");
    assert_eq!(r.own(), None, "the block's own copy was not replaced with the archive");
    assert_eq!(r.global.read_file(&r.zone(), OUTPUT_FILENAME).unwrap().unwrap(), b"new one\nnew two\n");
    assert!(!r.marked(), "the pane is not archived: its marker is cleared");
}

#[test]
fn a_restore_keeps_a_live_block_copy_that_is_newer_than_the_archive() {
    let r = rig();
    r.archived(now_ms() - DAY_MS, b"old\n");
    put(&r.block_fs, &r.block_id, b"live\n");
    assert!(matches!(r.restore().unwrap(), RestoreOutcome::KeptLive { live_lines: 1, .. }));
    assert_eq!(r.own().unwrap(), b"live\n");
}

#[test]
fn a_restore_with_no_archive_to_read_keeps_what_the_pane_has_and_clears_the_marker() {
    let r = rig();
    let mut meta = MetaMapType::new();
    meta.insert(META_SESSION_ARCHIVED_AT.to_string(), serde_json::json!(now_ms() - DAY_MS));
    crate::backend::wcore::object_meta::update_object_meta(&r.mstore, &format!("block:{}", r.block_id), &meta).unwrap();
    put(&r.global, &r.zone(), b"live\n");
    assert!(matches!(r.restore().unwrap(), RestoreOutcome::KeptLive { live_lines: 1, archive_lines: 0, .. }));
    assert!(!r.marked());
}

#[test]
fn a_restore_writes_the_archive_back_when_the_pane_has_nothing_newer() {
    let r = rig();
    r.archived(now_ms() + DAY_MS, b"one\ntwo\nthree\n");
    // The agent's zone still holds the record from before the archive: older than it, so not newer output.
    put(&r.global, &r.zone(), b"earlier\n");
    let outcome = r.restore().unwrap();
    assert!(matches!(outcome, RestoreOutcome::Restored { lines: 3, .. }), "{outcome:?}");
    assert_eq!(r.own().unwrap(), b"one\ntwo\nthree\n");
    assert!(!r.marked());
}

#[test]
fn a_restore_of_a_pane_with_no_output_writes_the_archive_back() {
    let r = rig();
    r.archived(now_ms() - DAY_MS, b"one\n");
    assert!(matches!(r.restore().unwrap(), RestoreOutcome::Restored { lines: 1, .. }));
    assert_eq!(r.own().unwrap(), b"one\n");
}

#[test]
fn a_restore_with_neither_an_archive_nor_output_is_an_error() {
    let r = rig();
    assert!(r.restore().unwrap_err().contains("archive_path"));
}

#[test]
fn a_block_that_keeps_its_history_in_its_own_copy_stays_archived_when_it_writes_a_line() {
    // An archive deletes the block's own copy, which is all such a block has: the marker is what keeps Restore reachable.
    for agent_id in [None, Some("claude")] {
        let r = rig_for(agent_id);
        r.archived(now_ms() - 30 * DAY_MS, b"old\n");
        let _ = resolve_zone(&r, true);
        assert!(r.marked(), "agentId {agent_id:?}: the marker stays, Restore stays reachable");
    }
}

fn resolve_zone(r: &Rig, store_available: bool) -> Option<String> {
    crate::backend::transcript::append::resolve_global_output_zone_with(&Some(r.mstore.clone()), &r.block_id, store_available, None)
}

/// The events a broker published, as (name, data).
fn watch(broker: &crate::backend::mps::Broker) -> Arc<std::sync::Mutex<Vec<(String, Option<serde_json::Value>)>>> {
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let sink = seen.clone();
    broker.add_observer(Arc::new(move |e: &crate::backend::mps::MuxEvent| sink.lock().unwrap().push((e.event.clone(), e.data.clone()))));
    seen
}

fn block_updates(seen: &std::sync::Mutex<Vec<(String, Option<serde_json::Value>)>>) -> Vec<serde_json::Value> {
    seen.lock().unwrap().iter().filter(|(name, _)| name == crate::backend::mps::EVENT_MUX_OBJ_UPDATE).filter_map(|(_, d)| d.clone()).collect()
}

#[test]
fn a_session_clearing_the_marker_tells_open_panes_the_block_changed() {
    let r = rig();
    r.archived(now_ms() - 30 * DAY_MS, b"old
");
    let broker = crate::backend::mps::Broker::new();
    let seen = watch(&broker);
    crate::backend::transcript::append::resolve_global_output_zone_with(&Some(r.mstore.clone()), &r.block_id, true, Some(&broker));
    let updates = block_updates(&seen);
    assert_eq!(updates.len(), 1, "one block update: {updates:?}");
    // A window drops an update whose object has no `otype`, so it is part of what is published.
    assert_eq!(updates[0]["obj"]["otype"], "block", "{:?}", updates[0]);
    assert_eq!(updates[0]["otype"], "block");
    let meta = &updates[0]["obj"]["meta"];
    assert!(meta.get(META_SESSION_ARCHIVED_AT).is_none(), "the update carries the block without the marker: {meta}");
}

#[test]
fn a_block_whose_marker_stays_announces_nothing() {
    let r = rig();
    r.archived(now_ms() - 30 * DAY_MS, b"old
");
    let broker = crate::backend::mps::Broker::new();
    let seen = watch(&broker);
    crate::backend::transcript::append::resolve_global_output_zone_with(&Some(r.mstore.clone()), &r.block_id, false, Some(&broker));
    assert!(block_updates(&seen).is_empty());
}

#[test]
fn an_agent_block_stays_archived_when_the_global_transcript_store_did_not_open() {
    // The pane then reads its own copy, which the archive deleted: clearing the marker would remove Restore and leave it empty.
    let r = rig();
    r.archived(now_ms() - 30 * DAY_MS, b"old
");
    assert_eq!(resolve_zone(&r, false), Some(r.zone()));
    assert!(r.marked(), "the marker stays while there is no store to read the live transcript from");
}

#[test]
fn a_session_that_asks_for_its_transcript_zone_to_write_is_not_archived_any_more() {
    let r = rig();
    r.archived(now_ms() - 30 * DAY_MS, b"old\n");
    assert!(r.marked());
    let zone = resolve_zone(&r, true);
    assert_eq!(zone, Some(r.zone()));
    assert!(!r.marked(), "the marker an old archive left is gone once the session writes again");
}
