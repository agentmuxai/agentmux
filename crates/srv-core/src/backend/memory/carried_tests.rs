// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use std::path::PathBuf;
use std::time::Duration;

use super::*;
use crate::backend::agent_archive::place;
use crate::backend::memory::native_files::{memory_dir_for_cwd, refresh_memory_mirror_from_live_fs};
use crate::backend::memory::reconcile::{reconcile_before_spawn, SpawnMemory};

const UID: &str = "agent-carried";
const CWD: &str = "/work/carried";

struct Fixture {
    fs: FileStore,
    store: Store,
    config: tempfile::TempDir,
    _guard: std::sync::MutexGuard<'static, ()>,
}

impl Fixture {
    fn new() -> Self {
        let guard = crate::test_support::ISOLATED_AUTH_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let store = Store::open_in_memory().unwrap();
        let mut def = crate::backend::storage::agents::test_agent_def(UID, UID, "claude", "agent", 1, "");
        def.working_directory = CWD.to_string();
        store.agent_def_insert(&mut def).unwrap();
        Self { fs: FileStore::open_in_memory().unwrap(), store, config: tempfile::tempdir().unwrap(), _guard: guard }
    }

    fn cfg(&self) -> String {
        self.config.path().display().to_string()
    }

    fn dir(&self) -> PathBuf {
        memory_dir_for_cwd(&self.cfg(), CWD)
    }

    fn put(&self, name: &str, text: &str) {
        std::fs::create_dir_all(self.dir()).unwrap();
        std::fs::write(self.dir().join(name), text).unwrap();
    }

    fn start(&self) {
        self.start_in(CWD);
    }

    fn start_in(&self, cwd: &str) {
        let cfg = self.cfg();
        let m = SpawnMemory { uid: UID, provider: "claude", config_dir: Some(&cfg), cwd, overridden: false, history_stores: Some(&[]) };
        reconcile_before_spawn(&self.fs, &self.store, &m, Duration::from_secs(10));
    }

    /// What an export carries: the mirror is refreshed first.
    fn carried(&self) -> Vec<(String, String)> {
        refresh_memory_mirror_from_live_fs(UID, &self.dir(), &self.store).unwrap();
        let (files, problems) = files(Some(&self.fs), &self.store, UID, Some(&self.dir())).unwrap();
        assert!(problems.is_empty(), "{problems:?}");
        files.into_iter().collect()
    }
}

fn pairs(want: &[(&str, &str)]) -> Vec<(String, String)> {
    want.iter().map(|(n, t)| (n.to_string(), t.to_string())).collect()
}

#[test]
fn a_file_deleted_from_the_folder_is_not_carried_before_or_after_the_record_says_so() {
    let f = Fixture::new();
    f.put("MEMORY.md", "index");
    f.put("old.md", "no longer true");
    f.start();
    assert_eq!(f.carried(), pairs(&[("MEMORY.md", "index"), ("old.md", "no longer true")]));

    std::fs::remove_file(f.dir().join("old.md")).unwrap();
    f.put("MEMORY.md", "changed since the start");
    assert_eq!(f.carried(), pairs(&[("MEMORY.md", "changed since the start")]), "before the next start records it");
    f.start();
    assert_eq!(f.carried(), pairs(&[("MEMORY.md", "changed since the start")]));

    f.put("old.md", "written again");
    assert_eq!(f.carried().len(), 2, "a file of that name is back");
}

/// A new agent has no folder at its first start, so nothing is recorded until its second: only the mirror saw the file.
#[test]
fn a_file_deleted_in_the_first_session_is_not_carried() {
    let f = Fixture::new();
    f.start();
    f.put("MEMORY.md", "index");
    f.put("old.md", "no longer true");
    let both = pairs(&[("MEMORY.md", "index"), ("old.md", "no longer true")]);
    assert_eq!(f.carried(), both);
    std::fs::remove_file(f.dir().join("old.md")).unwrap();
    assert_eq!(f.carried(), pairs(&[("MEMORY.md", "index")]));

    // An empty folder says nothing about deletions, and an agent that used another folder may have the file there.
    std::fs::remove_file(f.dir().join("MEMORY.md")).unwrap();
    assert_eq!(f.carried(), both);
    f.put("MEMORY.md", "index");
    f.start_in("/work/elsewhere");
    assert_eq!(f.carried(), both);
}

#[test]
fn a_folder_that_is_gone_or_was_emptied_deletes_nothing() {
    let f = Fixture::new();
    f.put("MEMORY.md", "index");
    f.put("notes.md", "keep");
    f.start();
    let all = pairs(&[("MEMORY.md", "index"), ("notes.md", "keep")]);
    for name in ["MEMORY.md", "notes.md"] {
        std::fs::remove_file(f.dir().join(name)).unwrap();
    }
    assert_eq!(f.carried(), all);
    std::fs::remove_dir_all(f.dir()).unwrap();
    assert_eq!(f.carried(), all);
}

/// An import puts the memory in the record; the folder and the mirror get it at the first start.
#[test]
fn an_agent_that_arrived_and_was_never_started_takes_its_memory_along() {
    let f = Fixture::new();
    place::place_memory(&f.fs, UID, &[("notes.md".to_string(), b"from the first computer".to_vec()), ("gone.md".to_string(), b"x".to_vec())]);
    place::remove_memory(&f.fs, UID, &["gone.md".to_string()]);
    assert_eq!(f.carried(), pairs(&[("notes.md", "from the first computer")]));
}

#[test]
fn a_file_only_the_mirror_knows_is_carried() {
    let f = Fixture::new();
    f.store.agent_native_memory_upsert(UID, "other-channel.md", "seen elsewhere", None, "", 14, 1).unwrap();
    assert_eq!(f.carried(), pairs(&[("other-channel.md", "seen elsewhere")]));
    let (without_a_record, _) = files(None, &f.store, UID, None).unwrap();
    assert_eq!(without_a_record.len(), 1);
}
