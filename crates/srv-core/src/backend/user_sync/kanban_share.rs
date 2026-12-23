// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! Which boards this machine shares, and the numbers each member files under (SPEC_SHARED_KANBAN_ACROSS_MACHINES
//! §3.2). A board is shared only when the person switched it on, under a collection id made at random: every machine
//! has a board called Main, so a board's own id says nothing about whose it is.
//!
//! Numbers are unique on a board because each member files from a block of its own. The founder owns the board's
//! counter and takes a block out of it for each other member, so an AgentMux here that knows nothing of sharing
//! numbers past the block too.

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

use super::kanban::write_if_changed;
use super::log::{self, Signer, SyncError};
use super::seal::{self, KeyRing};

/// The numbers a member is given at a time.
pub const BLOCK: i64 = 50;
/// A member is given its next block when it has fewer than this left.
pub const REFILL_UNDER: i64 = 10;

/// All `IF NOT EXISTS`, with no schema version: an older AgentMux never reads them. Cards of other machines are kept
/// in `db_sync_kanban_remote` and never in the task queue, where an older build could claim one.
pub(super) const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS db_sync_kanban_boards (
        board_id   TEXT PRIMARY KEY,
        collection TEXT NOT NULL UNIQUE,
        founder    TEXT NOT NULL,
        sharing    INTEGER NOT NULL DEFAULT 1
    );
    CREATE TABLE IF NOT EXISTS db_sync_kanban_remote (
        work_id TEXT PRIMARY KEY,
        board   TEXT NOT NULL,
        home    TEXT NOT NULL DEFAULT '',
        fields  TEXT NOT NULL
    );
    CREATE TABLE IF NOT EXISTS db_sync_kanban_applied (
        collection TEXT NOT NULL,
        record     TEXT NOT NULL,
        origin     TEXT NOT NULL,
        seq        INTEGER NOT NULL,
        PRIMARY KEY (collection, record)
    );
    CREATE TABLE IF NOT EXISTS db_sync_kanban_dropped (
        collection TEXT PRIMARY KEY,
        n          INTEGER NOT NULL
    );
    CREATE TABLE IF NOT EXISTS db_sync_kanban_event (id INTEGER PRIMARY KEY);";

/// A board this machine is sharing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shared {
    pub board_id: String,
    pub collection: String,
    /// The machine that switched it on first: the owner of its numbers.
    pub founder: String,
}

/// The boards whose sharing is on.
pub fn shared(conn: &Connection) -> rusqlite::Result<Vec<Shared>> {
    let mut stmt = conn.prepare("SELECT board_id, collection, founder FROM db_sync_kanban_boards WHERE sharing = 1 ORDER BY board_id")?;
    let rows = stmt.query_map([], |r| Ok(Shared { board_id: r.get(0)?, collection: r.get(1)?, founder: r.get(2)? }))?;
    rows.collect()
}

/// Notes that `board_id` is shared as `collection`, founded by `founder`, or switches it on again. History already
/// there is read again by the next capture, which writes only what the collection does not hold.
pub fn share(conn: &Connection, board_id: &str, collection: &str, founder: &str) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO db_sync_kanban_boards (board_id, collection, founder, sharing) VALUES (?1, ?2, ?3, 1)
         ON CONFLICT(board_id) DO UPDATE SET sharing = 1",
        params![board_id, collection, founder],
    )?;
    conn.execute("DELETE FROM db_sync_kanban_mark WHERE name = 'events'", [])?;
    conn.execute("DELETE FROM db_sync_kanban_seen WHERE board = ?1 AND work_id IN (SELECT id FROM db_work_queue)", params![board_id])?;
    Ok(())
}

/// Switches a board's sharing off. Every card stays, here and on the other machines.
pub fn stop(conn: &Connection, board_id: &str) -> rusqlite::Result<()> {
    conn.execute("UPDATE db_sync_kanban_boards SET sharing = 0 WHERE board_id = ?1", params![board_id])?;
    Ok(())
}

/// The founder of the board a collection holds, shared now or not.
pub(super) fn founder_of(conn: &Connection, collection: &str) -> rusqlite::Result<Option<String>> {
    conn.query_row("SELECT founder FROM db_sync_kanban_boards WHERE collection = ?1", params![collection], |r| r.get(0)).optional()
}

/// Counts a record that was not taken. Never fails the step it is part of.
pub(super) fn count_dropped(conn: &Connection, collection: &str) {
    let counted = conn.execute(
        "INSERT INTO db_sync_kanban_dropped (collection, n) VALUES (?1, 1) ON CONFLICT(collection) DO UPDATE SET n = n + 1",
        params![collection],
    );
    tracing::warn!(collection, counted = counted.is_ok(), "kanban sync: a record was not taken: its writer may not change that");
}

/// How many records of a collection were not taken.
pub fn dropped(conn: &Connection, collection: &str) -> rusqlite::Result<i64> {
    let n = conn.query_row("SELECT n FROM db_sync_kanban_dropped WHERE collection = ?1", params![collection], |r| r.get(0)).optional()?;
    Ok(n.unwrap_or(0))
}

/// What a record of the collection says now, opened. None for no record, a deleted one, or one that will not open.
pub(super) fn value_of(conn: &Connection, ring: &KeyRing, collection: &str, record: &str) -> rusqlite::Result<Option<Value>> {
    let Some(rec) = log::current(conn, collection, record)? else { return Ok(None) };
    if rec.header.tombstone {
        return Ok(None);
    }
    Ok(seal::open(ring, &rec.header, &rec.body).ok().and_then(|plain| serde_json::from_slice(&plain).ok()))
}

/// The end (one past the last number) of the block `machine` was last given.
fn block_end(conn: &Connection, ring: &KeyRing, collection: &str, machine: &str) -> rusqlite::Result<Option<i64>> {
    Ok(value_of(conn, ring, collection, &format!("block.{machine}"))?.and_then(|v| v.get("end").and_then(Value::as_i64)))
}

/// The highest number a card of `machine` has on this board.
fn highest_of(conn: &Connection, board_id: &str, machine: &str) -> rusqlite::Result<i64> {
    let mut stmt = conn.prepare("SELECT fields FROM db_sync_kanban_remote WHERE board = ?1 AND home = ?2")?;
    let rows = stmt.query_map(params![board_id, machine], |r| r.get::<_, String>(0))?;
    let mut highest = 0;
    for fields in rows {
        let fields: Value = serde_json::from_str(&fields?).unwrap_or(Value::Null);
        highest = highest.max(fields.get("num").and_then(Value::as_i64).unwrap_or(0));
    }
    Ok(highest)
}

/// The founder gives each of `members` a block when it has none, or has fewer than [`REFILL_UNDER`] numbers left, and
/// records the board's name. Nothing on a machine that did not found the board.
pub fn give_blocks(conn: &Connection, signer: &mut Signer, ring: &KeyRing, board: &Shared, members: &[String], now_ms: i64) -> Result<usize, SyncError> {
    if board.founder != signer.machine {
        return Ok(0);
    }
    let name: Option<String> = conn.query_row("SELECT name FROM db_boards WHERE id = ?1", params![board.board_id], |r| r.get(0)).optional()?;
    let Some(name) = name else { return Ok(0) };
    write_if_changed(conn, signer, ring, &board.collection, "board", &json!({ "id": board.board_id, "name": name }), now_ms)?;
    let mut given = 0;
    for machine in members.iter().filter(|m| m.as_str() != signer.machine) {
        if let Some(end) = block_end(conn, ring, &board.collection, machine)? {
            if end - 1 - highest_of(conn, &board.board_id, machine)? >= REFILL_UNDER {
                continue;
            }
        }
        // Taken out of the counter and written down together, so a number is never given twice.
        let tx = conn.unchecked_transaction()?;
        let first: i64 = tx.query_row(
            "UPDATE db_boards SET next_num = next_num + ?2 WHERE id = ?1 RETURNING next_num - ?2",
            params![board.board_id, BLOCK],
            |r| r.get(0),
        )?;
        tx.commit()?;
        write_if_changed(conn, signer, ring, &board.collection, &format!("block.{machine}"), &json!({ "first": first, "end": first + BLOCK }), now_ms)?;
        given += 1;
    }
    Ok(given)
}
