// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The file store's folder lock: a writer waits for another process, and the lock file is not an entry.

use std::path::Path;

use super::super::secret_store_lock::{writing_within, LOCK_FILE};
use super::{account_key, file};

/// What another srv sharing the folder does: its own handle on the lock file, held with the OS lock.
fn hold_the_folder_lock_like_another_process(dir: &Path) -> std::fs::File {
    let other = std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).open(dir.join(LOCK_FILE)).unwrap();
    other.lock().unwrap();
    other
}

#[test]
fn a_writer_waits_while_another_process_holds_the_folder_lock() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().to_path_buf();
    let key = account_key("abc");
    file::put(&dir, &key, "old").unwrap();
    let other = hold_the_folder_lock_like_another_process(&dir);
    // While the other process writes, this one's turn is refused, and nothing is overwritten.
    let refused = writing_within(&dir, std::time::Duration::from_millis(50));
    assert!(refused.is_err(), "a second writer took the turn");
    assert_eq!(file::get_optional(&dir, &key).unwrap().as_deref().map(String::as_str), Some("old"));
    // A put started now waits for the other process to finish, then writes.
    let writer = {
        let (dir, key) = (dir.clone(), key.clone());
        std::thread::spawn(move || file::put(&dir, &key, "new"))
    };
    std::thread::sleep(std::time::Duration::from_millis(150));
    assert_eq!(file::get_optional(&dir, &key).unwrap().as_deref().map(String::as_str), Some("old"), "the put did not wait");
    drop(other);
    writer.join().unwrap().unwrap();
    assert_eq!(file::get_optional(&dir, &key).unwrap().as_deref().map(String::as_str), Some("new"));
}

#[test]
fn a_sealing_pass_and_a_delete_wait_for_the_other_process_too() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().to_path_buf();
    let key = account_key("abc");
    file::put(&dir, &key, "kept").unwrap();
    let other = hold_the_folder_lock_like_another_process(&dir);
    let deleter = {
        let (dir, key) = (dir.clone(), key.clone());
        std::thread::spawn(move || file::delete(&dir, &key))
    };
    std::thread::sleep(std::time::Duration::from_millis(150));
    assert!(file::get_optional(&dir, &key).unwrap().is_some(), "the delete did not wait");
    drop(other);
    deleter.join().unwrap().unwrap();
    assert!(file::get_optional(&dir, &key).unwrap().is_none());
}

#[test]
fn the_lock_file_is_not_an_entry_and_is_left_alone() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().to_path_buf();
    file::put(&dir, &account_key("abc"), "x").unwrap();
    assert!(dir.join(LOCK_FILE).is_file());
    file::delete(&dir, &account_key("abc")).unwrap();
    assert!(dir.join(LOCK_FILE).is_file(), "the lock file is never removed");
}
