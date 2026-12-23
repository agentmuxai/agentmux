// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! Which collections this machine serves to other machines. An unserved one is kept and written into like any other,
//! and to every other machine it is as if it were not here: the transport leaves it out of what an incoming op can see,
//! and the sync loop starts no round for it. A collection is marked as being in AgentMux Cloud in its `tier`.

use std::collections::BTreeSet;

use rusqlite::{params, Connection, OptionalExtension};

const CLOUD: &str = "cloud";
const LOCAL: &str = "local";

/// Gives a database made before the column its column. The collections it holds were all served, so they stay so.
pub(crate) fn upgrade(conn: &Connection) -> rusqlite::Result<()> {
    let has: bool = conn.query_row("SELECT EXISTS (SELECT 1 FROM pragma_table_info('db_sync_collections') WHERE name = 'served')", [], |r| r.get(0))?;
    if !has {
        conn.execute("ALTER TABLE db_sync_collections ADD COLUMN served INTEGER NOT NULL DEFAULT 1", [])?;
    }
    Ok(())
}

pub fn set(conn: &Connection, collection: &str, served: bool) -> rusqlite::Result<()> {
    conn.execute("UPDATE db_sync_collections SET served = ?2 WHERE id = ?1", params![collection, served]).map(|_| ())
}

/// Whether `collection` is served. One this machine does not hold is not.
pub fn is(conn: &Connection, collection: &str) -> rusqlite::Result<bool> {
    let served = conn.query_row("SELECT served FROM db_sync_collections WHERE id = ?1", params![collection], |r| r.get(0)).optional()?;
    Ok(served.unwrap_or(false))
}

/// The collections held here that are served to no machine.
pub fn unserved(conn: &Connection) -> rusqlite::Result<BTreeSet<String>> {
    let mut stmt = conn.prepare("SELECT id FROM db_sync_collections WHERE served = 0")?;
    let rows = stmt.query_map([], |r| r.get(0))?;
    rows.collect()
}

pub fn set_cloud(conn: &Connection, collection: &str, cloud: bool) -> rusqlite::Result<()> {
    let tier = if cloud { CLOUD } else { LOCAL };
    conn.execute("UPDATE db_sync_collections SET tier = ?2 WHERE id = ?1", params![collection, tier]).map(|_| ())
}

pub fn is_cloud(conn: &Connection, collection: &str) -> rusqlite::Result<bool> {
    let tier: Option<String> = conn.query_row("SELECT tier FROM db_sync_collections WHERE id = ?1", params![collection], |r| r.get(0)).optional()?;
    Ok(tier.as_deref() == Some(CLOUD))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::user_sync::log;

    #[test]
    fn a_database_from_before_the_column_serves_what_it_held() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE db_sync_collections (id TEXT PRIMARY KEY, kind TEXT NOT NULL, epoch INTEGER NOT NULL DEFAULT 0, tier TEXT NOT NULL DEFAULT 'local', created_at INTEGER NOT NULL DEFAULT 0); INSERT INTO db_sync_collections (id, kind) VALUES ('old', 'vault');").unwrap();
        log::init(&conn).unwrap();
        log::init(&conn).unwrap();
        assert!(is(&conn, "old").unwrap());
        assert!(unserved(&conn).unwrap().is_empty());
    }

    #[test]
    fn served_and_cloud_are_kept_apart() {
        let conn = Connection::open_in_memory().unwrap();
        log::init(&conn).unwrap();
        log::ensure_collection(&conn, "a", "vault", 1).unwrap();
        assert!(is(&conn, "a").unwrap() && !is_cloud(&conn, "a").unwrap());
        set(&conn, "a", false).unwrap();
        set_cloud(&conn, "a", true).unwrap();
        assert!(!is(&conn, "a").unwrap() && is_cloud(&conn, "a").unwrap());
        assert_eq!(unserved(&conn).unwrap(), BTreeSet::from(["a".to_string()]));
        log::ensure_collection(&conn, "a", "vault", 2).unwrap();
        assert!(!is(&conn, "a").unwrap(), "taking it again does not serve it");
        assert!(!is(&conn, "none").unwrap());
    }
}
