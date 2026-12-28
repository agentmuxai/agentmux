// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A Vault collection's key at rest: sealed under the Vault key and never in the clear in the file, the log beside it or a free page;
// the Kanban's key kept as before; no Vault key, no key read or written; and the clean-up of a database an earlier build wrote.

use rusqlite::Connection;
use zeroize::Zeroizing;

use super::keys::{KeyStore, SqlKeys};
use super::log;
use super::vault_keys::{clean_up_once, VaultKeys};
use crate::backend::vault::seal::{self, Key};

const NOW: i64 = 1_800_000_000_000;
const VAULT: &str = "vsync-0123456789abcdef0123456789abcdef";
const BOARD: &str = "board.k";
/// A key that is easy to find in a file: 32 equal bytes.
fn marked(byte: u8) -> Key {
    Zeroizing::new([byte; 32])
}

fn store() -> Connection {
    let conn = Connection::open_in_memory().unwrap();
    log::init(&conn).unwrap();
    log::ensure_collection(&conn, VAULT, "vault", NOW).unwrap();
    log::ensure_collection(&conn, BOARD, "kanban", NOW).unwrap();
    conn
}

fn raw_len(conn: &Connection, collection: &str) -> usize {
    conn.query_row("SELECT length(key) FROM db_sync_keys WHERE collection = ?1 AND epoch = 0", [collection], |r| r.get::<_, i64>(0)).unwrap() as usize
}

#[test]
fn a_vault_collections_key_is_kept_sealed_and_opens_only_with_the_vault_key() {
    let conn = store();
    let vault_key = marked(0x11);
    let keys = VaultKeys::new(&conn, Some(vault_key.clone()));
    assert!(keys.put(VAULT, 0, &marked(0xA7)));
    assert!(raw_len(&conn, VAULT) > 32, "what is stored is longer than a key: it is sealed");
    let stored: Vec<u8> = conn.query_row("SELECT key FROM db_sync_keys WHERE collection = ?1", [VAULT], |r| r.get(0)).unwrap();
    assert!(!stored.windows(32).any(|w| w == [0xA7u8; 32]), "the key is not in the row");
    assert_eq!(keys.get(VAULT, 0).as_deref(), Some(&[0xA7u8; 32]));
    assert_eq!(VaultKeys::new(&conn, Some(marked(0x22))).get(VAULT, 0), None, "another Vault key opens nothing");
    // The same sealed blob moved to another epoch or collection does not open.
    conn.execute("UPDATE db_sync_keys SET epoch = 1 WHERE collection = ?1", [VAULT]).unwrap();
    assert_eq!(keys.get(VAULT, 1), None, "a key sealed for one epoch is not the key of another");
}

#[test]
fn without_the_vault_key_a_vault_collections_key_is_neither_read_nor_written() {
    let conn = store();
    assert!(VaultKeys::new(&conn, Some(marked(0x11))).put(VAULT, 0, &marked(0xA7)));
    let locked = VaultKeys::new(&conn, None);
    assert_eq!(locked.get(VAULT, 0), None);
    assert!(!locked.put(VAULT, 1, &marked(0xB8)), "no key is made or kept while the Vault is locked");
    assert!(!super::keys::mint(&locked, VAULT, 2));
    // With the Vault key back, the key is the one there was.
    assert_eq!(VaultKeys::new(&conn, Some(marked(0x11))).get(VAULT, 0).as_deref(), Some(&[0xA7u8; 32]));
}

#[test]
fn the_kanbans_keys_are_kept_as_they_were_and_need_no_vault_key() {
    let conn = store();
    let locked = VaultKeys::new(&conn, None);
    assert!(locked.put(BOARD, 0, &marked(0xC9)));
    assert_eq!(raw_len(&conn, BOARD), 32);
    assert_eq!(locked.get(BOARD, 0).as_deref(), Some(&[0xC9u8; 32]));
    assert_eq!(SqlKeys(&conn).get(BOARD, 0).as_deref(), Some(&[0xC9u8; 32]));
}

#[test]
fn a_collection_not_yet_in_the_log_is_told_by_its_id() {
    // The first key of a collection is made before the collection is entered in the log.
    let conn = Connection::open_in_memory().unwrap();
    log::init(&conn).unwrap();
    let keys = VaultKeys::new(&conn, Some(marked(0x11)));
    assert!(keys.put(VAULT, 0, &marked(0xA7)));
    assert!(raw_len(&conn, VAULT) > 32);
    assert!(keys.put("board.new", 0, &marked(0xC9)));
    assert_eq!(raw_len(&conn, "board.new"), 32);
}

fn scan(path: &std::path::Path, needle: &[u8]) -> bool {
    std::fs::read(path).map(|bytes| bytes.windows(needle.len()).any(|w| w == needle)).unwrap_or(false)
}

/// The database file, its write-ahead log and its shared-memory file hold the clear key nowhere.
fn in_no_file(dir: &std::path::Path, needle: &[u8]) -> bool {
    ["keys.db", "keys.db-wal", "keys.db-shm"].iter().all(|name| !scan(&dir.join(name), needle))
}

#[test]
fn a_database_an_earlier_build_wrote_is_sealed_once_and_no_clear_key_is_left_in_any_file() {
    let dir = tempfile::tempdir().unwrap();
    let conn = Connection::open(dir.path().join("keys.db")).unwrap();
    conn.pragma_update(None, "journal_mode", "WAL").unwrap();
    log::init(&conn).unwrap();
    conn.execute("CREATE TABLE db_vault_sharing (vault_id TEXT)", []).unwrap();
    log::ensure_collection(&conn, VAULT, "vault", NOW).unwrap();
    log::ensure_collection(&conn, "vsync-ffffffffffffffffffffffffffffffff", "vault", NOW).unwrap();
    // What an earlier build left: a key in the clear, and one of a collection that was stopped and deleted (its page is free).
    let clear = [0xA7u8; 32];
    let gone = [0xB8u8; 32];
    conn.execute("INSERT INTO db_sync_keys (collection, epoch, key) VALUES (?1, 0, ?2)", rusqlite::params![VAULT, clear.as_slice()]).unwrap();
    conn.execute("INSERT INTO db_sync_keys (collection, epoch, key) VALUES ('vsync-ffffffffffffffffffffffffffffffff', 0, ?1)", rusqlite::params![gone.as_slice()]).unwrap();
    conn.execute("DELETE FROM db_sync_keys WHERE collection = 'vsync-ffffffffffffffffffffffffffffffff'", []).unwrap();
    assert!(!in_no_file(dir.path(), &clear), "the test starts from a key in the clear");
    assert!(!in_no_file(dir.path(), &gone), "and from a deleted key still on a free page or in the log");

    let vault_key = marked(0x11);
    clean_up_once(&conn, &vault_key).unwrap();

    assert!(raw_len(&conn, VAULT) > 32, "the key is sealed now");
    assert_eq!(VaultKeys::new(&conn, Some(vault_key.clone())).get(VAULT, 0).as_deref(), Some(&clear), "and opens with the Vault key");
    assert!(in_no_file(dir.path(), &clear), "no clear key in the file, the log or the shared-memory file");
    assert!(in_no_file(dir.path(), &gone), "a deleted key is not on a free page either");
    // Once: the second call leaves it as it is.
    let before: Vec<u8> = conn.query_row("SELECT key FROM db_sync_keys WHERE collection = ?1", [VAULT], |r| r.get(0)).unwrap();
    clean_up_once(&conn, &vault_key).unwrap();
    let after: Vec<u8> = conn.query_row("SELECT key FROM db_sync_keys WHERE collection = ?1", [VAULT], |r| r.get(0)).unwrap();
    assert_eq!(before, after);
    // A key written afterwards is sealed from the start, and never reaches a file in the clear.
    let keys = VaultKeys::new(&conn, Some(vault_key));
    assert!(keys.put(VAULT, 1, &marked(0xD4)));
    drop(keys);
    let _ = conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()));
    assert!(in_no_file(dir.path(), &[0xD4u8; 32]));
}

#[test]
fn a_database_that_never_held_a_shared_vault_is_left_untouched() {
    let conn = store();
    SqlKeys(&conn).put(VAULT, 0, &marked(0xA7));
    clean_up_once(&conn, &marked(0x11)).unwrap();
    assert_eq!(raw_len(&conn, VAULT), 32, "no sharing table: nothing was sealed and nothing was made");
    let made: bool = conn.query_row("SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE name = 'db_vault_sync_upgrades')", [], |r| r.get(0)).unwrap();
    assert!(!made);
}

#[test]
fn the_vault_keys_byte_seal_does_not_open_as_an_entrys_value() {
    let key = marked(0x11);
    let sealed = seal::seal_bytes(&key, "sync-key:c:0", b"secret").unwrap();
    assert_eq!(seal::open_bytes(&key, "sync-key:c:0", &sealed).as_deref().map(|v| v.as_slice()), Some(b"secret".as_slice()));
    assert!(seal::open_bytes(&key, "sync-key:c:1", &sealed).is_none());
    assert!(seal::open(&key, "sync-key:c:0", &sealed).is_err(), "not an entry's sealed value");
}
