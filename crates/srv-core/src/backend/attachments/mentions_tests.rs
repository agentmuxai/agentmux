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
