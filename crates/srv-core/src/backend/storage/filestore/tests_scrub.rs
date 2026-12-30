// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Removing for real, and knowing the one copy is sound (SPEC_HISTORY_COMPACT_FORM_ONLY_2026_11_23.md §6.1,
//! §6.2, §7.4): `secure_delete` on every connection, `synchronous=FULL` for the transcript store, the
//! write-ahead log overwritten after a deletion, and `quick_check` at start and on a timer.

use std::path::Path;
use std::time::{Duration, Instant};

use super::checkpointer::{Checkpointer, FRAMES_THRESHOLD};
use super::{FileMeta, FileOpts, FileStore};

const N: &str = "output";
/// A value that appears nowhere else in the store, long enough to span pages.
const MARKER: &[u8] = b"SCRUBMARKER-7f3a9c1e-";

fn no_other_srv() -> Option<String> {
    None
}

fn marker_text() -> Vec<u8> {
    let mut data = Vec::new();
    while data.len() < 150_000 {
        data.extend_from_slice(b"{\"text\":\"");
        data.extend_from_slice(MARKER);
        data.extend_from_slice(b"\"}\n");
    }
    data
}

fn holds_marker(path: &Path) -> bool {
    match std::fs::read(path) {
        Ok(bytes) => bytes.windows(MARKER.len()).any(|w| w == MARKER),
        Err(_) => false,
    }
}

fn pragma(store: &FileStore, name: &str) -> i64 {
    store.conn().lock().unwrap().query_row(&format!("PRAGMA {name}"), [], |r| r.get(0)).unwrap()
}

fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
    let until = Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(Instant::now() < until, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Copy the log back into the database file and empty it, the way these tests need it before they look at the file. A store
/// opened a moment ago is still running its structural check at start on the checkpointer's thread, which holds a read
/// transaction while it reads every page; the truncate then reports busy, and the test's premise (the log is empty and the
/// bytes are in the database file) does not hold. The check ends on its own, so ask again until the truncate is done.
fn checkpoint_apart(store: &FileStore) {
    wait_for("the log to be emptied", || store.checkpoint_truncate_apart().unwrap());
}

#[test]
fn every_file_backed_store_deletes_for_real_and_only_the_transcript_store_waits_for_its_fsync() {
    let dir = tempfile::tempdir().unwrap();
    let transcripts = FileStore::open_global_transcripts(&dir.path().join("global.db")).unwrap();
    let other = FileStore::open(&dir.path().join("other.db")).unwrap();
    let memory = FileStore::open_in_memory().unwrap();
    assert_eq!(pragma(&transcripts, "secure_delete"), 1, "transcript store");
    assert_eq!(pragma(&other, "secure_delete"), 1, "another file-backed store");
    assert_eq!(pragma(&memory, "secure_delete"), 1, "the setting is the same in memory");
    // synchronous: 2 is FULL, 1 is NORMAL.
    assert_eq!(pragma(&transcripts, "synchronous"), 2, "the transcript store waits for its fsync");
    assert_eq!(pragma(&other, "synchronous"), 1, "the others keep NORMAL");
}

#[test]
fn a_deleted_conversation_is_in_neither_the_database_nor_its_log_once_the_log_is_scrubbed() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("filestore.db");
    let wal = dir.path().join("filestore.db-wal");
    let store = FileStore::open_global_transcripts(&db).unwrap();
    store.make_file("agent:gone:current", N, FileMeta::new(), FileOpts::default()).unwrap();
    store.append_lines("agent:gone:current", N, &marker_text()).unwrap();
    // The marker is in the database file now, not only in the log.
    checkpoint_apart(&store);
    assert!(holds_marker(&db), "the test needs the marker in the database file to begin with");

    store.delete_zone("agent:gone:current").unwrap();
    // The delete freed the pages, secure_delete zeroed them: the database file has no marker
    // once the log's copy of the zeroed pages is back in it.
    assert!(store.scrub_wal(no_other_srv).unwrap(), "nothing else was using the store");
    assert!(!holds_marker(&db), "the database file still holds the deleted bytes");
    assert!(!holds_marker(&wal), "the log still holds the deleted bytes");
    // The scrub left the store usable and sound.
    store.make_file("agent:next:current", N, FileMeta::new(), FileOpts::default()).unwrap();
    store.append_lines("agent:next:current", N, b"{\"text\":\"after\"}\n").unwrap();
    assert_eq!(store.read_file("agent:next:current", N).unwrap().unwrap(), b"{\"text\":\"after\"}\n");
}

#[test]
fn the_log_keeps_the_old_bytes_without_a_scrub_which_is_what_the_scrub_is_for() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("filestore.db");
    let wal = dir.path().join("filestore.db-wal");
    let store = FileStore::open_global_transcripts(&db).unwrap();
    store.make_file("agent:gone:current", N, FileMeta::new(), FileOpts::default()).unwrap();
    store.append_lines("agent:gone:current", N, &marker_text()).unwrap();
    store.delete_zone("agent:gone:current").unwrap();
    assert!(holds_marker(&wal), "without a scrub the log still has the page versions from before the delete");
    assert!(store.scrub_wal(no_other_srv).unwrap());
    assert!(!holds_marker(&wal));
    assert!(!holds_marker(&db));
}

#[test]
fn a_scrub_while_a_writer_keeps_writing_never_loses_a_commit() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("filestore.db");
    let store = std::sync::Arc::new(FileStore::open_global_transcripts(&db).unwrap());
    store.make_file("agent:w:current", N, FileMeta::new(), FileOpts::default()).unwrap();
    let writer = {
        let store = std::sync::Arc::clone(&store);
        std::thread::spawn(move || {
            for i in 0..300u32 {
                store.append_lines("agent:w:current", N, format!("{{\"n\":{i}}}\n").as_bytes()).unwrap();
            }
        })
    };
    let mut ran = 0;
    while !writer.is_finished() {
        if store.scrub_wal(no_other_srv).unwrap() {
            ran += 1;
        }
    }
    writer.join().unwrap();
    assert!(ran > 0, "at least one scrub ran between the writes");
    let text = String::from_utf8(store.read_file("agent:w:current", N).unwrap().unwrap()).unwrap();
    assert_eq!(text.lines().count(), 300, "every acknowledged line is there");
    assert!(store.scrub_wal(no_other_srv).unwrap());
    let reopened = FileStore::open_global_transcripts(&db).unwrap();
    assert_eq!(String::from_utf8(reopened.read_file("agent:w:current", N).unwrap().unwrap()).unwrap().lines().count(), 300);
}

#[test]
fn an_in_memory_store_has_no_log_to_scrub() {
    let memory = FileStore::open_in_memory().unwrap();
    assert!(memory.scrub_wal(no_other_srv).unwrap());
    assert_eq!(memory.integrity(), None);
}

#[test]
fn a_sound_store_is_checked_at_start_and_the_check_is_repeated_on_its_timer() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("filestore.db");
    let store = FileStore::open_global_transcripts(&db).unwrap();
    store.make_file("agent:a:current", N, FileMeta::new(), FileOpts::default()).unwrap();
    wait_for("the check at start", || store.integrity().is_some());
    let first = store.integrity().unwrap();
    assert_eq!(first.problem, None, "a fresh store is sound");
    assert_eq!(first.checks, 1);

    let checkpointer =
        Checkpointer::start_checking(&db, Duration::from_millis(10), FRAMES_THRESHOLD, Duration::from_millis(60)).unwrap();
    wait_for("a second check", || checkpointer.integrity().is_some_and(|i| i.checks >= 2));
    assert_eq!(checkpointer.integrity().unwrap().problem, None);
}

/// Another srv's checkpoint can copy back frames a reader of its own still needs, so the log is not overwritten while
/// another srv has the store open: the scrub does not run, and says so, and the log is left as it was.
#[test]
fn the_log_is_not_overwritten_while_another_srv_has_the_store_open() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("filestore.db");
    let store = FileStore::open_global_transcripts(&db).unwrap();
    store.make_file("agent:a:current", N, FileMeta::new(), FileOpts::default()).unwrap();
    store.append_lines("agent:a:current", N, &marker_text()).unwrap();
    let wal = dir.path().join("filestore.db-wal");
    let before = std::fs::read(&wal).unwrap();
    assert!(!store.scrub_wal(|| Some("agentmux-srv (pid 1) is running".to_string())).unwrap(), "it did not run");
    assert_eq!(std::fs::read(&wal).unwrap(), before, "the log was not touched");
    assert!(store.scrub_wal(no_other_srv).unwrap(), "alone, it runs");
}

/// A file that is not a database makes `quick_check` fail with an error, not return a problem row: that error is
/// recorded as the finding, and a busy or interrupted store is not.
#[test]
fn a_store_that_cannot_be_read_as_a_database_is_recorded_as_damaged() {
    use super::checkpointer::run_quick_check;
    use std::sync::Mutex;
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("filestore.db");
    std::fs::write(&db, vec![0x5Au8; 16384]).unwrap();
    let conn = rusqlite::Connection::open(&db).unwrap();
    let record = Mutex::new(None);
    run_quick_check(&conn, &record);
    let found = record.lock().unwrap().clone().expect("the failure to read is a finding, not silence");
    assert!(found.problem.as_ref().is_some_and(|p| p.contains("cannot be read")), "{found:?}");
    assert_eq!(found.checks, 1);

    // An interrupted check is not a finding about the store.
    let sound = tempfile::tempdir().unwrap();
    let ok = FileStore::open_global_transcripts(&sound.path().join("filestore.db")).unwrap();
    drop(ok);
    let conn = rusqlite::Connection::open(sound.path().join("filestore.db")).unwrap();
    let record = Mutex::new(None);
    conn.get_interrupt_handle().interrupt();
    run_quick_check(&conn, &record);
    assert!(record.lock().unwrap().as_ref().is_none_or(|i| i.problem.is_none()), "an interrupt says nothing about damage");
}

#[test]
fn a_store_with_a_damaged_page_is_reported_at_start_and_not_silently_trusted() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("filestore.db");
    {
        let store = FileStore::open_global_transcripts(&db).unwrap();
        for i in 0..40 {
            let zone = format!("agent:{i}:current");
            store.make_file(&zone, N, FileMeta::new(), FileOpts::default()).unwrap();
            store.append_lines(&zone, N, &marker_text()).unwrap();
        }
        checkpoint_apart(&store);
    }
    // Damage a page in the middle of the file: stored data, so the structure no longer matches.
    let mut bytes = std::fs::read(&db).unwrap();
    let at = bytes.len() / 2;
    for b in &mut bytes[at..at + 4096] {
        *b = 0xA5;
    }
    std::fs::write(&db, &bytes).unwrap();
    let _ = std::fs::remove_file(dir.path().join("filestore.db-wal"));
    let _ = std::fs::remove_file(dir.path().join("filestore.db-shm"));

    // A damaged store is not made to open any differently here (repair.rs decides what happens to
    // it); what changes is that it is told: the check at start reports the first problem.
    let conn = rusqlite::Connection::open(&db).unwrap();
    let problem = super::checkpointer::quick_check(&conn).unwrap();
    assert!(problem.is_some(), "quick_check finds the damaged page");
    drop(conn);
    if let Ok(store) = FileStore::open_global_transcripts(&db) {
        wait_for("the check at start", || store.integrity().is_some());
        assert!(store.integrity().unwrap().problem.is_some(), "the store reports it is damaged");
        // Who asks after the check has ended is told of what it found.
        let (tell, told) = std::sync::mpsc::channel();
        store.on_damage(move |problem| tell.send(problem.to_string()).unwrap());
        assert_eq!(Some(told.try_recv().unwrap()), store.integrity().unwrap().problem);
    }

    // Who asked before is told by the check itself, each time.
    let checkpointer = Checkpointer::start_checking(&db, Duration::from_millis(10), FRAMES_THRESHOLD, Duration::from_millis(60)).unwrap();
    let (tell, told) = std::sync::mpsc::channel();
    checkpointer.on_damage(std::sync::Arc::new(move |problem: &str| drop(tell.send(problem.to_string()))));
    for _ in 0..2 {
        assert!(!told.recv_timeout(Duration::from_secs(10)).expect("told").is_empty());
    }
}

#[test]
fn a_sound_store_tells_nobody() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("filestore.db");
    drop(FileStore::open_global_transcripts(&db).unwrap());
    let checkpointer = Checkpointer::start_checking(&db, Duration::from_millis(10), FRAMES_THRESHOLD, Duration::from_millis(20)).unwrap();
    checkpointer.on_damage(std::sync::Arc::new(|problem: &str| panic!("told of {problem}")));
    wait_for("three checks", || checkpointer.integrity().is_some_and(|i| i.checks >= 3));
}
