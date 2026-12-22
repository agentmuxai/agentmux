// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! A collection this machine's person chose to stop receiving here (the Vault's **Stop syncing on this machine**,
//! docs/specs/SPEC_VAULT_SYNC_WITH_CONSENT_2026_11_21.md 2.4). The mark is this machine's own and never travels: while it
//! stands, this machine does not ask to join that collection again, whoever still holds it. Turning sharing back on for
//! it here is the person's act, and clears it.

use rusqlite::{params, Connection};

/// The table, created by `log::init` with the log's.
pub(crate) const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS db_sync_declined (
        collection  TEXT PRIMARY KEY,
        declined_at INTEGER NOT NULL
    );";

/// Marks `collection` declined on this machine, at `now_ms`. Declining twice keeps the first time.
pub fn decline(conn: &Connection, collection: &str, now_ms: i64) -> rusqlite::Result<()> {
    conn.execute("INSERT OR IGNORE INTO db_sync_declined (collection, declined_at) VALUES (?1, ?2)", params![collection, now_ms])?;
    Ok(())
}

/// Whether this machine declined `collection`.
pub fn is_declined(conn: &Connection, collection: &str) -> rusqlite::Result<bool> {
    conn.query_row("SELECT EXISTS (SELECT 1 FROM db_sync_declined WHERE collection = ?1)", params![collection], |r| r.get(0))
}

/// Takes the mark off, because the person chose to receive `collection` here again.
pub fn clear(conn: &Connection, collection: &str) -> rusqlite::Result<()> {
    conn.execute("DELETE FROM db_sync_declined WHERE collection = ?1", params![collection])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        crate::backend::user_sync::log::init(&conn).unwrap();
        conn
    }

    #[test]
    fn a_declined_collection_stays_declined_until_the_person_receives_it_again() {
        let conn = store();
        assert!(!is_declined(&conn, "vault.1").unwrap());
        decline(&conn, "vault.1", 100).unwrap();
        decline(&conn, "vault.1", 900).unwrap();
        assert!(is_declined(&conn, "vault.1").unwrap());
        assert!(!is_declined(&conn, "vault.2").unwrap(), "the mark is per collection");
        let at: i64 = conn.query_row("SELECT declined_at FROM db_sync_declined WHERE collection = 'vault.1'", [], |r| r.get(0)).unwrap();
        assert_eq!(at, 100, "declining again keeps the first time");
        clear(&conn, "vault.1").unwrap();
        assert!(!is_declined(&conn, "vault.1").unwrap());
    }
}
