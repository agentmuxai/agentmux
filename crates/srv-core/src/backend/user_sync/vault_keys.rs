// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! A Vault's collection keys at rest. The key of a Vault's collection is sealed under the Vault key (the one the OS keychain holds)
//! before it is written, for its collection and epoch, and is opened only while this run holds the Vault key. The Kanban's keys stay in
//! the shared store as they were.
//!
//! A database that an earlier build wrote has the keys of its Vault collections in the clear. [`clean_up_once`] seals them, then
//! makes sure the clear bytes are gone from the file, the write-ahead log and the free pages, once.

use rusqlite::{params, Connection, OptionalExtension};
use zeroize::Zeroizing;

use super::keys::{aside_blobs, KeyStore, SqlKeys};
use crate::backend::vault::seal::{self, Key};
use crate::backend::vault::{sharing, sync_capture};

/// The length of a key kept in the clear. A sealed one is longer (a format byte, a nonce and a tag more).
const CLEAR_LEN: usize = 32;
/// The mark that says the clean-up ran on this database.
const CLEAN_UP: &str = "collection-keys-sealed-1";

fn context(collection: &str, epoch: u32) -> String {
    format!("sync-key:{collection}:{epoch}")
}

/// Whether the keys of `collection` are kept sealed: it is a Vault's. A collection not yet in the log (its key is made first) is told
/// by its id, which only a Vault's sharing makes; a question that cannot be answered counts as a Vault's, so a key is never kept in
/// the clear by mistake.
fn is_vaults(conn: &Connection, collection: &str) -> bool {
    match conn.query_row("SELECT kind FROM db_sync_collections WHERE id = ?1", params![collection], |r| r.get::<_, String>(0)).optional() {
        Ok(Some(kind)) => kind == sync_capture::KIND,
        Ok(None) => collection.starts_with(sharing::COLLECTION_PREFIX),
        Err(_) => true,
    }
}

fn table_made(conn: &Connection, name: &str) -> bool {
    conn.query_row("SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1", params![name], |_| Ok(())).is_ok()
}

/// The keys of the collections in one store: a Vault's sealed under `vault_key`, any other kept as [`SqlKeys`] keeps it. With no
/// Vault key (this run has not read it), a Vault's key can neither be read nor written.
pub struct VaultKeys<'a> {
    conn: &'a Connection,
    vault_key: Option<Key>,
}

impl<'a> VaultKeys<'a> {
    pub fn new(conn: &'a Connection, vault_key: Option<Key>) -> Self {
        Self { conn, vault_key }
    }

    /// A Vault's key as stored: sealed under the Vault key, or still clear from before the clean-up ran on this database
    /// (it needs the Vault key).
    fn opened(&self, collection: &str, epoch: u32, blob: &[u8]) -> Option<Key> {
        if blob.len() == CLEAR_LEN {
            return array(blob);
        }
        array(&seal::open_bytes(self.vault_key.as_ref()?, &context(collection, epoch), blob)?)
    }
}

fn array(bytes: &[u8]) -> Option<Key> {
    let array: [u8; CLEAR_LEN] = bytes.try_into().ok()?;
    Some(Zeroizing::new(array))
}

impl KeyStore for VaultKeys<'_> {
    fn get(&self, collection: &str, epoch: u32) -> Option<Key> {
        if !is_vaults(self.conn, collection) {
            return SqlKeys(self.conn).get(collection, epoch);
        }
        let blob: Vec<u8> = self.conn.query_row("SELECT key FROM db_sync_keys WHERE collection = ?1 AND epoch = ?2", params![collection, epoch], |r| r.get(0)).optional().ok()??;
        self.opened(collection, epoch, &blob)
    }

    // A key set aside stays as it was stored, sealed for the same collection and epoch, so it moves without the Vault key.
    fn set_aside(&self, collection: &str, epoch: u32, removal: &str) {
        SqlKeys(self.conn).set_aside(collection, epoch, removal);
    }

    fn restore(&self, collection: &str, epoch: u32, removal: &str) {
        SqlKeys(self.conn).restore(collection, epoch, removal);
    }

    fn aside(&self, collection: &str) -> Vec<(u32, Key)> {
        if !is_vaults(self.conn, collection) {
            return SqlKeys(self.conn).aside(collection);
        }
        aside_blobs(self.conn, collection).into_iter().filter_map(|(epoch, blob)| Some((epoch, self.opened(collection, epoch, &blob)?))).collect()
    }

    fn keep_aside(&self, collection: &str, held: &[String]) {
        SqlKeys(self.conn).keep_aside(collection, held);
    }

    fn put(&self, collection: &str, epoch: u32, key: &Key) -> bool {
        if !is_vaults(self.conn, collection) {
            return SqlKeys(self.conn).put(collection, epoch, key);
        }
        let Some(vault_key) = &self.vault_key else { return false };
        let Ok(sealed) = seal::seal_bytes(vault_key, &context(collection, epoch), key.as_slice()) else { return false };
        self.conn.execute("INSERT OR IGNORE INTO db_sync_keys (collection, epoch, key) VALUES (?1, ?2, ?3)", params![collection, epoch, sealed]).is_ok()
    }

    fn epochs(&self, collection: &str) -> Vec<u32> {
        SqlKeys(self.conn).epochs(collection)
    }

    fn forget(&self, collection: &str, epoch: u32) {
        SqlKeys(self.conn).forget(collection, epoch);
    }
}

/// Runs `f` with the store overwriting what it deletes or replaces (`secure_delete`), and puts the setting back.
pub(crate) fn overwriting<R>(conn: &Connection, f: impl FnOnce() -> rusqlite::Result<R>) -> rusqlite::Result<R> {
    let before: i64 = conn.pragma_query_value(None, "secure_delete", |r| r.get(0)).unwrap_or(0);
    conn.pragma_update(None, "secure_delete", 1)?;
    let done = f();
    let _ = conn.pragma_update(None, "secure_delete", before);
    done
}

/// Empties the write-ahead log into the file and truncates it, so a page written before is not left in it. A checkpoint that another
/// connection blocks is an error, not a success: the clean-up is then not marked done and is tried again.
fn truncate_log(conn: &Connection) -> rusqlite::Result<()> {
    let busy: i64 = conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get(0))?;
    if busy != 0 {
        return Err(rusqlite::Error::SqliteFailure(rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_BUSY), Some("the write-ahead log could not be truncated".to_string())));
    }
    Ok(())
}

/// Seals every Vault collection key that is still kept in the clear, and returns how many there were.
fn seal_clear_keys(conn: &Connection, vault_key: &Key) -> rusqlite::Result<usize> {
    let mut sealed_n = 0;
    for table in ["db_sync_keys", "db_sync_keys_aside"] {
        if !table_made(conn, table) {
            continue;
        }
        let mut stmt = conn.prepare(&format!("SELECT collection, epoch, key FROM {table} WHERE length(key) = ?1"))?;
        let rows: Vec<(String, u32, Vec<u8>)> = stmt.query_map(params![CLEAR_LEN as i64], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<Result<_, _>>()?;
        for (collection, epoch, clear) in rows {
            if !is_vaults(conn, &collection) {
                continue;
            }
            let Ok(sealed) = seal::seal_bytes(vault_key, &context(&collection, epoch), &clear) else { continue };
            sealed_n += conn.execute(&format!("UPDATE {table} SET key = ?3 WHERE collection = ?1 AND epoch = ?2 AND key = ?4"), params![collection, epoch, sealed, clear])?;
        }
    }
    Ok(sealed_n)
}

/// On a database that has held a shared Vault, once: seals the keys an earlier build kept in the clear, then rewrites the file so that
/// no clear key is left in it, in the write-ahead log or on a free page (the deletes of earlier keys left theirs there). A database that
/// never held one is not touched. Needs the Vault key, and is tried again at the next step until it has run.
pub fn clean_up_once(conn: &Connection, vault_key: &Key) -> rusqlite::Result<()> {
    if !table_made(conn, "db_sync_keys") || !table_made(conn, "db_vault_sharing") {
        return Ok(());
    }
    conn.execute("CREATE TABLE IF NOT EXISTS db_vault_sync_upgrades (name TEXT PRIMARY KEY)", [])?;
    if conn.query_row("SELECT 1 FROM db_vault_sync_upgrades WHERE name = ?1", params![CLEAN_UP], |_| Ok(())).optional()?.is_some() {
        return Ok(());
    }
    overwriting(conn, || {
        seal_clear_keys(conn, vault_key)?;
        truncate_log(conn)?;
        conn.execute_batch("VACUUM")?;
        truncate_log(conn)?;
        conn.execute("INSERT OR IGNORE INTO db_vault_sync_upgrades (name) VALUES (?1)", params![CLEAN_UP])?;
        Ok(())
    })
}
