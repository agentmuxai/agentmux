// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Overwrite-then-unlink of whole copies (`erase.rs`).

use super::{erase_database, erase_file, make_store_durable, seen, sync_to_disk};

fn secret(len: usize) -> Vec<u8> {
    (0..len).map(|i| (i % 251) as u8 | 1).collect()
}

#[test]
fn a_file_reads_back_as_zeros_the_moment_before_it_is_unlinked() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("copy.db");
    std::fs::write(&path, secret(300_000)).unwrap();
    seen::take();
    erase_file(&path).unwrap();
    assert!(!path.exists());
    let erased = seen::take();
    assert_eq!(erased, vec![(path, 300_000, true)]);
}

#[test]
fn a_file_longer_than_one_write_chunk_is_zeroed_to_its_last_byte() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("big.db");
    let len = (1 << 20) * 2 + 4097;
    std::fs::write(&path, secret(len)).unwrap();
    seen::take();
    erase_file(&path).unwrap();
    assert_eq!(seen::take(), vec![(path, len as u64, true)]);
}

#[test]
fn an_empty_file_and_a_missing_one_are_both_fine() {
    let dir = tempfile::tempdir().unwrap();
    let empty = dir.path().join("empty.db");
    std::fs::write(&empty, b"").unwrap();
    seen::take();
    erase_file(&empty).unwrap();
    assert!(!empty.exists());
    erase_file(&dir.path().join("missing.db")).unwrap();
    assert_eq!(seen::take().len(), 1, "only the empty file was erased");
}

#[test]
fn a_folder_is_refused_and_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    let sub = dir.path().join("sub");
    std::fs::create_dir(&sub).unwrap();
    std::fs::write(sub.join("kept.txt"), b"x").unwrap();
    assert!(erase_file(&sub).is_err());
    assert!(sub.join("kept.txt").exists());
}

#[test]
fn a_database_goes_with_its_log_and_its_index_and_each_is_overwritten() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("filestore.db.pre-reclaim");
    for (ext, len) in [("", 70_000usize), ("-wal", 9_000), ("-shm", 32_768)] {
        let mut name = db.as_os_str().to_owned();
        name.push(ext);
        std::fs::write(std::path::PathBuf::from(name), secret(len)).unwrap();
    }
    seen::take();
    erase_database(&db);
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    let erased = seen::take();
    assert_eq!(erased.len(), 3);
    assert!(erased.iter().all(|(_, _, zeroed)| *zeroed), "{erased:?}");
}

#[test]
fn a_database_that_is_not_there_is_not_an_error() {
    let dir = tempfile::tempdir().unwrap();
    erase_database(&dir.path().join("nothing.db"));
}

#[cfg(unix)]
#[test]
fn a_link_is_unlinked_and_the_file_it_points_at_is_not_touched() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("target.db");
    std::fs::write(&target, secret(5000)).unwrap();
    let link = dir.path().join("link.db");
    std::os::unix::fs::symlink(&target, &link).unwrap();
    seen::take();
    erase_file(&link).unwrap();
    assert!(!link.exists() && target.exists());
    assert_eq!(std::fs::read(&target).unwrap(), secret(5000));
    assert!(seen::take().is_empty());
}

#[test]
fn a_file_is_flushed_and_a_missing_one_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("kept.db");
    std::fs::write(&path, secret(1000)).unwrap();
    sync_to_disk(&path).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), secret(1000), "flushing changes nothing");
    assert!(sync_to_disk(&dir.path().join("missing.db")).is_err());
}

#[test]
fn a_store_is_made_durable_and_a_missing_one_is_not_created() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("store.db");
    let c = rusqlite::Connection::open(&db).unwrap();
    c.execute_batch("CREATE TABLE t(x); INSERT INTO t VALUES (1);").unwrap();
    drop(c);
    make_store_durable(&db).unwrap();
    let missing = dir.path().join("missing.db");
    assert!(make_store_durable(&missing).is_err());
    assert!(!missing.exists(), "a store that is not there is not created");
}
