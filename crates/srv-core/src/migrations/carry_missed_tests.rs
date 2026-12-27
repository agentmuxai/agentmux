// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;

const OLD: &str = "0.59.26";
const NEW: &str = "0.59.27";

fn data(root: &Path, v: &str) -> PathBuf {
    root.join("channels/stable/versions").join(v).join("data")
}

fn put(dir: &Path, rel: &str, text: &str) {
    let path = dir.join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn read(dir: &Path, rel: &str) -> Option<String> {
    std::fs::read_to_string(dir.join(rel)).ok()
}

/// The update from `OLD` to `NEW`, as far as the folders go.
fn update(root: &Path) {
    let (old, new) = (data(root, OLD), data(root, NEW));
    std::fs::create_dir_all(&new).unwrap();
    let mut missed = Vec::new();
    for name in DATA_ROOT_COPIED_DIRS.into_iter().chain(DATA_ROOT_DIRS) {
        take_folder(&old, &new, name, DATA_ROOT_DIRS.contains(&name), &mut missed);
    }
    record_missed(&old.join("db"), &new.join("db"), missed).unwrap();
}

fn waiting(data: &Path) -> Vec<String> {
    read_missed(data).unwrap().into_iter().map(|m| m.path).collect()
}

/// A folder where `rel` is copied through: the copy fails until [`unblock`].
fn block(data: &Path, rel: &str) {
    put(&data.join(Path::new(rel).with_extension(PART)), "in-the-way", "");
}

fn unblock(data: &Path, rel: &str) {
    std::fs::remove_dir_all(data.join(Path::new(rel).with_extension(PART))).unwrap();
}

#[test]
fn a_name_this_version_has_with_other_bytes_has_not_arrived() {
    let root = tempfile::tempdir().unwrap();
    let (old, new) = (data(root.path(), OLD), data(root.path(), NEW));
    put(&old, "move-in/ongoing.json", "the older one");
    block(&new, "move-in/ongoing.json");
    update(root.path());
    assert_eq!(waiting(&new), ["move-in/ongoing.json"]);

    // This version writes its own by that name before the next start.
    unblock(&new, "move-in/ongoing.json");
    put(&new, "move-in/ongoing.json", "this version's");
    retry_missed(&new);
    assert_eq!(read(&new, "move-in/ongoing.json").unwrap(), "this version's");
    assert_eq!(waiting(&new), ["move-in/ongoing.json"]);
    assert_eq!(missed_from(&new).unwrap(), [OLD], "the only copy of the older one is still waited on");

    std::fs::remove_file(new.join("move-in/ongoing.json")).unwrap();
    retry_missed(&new);
    assert_eq!(read(&new, "move-in/ongoing.json").unwrap(), "the older one");
    assert!(waiting(&new).is_empty());
}

#[test]
fn an_entry_is_taken_whole_or_not_at_all() {
    let root = tempfile::tempdir().unwrap();
    let (old, new) = (data(root.path(), OLD), data(root.path(), NEW));
    put(&old, "agy-keys/agents/u1/chat.db", "older");
    put(&old, "agy-keys/agents/u1/chat.db-wal", "older, not yet in the database");
    put(&old, "agy-keys/agents/u2/chat.db", "another agent's");
    put(&new, "agy-keys/agents/u1/chat.db", "newer");

    update(root.path());
    retry_missed(&new);

    assert_eq!(read(&new, "agy-keys/agents/u1/chat.db").unwrap(), "newer");
    assert!(read(&new, "agy-keys/agents/u1/chat.db-wal").is_none(), "nothing older goes beside a newer database");
    assert_eq!(read(&new, "agy-keys/agents/u2/chat.db").unwrap(), "another agent's", "each agent is an entry of its own");
    assert_eq!(waiting(&new), ["agy-keys/agents/u1"]);
}

#[test]
fn what_arrived_does_not_come_back_after_it_is_deleted_while_something_else_is_waited_on() {
    let root = tempfile::tempdir().unwrap();
    let (old, new) = (data(root.path(), OLD), data(root.path(), NEW));
    put(&old, "move-in/p1/inventory.json", "a plan");
    put(&old, "move-in/undo.json", "stubborn");
    block(&new, "move-in/undo.json");
    update(root.path());
    assert_eq!(waiting(&new), ["move-in/undo.json"]);

    std::fs::remove_dir_all(new.join("move-in/p1")).unwrap();
    retry_missed(&new);
    assert!(!new.join("move-in/p1").exists());
    assert_eq!(waiting(&new), ["move-in/undo.json"]);

    unblock(&new, "move-in/undo.json");
    retry_missed(&new);
    assert_eq!(read(&new, "move-in/undo.json").unwrap(), "stubborn");
    assert!(!new.join("move-in/p1").exists());
    assert!(!new.join(CARRY_MISSED_FILE).exists());
}

#[test]
fn a_source_that_cannot_be_read_is_recorded_and_not_passed_over() {
    let root = tempfile::tempdir().unwrap();
    let (old, new) = (data(root.path(), OLD), data(root.path(), NEW));
    // A file where a folder should be cannot be listed, on every system.
    put(&old, "move-in", "not a folder");
    put(&old, "move-archives", "not a folder");

    update(root.path());
    retry_missed(&new);
    assert_eq!(waiting(&new), ["move-in", "move-archives"]);
    assert_eq!(missed_from(&new).unwrap(), [OLD, OLD]);

    for folder in ["move-in", "move-archives"] {
        std::fs::remove_file(old.join(folder)).unwrap();
        put(&old, &format!("{folder}/kept"), folder);
    }
    retry_missed(&new);
    for folder in ["move-in", "move-archives"] {
        assert_eq!(read(&new, &format!("{folder}/kept")).unwrap(), folder);
    }
    assert!(waiting(&new).is_empty());
}

#[test]
fn the_record_finds_the_older_version_beside_this_one_after_both_are_moved() {
    let root = tempfile::tempdir().unwrap();
    let new = data(root.path(), NEW);
    put(&data(root.path(), OLD), "move-in/undo.json", "the only copy");
    block(&new, "move-in/undo.json");
    update(root.path());
    unblock(&new, "move-in/undo.json");

    std::fs::rename(root.path().join("channels"), root.path().join("moved")).unwrap();
    let new = root.path().join("moved/stable/versions").join(NEW).join("data");
    retry_missed(&new);

    assert_eq!(read(&new, "move-in/undo.json").unwrap(), "the only copy");
    assert!(waiting(&new).is_empty());
}

#[test]
fn a_pack_record_that_cannot_be_copied_is_waited_on_and_tried_again() {
    use super::super::carry_forward::{from_previous_version, mark_prepared};
    let root = tempfile::tempdir().unwrap();
    let (old, new) = (data(root.path(), OLD), data(root.path(), NEW));
    std::fs::create_dir_all(old.join("db")).unwrap();
    let db = rusqlite::Connection::open(old.join("db/objects.db")).unwrap();
    db.execute_batch("CREATE TABLE t (v TEXT)").unwrap();
    let files = ["pack-kept.json", "pack-unsettled.json", "widget-approvals.json"];
    for name in files {
        put(&old, name, name);
        block(&new, name);
    }

    assert!(from_previous_version(&new.join("db"), NEW).is_some());
    assert_eq!(waiting(&new), ["pack-kept.json", "pack-unsettled.json"], "an approval is asked again instead");

    mark_prepared(&new);
    for name in files {
        unblock(&new, name);
    }
    #[cfg(unix)]
    let shared = {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&new, std::fs::Permissions::from_mode(0o755)).unwrap();
        || std::fs::metadata(&new).unwrap().permissions().mode() & 0o777
    };
    assert!(from_previous_version(&new.join("db"), NEW).is_none());
    for name in ["pack-kept.json", "pack-unsettled.json"] {
        assert_eq!(read(&new, name).unwrap(), name);
    }
    #[cfg(unix)]
    assert_eq!(shared(), 0o755, "trying a file again leaves the data folder's access alone");
    assert!(!new.join(CARRY_MISSED_FILE).exists());
}

#[test]
fn the_supervisor_is_told_to_wait_only_while_the_try_takes_long() {
    let said = std::sync::atomic::AtomicUsize::new(0);
    let say = || {
        said.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    };
    let count = || said.load(std::sync::atomic::Ordering::SeqCst);

    when_slow(Duration::from_secs(60), say, || {});
    assert_eq!(count(), 0, "over at once: nothing to wait for");

    // The work ends only once it has been said, so this does not depend on how the threads are scheduled.
    when_slow(Duration::from_millis(10), say, || {
        let give_up = std::time::Instant::now() + Duration::from_secs(30);
        while count() == 0 && std::time::Instant::now() < give_up {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(count(), 1, "said while the work still runs");
    });
    assert_eq!(count(), 1);
}
