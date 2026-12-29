// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use std::path::{Path, PathBuf};

use super::super::carry_forward::{from_previous_version, make_provisional, mark_prepared, never_ran, source_for, UNFINISHED_FILE};
use super::*;

const OLD: &str = "0.60.41";
const NEW: &str = "0.60.92";

fn db_dir(root: &Path, v: &str) -> PathBuf {
    root.join("channels/stable/versions").join(v).join("data/db")
}

/// `v` works in its own data: what it holds from here is `text`.
fn work(root: &Path, v: &str, text: &str) {
    let dir = db_dir(root, v);
    std::fs::create_dir_all(&dir).unwrap();
    let conn = rusqlite::Connection::open(dir.join("objects.db")).unwrap();
    conn.execute_batch("CREATE TABLE IF NOT EXISTS t (v TEXT); DELETE FROM t").unwrap();
    conn.execute("INSERT INTO t VALUES (?1)", [text]).unwrap();
}

fn held(db: &Path) -> String {
    rusqlite::Connection::open(db.join("objects.db")).unwrap().query_row("SELECT v FROM t", [], |r| r.get(0)).unwrap()
}

/// `v` starts `later_ms` from now and records it, as `upgrade_notice::init` does.
fn start(root: &Path, v: &str, later_ms: i64) {
    let at = agentmux_common::time::now_ms() + later_ms;
    crate::backend::upgrade_notice::observe_start(&root.join("channels/stable"), v, at);
    mark_started(db_dir(root, v).parent().unwrap());
}

/// The older version was used, and the new one's data is copied from it and prepared. The new version's `data/db`.
fn updated(root: &Path) -> PathBuf {
    work(root, OLD, "before");
    start(root, OLD, -60_000);
    let new = db_dir(root, NEW);
    assert!(from_previous_version(&new, NEW).is_some());
    mark_prepared(new.parent().unwrap());
    new
}

/// srv failed after its migrations, or the computer went off before the start was recorded. The person goes back, works, and
/// starts the same version again.
#[test]
fn a_prepared_copy_that_never_ran_is_made_again_after_the_person_went_back() {
    let root = tempfile::tempdir().unwrap();
    let new = updated(root.path());
    assert!(never_ran(&new, (0, 60, 92)), "prepared, and not started");
    let journal = db_dir(root.path(), OLD).parent().unwrap().join("move-journals").join("agent-1.json");
    std::fs::create_dir_all(journal.parent().unwrap()).unwrap();
    std::fs::write(&journal, "{}").unwrap();

    for (day, text) in [(1, "a day's work"), (2, "another day's work")] {
        start(root.path(), OLD, day * 60_000);
        work(root.path(), OLD, text);
        assert!(from_previous_version(&new, NEW).is_some(), "day {day}");
        assert_eq!(held(&new), text, "the update opens what the person had, not the copy from before");
        mark_prepared(new.parent().unwrap());
        assert!(journal.exists(), "the older version keeps its stopped move until the new one has started");
    }
    assert!(!new.with_file_name("db.undone").exists(), "nobody worked in those copies");
    assert!(new.with_file_name("db.unfinished").exists() && !new.with_file_name("db.removed").exists(), "one is kept");

    start(root.path(), NEW, 180_000);
    assert!(!journal.exists() && new.with_file_name("move-journals").join("agent-1.json").exists(), "now it is in one place");
}

/// The boot gate asks [`source_for`] right after preparing: it must not ask for the preparation again.
#[test]
fn a_prepared_copy_is_opened_as_it_is_while_nobody_went_back() {
    let root = tempfile::tempdir().unwrap();
    let new = updated(root.path());
    assert!(!new.join(UNFINISHED_FILE).exists());
    assert!(source_for(&new, NEW).is_none());
    assert_eq!(from_previous_version(&new, NEW), None, "a second try without going back copies nothing again");
}

#[test]
fn a_version_that_came_up_keeps_its_own_data() {
    let root = tempfile::tempdir().unwrap();
    let new = updated(root.path());
    start(root.path(), NEW, 0);
    work(root.path(), NEW, "work in the new version");

    // Closed and started again, and once more after a day in the older version.
    assert_eq!(from_previous_version(&new, NEW), None);
    start(root.path(), NEW, 60_000);
    work(root.path(), OLD, "a day in the older version");
    start(root.path(), OLD, 120_000);
    assert_eq!(from_previous_version(&new, NEW), None);
    assert_eq!(held(&new), "work in the new version");
}

/// On Windows another program can hold the mark at the moment the version starts. A folder in its place can't be removed
/// as a file by anyone.
#[test]
fn a_version_that_came_up_keeps_its_own_data_when_the_mark_cannot_be_removed() {
    let root = tempfile::tempdir().unwrap();
    let new = updated(root.path());
    std::fs::remove_file(new.join(NOT_STARTED_FILE)).unwrap();
    std::fs::create_dir(new.join(NOT_STARTED_FILE)).unwrap();

    start(root.path(), NEW, 0);
    work(root.path(), NEW, "work in the new version");
    assert!(new.join(NOT_STARTED_FILE).exists());
    start(root.path(), OLD, 60_000);

    assert!(!never_started(&new));
    assert_eq!(from_previous_version(&new, NEW), None);
    assert_eq!(held(&new), "work in the new version");
}

/// A Headless server's copy has a mark of its own (`carry-provisional`), and what it says stays as it was.
#[test]
fn a_provisional_copy_gets_no_second_mark() {
    let root = tempfile::tempdir().unwrap();
    work(root.path(), OLD, "before");
    start(root.path(), OLD, -60_000);
    let new = db_dir(root.path(), NEW);
    assert!(from_previous_version(&new, NEW).is_some());
    make_provisional(new.parent().unwrap());
    mark_prepared(new.parent().unwrap());
    assert!(!new.join(NOT_STARTED_FILE).exists() && !new.join(UNFINISHED_FILE).exists());
    assert!(source_for(&new, NEW).is_none());
}
