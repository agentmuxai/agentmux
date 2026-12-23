// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::storage::filestore::{FileMeta, FileOpts};
use std::io::Write;

fn id(c: char) -> String {
    c.to_string().repeat(ID_LEN)
}

fn history(dir: &Path, zone: &str, text: &str) -> FileStore {
    let fs = FileStore::open_global_transcripts(&dir.join("filestore.db")).unwrap();
    write(&fs, zone, text);
    fs
}

fn write(fs: &FileStore, zone: &str, text: &str) {
    fs.make_file(zone, "output", FileMeta::default(), FileOpts::default()).unwrap();
    fs.append_data(zone, "output", text.as_bytes()).unwrap();
}

/// An id is found wherever it is written: in a conversation, an archived one, a table's row, and a session or an
/// archive in a file of its own. One that nothing names is not.
#[test]
fn an_id_is_found_wherever_a_conversation_is_kept() {
    let dir = tempfile::tempdir().unwrap();
    // Over the edge between two parts, where an id is cut in two.
    let long = format!("{}1. c.pdf — /data/attachments/named/{}/c.pdf\\n", "x ".repeat(32 * 1024 - 40), id('a'));
    let fs = history(dir.path(), "agent:one:current", &long);
    write(&fs, "agent:retired:archive:1700000000000", &format!("derived/bb/{}.v1-e2000.send.png", id('b')));
    let db = Store::open(&dir.path().join("objects.db")).unwrap();
    db.conn().lock().unwrap().execute_batch(&format!("CREATE TABLE t (a TEXT, b BLOB); INSERT INTO t VALUES ('{}', NULL);", id('c'))).unwrap();
    let files = dir.path().join("sessions");
    std::fs::create_dir_all(files.join("deeper")).unwrap();
    std::fs::write(files.join("deeper").join("s.jsonl"), id('d')).unwrap();
    let mut gz = flate2::write::GzEncoder::new(std::fs::File::create(files.join("old.jsonl.gz")).unwrap(), flate2::Compression::fast());
    gz.write_all(id('e').as_bytes()).unwrap();
    gz.finish().unwrap();

    let known: HashSet<String> = "abcdef".chars().map(id).collect();
    let places = Places { histories: vec![&fs], databases: vec![&db], folders: vec![files, dir.path().join("not-there")] };
    let expected: HashSet<String> = "abcde".chars().map(id).collect();
    assert_eq!(named(&known, &places), Some(expected));
}

/// A lost part of a conversation could have named any file: nothing is said to be unnamed then.
#[test]
fn a_history_with_a_lost_part_gives_no_answer() {
    let dir = tempfile::tempdir().unwrap();
    let fs = history(dir.path(), "agent:one:current", &"x".repeat(200 * 1024));
    let known = HashSet::from([id('a')]);
    let places = || Places { histories: vec![&fs], ..Default::default() };
    assert_eq!(named(&known, &places()), Some(HashSet::new()));
    let other = rusqlite::Connection::open(dir.path().join("filestore.db")).unwrap();
    assert_eq!(other.execute("DELETE FROM db_file_data WHERE partidx = 1", []).unwrap(), 1);
    assert_eq!(named(&known, &places()), None);
}

fn zstd_file(path: &Path, text: &str) {
    std::fs::write(path, zstd::encode_all(text.as_bytes(), 3).unwrap()).unwrap();
}

/// Each tool keeps its sessions its own way: compressed with zstd, one JSON document, a database (what it was just told
/// is still in the file beside it).
#[test]
fn an_id_is_found_in_every_kind_of_session_file() {
    let dir = tempfile::tempdir().unwrap();
    zstd_file(&dir.path().join("session.v4.jsonl.zstd"), &id('a'));
    // One frame for each time it was written to.
    let mut log = zstd::encode_all(&b"first"[..], 3).unwrap();
    log.extend(zstd::encode_all(id('b').as_bytes(), 3).unwrap());
    std::fs::write(dir.path().join("rollout-1.jsonl.zst"), log).unwrap();
    std::fs::write(dir.path().join("session-1.json"), format!("{{\"text\":\"{}\"}}", id('c'))).unwrap();
    let db = Connection::open(dir.path().join("tool.db")).unwrap();
    db.execute_batch(&format!("PRAGMA journal_mode=WAL; CREATE TABLE part (data TEXT); CREATE VIRTUAL TABLE found USING fts5(data); INSERT INTO part VALUES ('{}');", id('d'))).unwrap();
    std::fs::write(dir.path().join("empty.jsonl.gz"), b"").unwrap();

    let known: HashSet<String> = "abcde".chars().map(id).collect();
    let places = Places { folders: vec![dir.path().to_path_buf()], ..Default::default() };
    assert_eq!(named(&known, &places), Some("abcd".chars().map(id).collect()));
}

/// A session file that can't be read to its end could name any file: cut short, or damaged from its first byte on.
#[test]
fn a_damaged_session_file_gives_no_answer() {
    let known = HashSet::from([id('a')]);
    let text: String = (0..20_000).map(|n| format!("{n} ")).collect();
    let whole = zstd::encode_all(text.as_bytes(), 3).unwrap();
    let mut header = b"SQLite format 3\0".to_vec();
    header.extend([7u8; 200]);
    for (name, bytes) in [("session.v4.jsonl.zstd", whole[..whole.len() / 2].to_vec()), ("rollout.jsonl.zst", b"not compressed".to_vec()), ("tool.db", header)] {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(name), bytes).unwrap();
        assert_eq!(named(&known, &Places { folders: vec![dir.path().to_path_buf()], ..Default::default() }), None, "{name}");
    }
}
