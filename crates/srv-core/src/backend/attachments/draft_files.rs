// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Files that a saved message-box draft names. They were never sent, so the sweep would take them by age: each pass of
//! the sweeper dates them first.

use std::collections::HashSet;
use std::time::{Duration, SystemTime};

use super::store::{owner_of, walk_files, Store};
use super::Service;

impl Store {
    /// Date every file of the attachments in `ids` as used now.
    pub fn date_files(&self, ids: &HashSet<String>) {
        if ids.is_empty() {
            return;
        }
        let now = SystemTime::now();
        for sub in ["blobs", "derived", "unread"] {
            for path in walk_files(&self.root().join(sub)).unwrap_or_default() {
                if owner_of(sub, &path).is_some_and(|id| ids.contains(&id)) {
                    let _ = std::fs::OpenOptions::new().write(true).open(&path).and_then(|f| f.set_modified(now));
                }
            }
        }
    }
}

impl Service {
    /// Where the sweeper learns which files drafts name. `None` from it means that can't be read.
    pub fn keep_draft_files(&self, named: impl Fn() -> Option<HashSet<String>> + Send + Sync + 'static) {
        let _ = self.draft_files.set(Box::new(named));
    }

    /// One pass of the sweeper: the files removed, and those of sent attachments left alone. Nothing is swept while it
    /// is not known which files drafts name.
    pub(super) fn sweep_pass(&self, retention: Duration) -> (usize, usize) {
        let Some(ids) = self.draft_files.get().and_then(|named| named()) else {
            return (0, 0);
        };
        self.store.date_files(&ids);
        self.store.sweep_counted(retention)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn aged(store: &Store, id: &str) {
        let blob = store.blob_path(id, "png");
        std::fs::create_dir_all(blob.parent().unwrap()).unwrap();
        std::fs::write(&blob, b"x").unwrap();
        let then = SystemTime::now() - Duration::from_secs(8 * 24 * 3600);
        std::fs::OpenOptions::new().write(true).open(&blob).unwrap().set_modified(then).unwrap();
    }

    #[test]
    fn a_file_a_draft_names_outlives_the_age_sweep() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().join("attachments"));
        let (held, loose) = ("a".repeat(64), "b".repeat(64));
        aged(&store, &held);
        aged(&store, &loose);
        store.date_files(&HashSet::from([held.clone()]));
        assert_eq!(store.sweep(Duration::from_secs(30 * 24 * 3600)), 1);
        assert!(store.blob_path(&held, "png").is_file());
        assert!(!store.blob_path(&loose, "png").is_file());
    }
}
