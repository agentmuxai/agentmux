// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! The rows of the requests for sensitive operations (`backend::sensitive_requests`, which holds the rules and
//! what a row means). Here: the table, and the few statements it needs.
//!
//! A row changes only by [`replace`], one statement that names the state and the revision it was read at. When
//! two callers answer a request at the same instant, one of them changes a row and the other changes none.
//!
//! The functions take a connection, not a [`Store`](super::store::Store): the same rows also live in a private
//! in-memory database when a request can't be sealed for the disk.

use rusqlite::{params, Connection, OptionalExtension, Row};

use super::StoreError;

/// The table, created on every open of `objects.db`, with no schema version bump (see `work_claims::SCHEMA`):
/// an older AgentMux doesn't know it and leaves it alone.
pub(crate) const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS db_approvals (
        id            TEXT PRIMARY KEY,
        op            TEXT NOT NULL,
        op_version    INTEGER NOT NULL,
        subject       BLOB,
        digest        TEXT NOT NULL,
        card          TEXT NOT NULL,
        requester_uid TEXT NOT NULL,
        requester     TEXT NOT NULL,
        also_asked    TEXT NOT NULL DEFAULT '[]',
        reason        TEXT NOT NULL DEFAULT '',
        state         TEXT NOT NULL,
        rev           INTEGER NOT NULL,
        made_by       TEXT NOT NULL,
        decided_by    TEXT,
        deny_reason   TEXT NOT NULL DEFAULT '',
        created       INTEGER NOT NULL,
        decided       INTEGER,
        opened        INTEGER,
        deadline      INTEGER,
        ended         INTEGER,
        restarts      INTEGER NOT NULL DEFAULT 0,
        to_tell       TEXT NOT NULL DEFAULT '[]',
        listed        INTEGER NOT NULL DEFAULT 1
    );
    CREATE INDEX IF NOT EXISTS idx_approvals_listed ON db_approvals(listed, created);";

const COLS: &str = "id, op, op_version, subject, digest, card, requester_uid, requester, also_asked, reason, state, rev, made_by, \
                    decided_by, deny_reason, created, decided, opened, deadline, ended, restarts, to_tell, listed";

/// One row. `also_asked` and `to_tell` are JSON lists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalRow {
    pub id: String,
    pub op: String,
    /// Goes up when the meaning of the operation's subject changes.
    pub op_version: i64,
    /// What the operation is asked for: sealed on disk, plain in the in-memory database, gone once the request ended.
    pub subject: Option<Vec<u8>>,
    pub digest: String,
    /// What the person is shown.
    pub card: String,
    pub requester_uid: String,
    pub requester: String,
    pub also_asked: String,
    pub reason: String,
    pub state: String,
    /// One more with every change.
    pub rev: i64,
    /// The install and the AgentMux version that filed it.
    pub made_by: String,
    pub decided_by: Option<String>,
    pub deny_reason: String,
    pub created: i64,
    pub decided: Option<i64>,
    /// When its countdown began, and when it ends.
    pub opened: Option<i64>,
    pub deadline: Option<i64>,
    pub ended: Option<i64>,
    pub restarts: i64,
    /// The agents that still have to be told how it ended.
    pub to_tell: String,
    /// Still answerable to the agents that asked.
    pub listed: bool,
}

fn row(r: &Row) -> rusqlite::Result<ApprovalRow> {
    Ok(ApprovalRow {
        id: r.get("id")?,
        op: r.get("op")?,
        op_version: r.get("op_version")?,
        subject: r.get("subject")?,
        digest: r.get("digest")?,
        card: r.get("card")?,
        requester_uid: r.get("requester_uid")?,
        requester: r.get("requester")?,
        also_asked: r.get("also_asked")?,
        reason: r.get("reason")?,
        state: r.get("state")?,
        rev: r.get("rev")?,
        made_by: r.get("made_by")?,
        decided_by: r.get("decided_by")?,
        deny_reason: r.get("deny_reason")?,
        created: r.get("created")?,
        decided: r.get("decided")?,
        opened: r.get("opened")?,
        deadline: r.get("deadline")?,
        ended: r.get("ended")?,
        restarts: r.get("restarts")?,
        to_tell: r.get("to_tell")?,
        listed: r.get("listed")?,
    })
}

pub fn insert(conn: &Connection, r: &ApprovalRow) -> Result<(), StoreError> {
    conn.execute(
        &format!("INSERT INTO db_approvals ({COLS}) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23)"),
        params![
            r.id,
            r.op,
            r.op_version,
            r.subject,
            r.digest,
            r.card,
            r.requester_uid,
            r.requester,
            r.also_asked,
            r.reason,
            r.state,
            r.rev,
            r.made_by,
            r.decided_by,
            r.deny_reason,
            r.created,
            r.decided,
            r.opened,
            r.deadline,
            r.ended,
            r.restarts,
            r.to_tell,
            r.listed
        ],
    )?;
    Ok(())
}

/// A request that has not ended, whatever else its row says.
const OPEN: &str = "(ended IS NULL OR state IN ('asked', 'pending', 'running'))";

/// One request that is still answerable.
pub fn get(conn: &Connection, id: &str) -> Result<Option<ApprovalRow>, StoreError> {
    Ok(conn.query_row(&format!("SELECT {COLS} FROM db_approvals WHERE id = ?1 AND (listed = 1 OR {OPEN})"), params![id], row).optional()?)
}

/// The requests that are still answerable, the oldest first.
pub fn listed(conn: &Connection) -> Result<Vec<ApprovalRow>, StoreError> {
    rows(conn, &format!("listed = 1 OR {OPEN}"))
}

/// The requests that have not ended, the oldest first.
pub fn open(conn: &Connection) -> Result<Vec<ApprovalRow>, StoreError> {
    rows(conn, OPEN)
}

/// The ended requests whose agents still have to be told.
pub fn untold(conn: &Connection) -> Result<Vec<ApprovalRow>, StoreError> {
    rows(conn, "to_tell <> '[]'")
}

fn rows(conn: &Connection, filter: &str) -> Result<Vec<ApprovalRow>, StoreError> {
    let mut stmt = conn.prepare(&format!("SELECT {COLS} FROM db_approvals WHERE {filter} ORDER BY created, rowid"))?;
    let found = stmt.query_map([], row)?.collect::<Result<Vec<_>, _>>()?;
    Ok(found)
}

/// Write `next` over the row `was`, if the row is still at the state and revision of `was`. False when it isn't:
/// somebody else changed it first. What was filed (operation, digest, card, reason, who made it) never changes.
pub fn replace(conn: &Connection, was: &ApprovalRow, next: &ApprovalRow) -> Result<bool, StoreError> {
    let changed = conn.execute(
        "UPDATE db_approvals
            SET subject = ?1, requester_uid = ?2, requester = ?3, also_asked = ?4, state = ?5, rev = ?6, decided_by = ?7,
                deny_reason = ?8, decided = ?9, opened = ?10, deadline = ?11, ended = ?12, restarts = ?13, to_tell = ?14, listed = ?15
          WHERE id = ?16 AND state = ?17 AND rev = ?18",
        params![
            next.subject,
            next.requester_uid,
            next.requester,
            next.also_asked,
            next.state,
            next.rev,
            next.decided_by,
            next.deny_reason,
            next.decided,
            next.opened,
            next.deadline,
            next.ended,
            next.restarts,
            next.to_tell,
            next.listed,
            was.id,
            was.state,
            was.rev
        ],
    )?;
    Ok(changed == 1)
}

/// Replace who still has to be told about `id`, if the list is still `was`.
pub fn set_to_tell(conn: &Connection, id: &str, was: &str, next: &str) -> Result<bool, StoreError> {
    Ok(conn.execute("UPDATE db_approvals SET to_tell = ?1 WHERE id = ?2 AND to_tell = ?3", params![next, id, was])? == 1)
}

/// Take the requests that ended at or before `unlist_before` off the list, and delete those that ended at or
/// before `delete_before`. What was asked, and why, leaves the row with the list: nothing reads it after that, and the
/// audit log is the record.
pub fn prune(conn: &Connection, unlist_before: i64, delete_before: i64) -> Result<(), StoreError> {
    conn.execute(&format!("DELETE FROM db_approvals WHERE ended <= ?1 AND NOT {OPEN}"), params![delete_before])?;
    conn.execute(
        &format!(
            "UPDATE db_approvals SET listed = 0, subject = NULL, card = '', reason = '', digest = ''
              WHERE (listed = 1 OR card <> '' OR reason <> '' OR digest <> '') AND ended <= ?1 AND NOT {OPEN}"
        ),
        params![unlist_before],
    )?;
    Ok(())
}

#[cfg(test)]
thread_local! {
    /// The `synchronous` setting that [`with_full_sync`] last wrote under, on this thread.
    pub(crate) static SYNC_AT_LAST_START: std::cell::Cell<Option<i64>> = const { std::cell::Cell::new(None) };
}

/// Run `write` with every commit flushed to the disk before it returns. The database's usual setting can lose the
/// last commits in a power cut, and a start that was lost would be made a second time. An error means the setting
/// didn't take or the write failed: then nothing was started.
pub fn with_full_sync<T>(conn: &Connection, write: impl FnOnce() -> Result<T, StoreError>) -> Result<T, StoreError> {
    const FULL: i64 = 2;
    let read = |name: &str| conn.query_row(&format!("PRAGMA {name}"), [], |r| r.get::<_, i64>(0));
    let (sync, fullfsync) = (read("synchronous")?, read("fullfsync")?);
    // `fullfsync` matters on macOS only, where an ordinary flush stops at the drive's own cache.
    let written = conn.execute_batch("PRAGMA synchronous=FULL; PRAGMA fullfsync=ON;").and_then(|()| read("synchronous")).map_err(StoreError::from).and_then(|now| {
        #[cfg(test)]
        SYNC_AT_LAST_START.set(Some(now));
        if now < FULL {
            return Err(StoreError::Conflict("the database can't be told to flush a write to the disk".to_string()));
        }
        write()
    });
    if let Err(e) = conn.execute_batch(&format!("PRAGMA synchronous={sync}; PRAGMA fullfsync={fullfsync};")) {
        // Slower writes from here on, never less safe ones.
        tracing::warn!(error = %e, "approvals: the usual sync setting did not come back");
    }
    written
}
