// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! What a Vault's collection in this machine's sync log holds now, as the records a cloud copy takes: its entries, site
//! grants and tags, deletions among them. Activity lines stay here.

use rusqlite::{params, Connection};
use zeroize::Zeroizing;

use super::push::Item;
use super::record::Content;
use crate::backend::user_sync::log;
use crate::backend::user_sync::seal::{self, KeyRing};
use crate::backend::vault::sync_adapter::Kind;
use crate::backend::vault::sync_seal::Version;

/// One record as it is now.
pub struct Local {
    pub id: String,
    pub version: Version,
    pub base: Option<Version>,
    pub seq: u64,
    /// Nothing for a deletion.
    pub body: Option<Zeroizing<Vec<u8>>>,
    /// The other versions of it this machine has had.
    pub had: Vec<Version>,
}

impl Local {
    pub fn item(&self) -> Item<'_> {
        let content = match &self.body {
            Some(body) => Content::Body(body),
            None => Content::Tombstone,
        };
        Item { id: &self.id, version: &self.version, base: self.base.as_ref(), seq: self.seq, content }
    }
}

fn db(e: rusqlite::Error) -> String {
    format!("the Vault's log: {e}")
}

fn ids(conn: &Connection, collection: &str) -> rusqlite::Result<Vec<String>> {
    let mut stmt = conn.prepare("SELECT record FROM db_sync_state WHERE collection = ?1 ORDER BY record")?;
    let rows = stmt.query_map(params![collection], |r| r.get(0))?;
    rows.collect()
}

/// Every version of `record` the log names, as one it holds or as one another replaced, leaving out those set aside for
/// their date.
fn versions(conn: &Connection, collection: &str, record: &str) -> rusqlite::Result<Vec<Version>> {
    let mut stmt = conn.prepare(
        "WITH held AS (SELECT * FROM db_sync_log l WHERE collection = ?1 AND record = ?2 \
         AND NOT EXISTS (SELECT 1 FROM db_sync_aside a WHERE a.collection = l.collection AND a.origin = l.origin AND a.seq = l.seq)) \
         SELECT wall_ms, counter, machine FROM held UNION SELECT base_wall, base_counter, base_machine FROM held WHERE base_wall IS NOT NULL",
    )?;
    let rows = stmt.query_map(params![collection, record], |r| {
        Ok(Version::new(r.get(0)?, r.get(1)?, &r.get::<_, String>(2)?))
    })?;
    rows.collect()
}

/// Every record of `collection` but its activity lines, opened with `ring`. One that does not open is an error: a copy is
/// not built out of a part of a Vault.
pub fn records(conn: &Connection, ring: &KeyRing, collection: &str) -> Result<Vec<Local>, String> {
    let mut out = Vec::new();
    for id in ids(conn, collection).map_err(db)? {
        if Kind::of(&id) == Kind::Activity {
            continue;
        }
        let Some(record) = log::current(conn, collection, &id).map_err(db)? else { continue };
        let header = &record.header;
        let body = match header.tombstone {
            true => None,
            false => Some(seal::open(ring, header, &record.body).map_err(|e| format!("a record of this Vault does not open: {e:?}"))?),
        };
        let version = Version::new(header.version.wall_ms, header.version.counter, &header.version.machine);
        let base = header.base.as_ref().map(|base| Version::new(base.wall_ms, base.counter, &base.machine));
        let had = versions(conn, collection, &id).map_err(db)?.into_iter().filter(|v| *v != version).collect();
        out.push(Local { id, version, base, seq: header.seq, body, had });
    }
    Ok(out)
}
