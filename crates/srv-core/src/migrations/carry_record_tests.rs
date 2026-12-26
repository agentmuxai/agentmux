// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use std::path::{Path, PathBuf};

use crate::migrations::carry_forward::{confirm_copy, from_previous_version, make_provisional, mark_prepared};

fn db_dir(root: &Path, v: &str) -> PathBuf {
    root.join("channels/stable/versions").join(v).join("data/db")
}

/// An `objects.db` in the version's data, for the next version to copy.
fn seed(root: &Path, v: &str, marker: &str) -> rusqlite::Connection {
    let dir = db_dir(root, v);
    std::fs::create_dir_all(&dir).unwrap();
    let conn = rusqlite::Connection::open(dir.join("objects.db")).unwrap();
    conn.execute_batch("CREATE TABLE t (v TEXT)").unwrap();
    conn.execute("INSERT INTO t VALUES (?1)", [marker]).unwrap();
    conn
}

#[test]
fn a_carried_move_the_new_version_has_already_removed_still_leaves_the_older_versions_folder() {
    let root = tempfile::tempdir().unwrap();
    let _prev = seed(root.path(), "0.59.26", "previous");
    let old_data = db_dir(root.path(), "0.59.26").parent().unwrap().to_path_buf();
    let new = db_dir(root.path(), "0.59.27");
    let new_data = new.parent().unwrap().to_path_buf();
    let journal = ("move-journals", "agent-1.json");
    let carried = ("move-archives", "worker-5.abf");
    let own = ("move-archives", "worker-6.abf");
    let rewritten = ("move-archives", "worker-7.abf");
    let write = |data: &Path, (dir, file): (&str, &str), body: &str| {
        std::fs::create_dir_all(data.join(dir)).unwrap();
        std::fs::write(data.join(dir).join(file), body).unwrap();
    };
    for file in [journal, carried, own, rewritten] {
        write(&old_data, file, "as it was");
    }
    write(&new_data, own, "this version's");

    assert!(from_previous_version(&new, "0.59.27").is_some());
    make_provisional(&new_data);
    mark_prepared(&new_data);
    // The moves are resumed while the copy is provisional: this version's copies go.
    for (dir, file) in [journal, carried, rewritten] {
        std::fs::remove_file(new_data.join(dir).join(file)).unwrap();
    }
    write(&old_data, rewritten, "written since");
    let later = ("move-archives", "worker-8.abf");
    write(&old_data, later, "made since");
    confirm_copy(&new_data);

    let there = |(dir, file): (&str, &str)| old_data.join(dir).join(file).exists();
    assert!(!there(journal) && !there(carried), "what was carried leaves, though the copy is gone");
    assert!(there(own), "a file that was never carried stays");
    assert!(there(rewritten), "one the older version has written since stays");
    assert!(there(later), "one made since the copy stays");
}
