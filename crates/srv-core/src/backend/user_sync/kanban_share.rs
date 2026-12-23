// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! Which boards this machine shares, and the numbers each member files under (SPEC_SHARED_KANBAN_ACROSS_MACHINES
//! §3.2). A board is shared only when the person switched it on, under a collection id made at random: every machine
//! has a board called Main, so a board's own id says nothing about whose it is.
//!
//! Numbers are unique on a board because each computer files from a range of its own: the founder from 1, and each one
//! that joins from the range the founder gives it. So no number is given twice however long the founder is away, none
//! is ever renamed, and an AgentMux that knows nothing of sharing stays in the range too: its counter is in it.

use std::collections::BTreeMap;

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

use super::declined;
use super::kanban::{self, write_if_changed, KIND};
use super::log::{self, Signer, SyncError};
use super::members::{Change, Entry, Policy};
use super::ops::{self, Ctx, OpError};
use super::seal::{self, KeyRing};
use crate::backend::vault::sharing::{clean_label, me, Offer};

/// How a shared board's collection is named. The rest is made at random, so two machines' boards never share one.
pub const PREFIX: &str = "kanban.";

/// How many numbers a range holds: the n-th computer to join files from `n * RANGE + 1`.
pub const RANGE: i64 = 1_000_000;

/// All `IF NOT EXISTS`, with no schema version: an older AgentMux never reads them. Cards of other machines are kept
/// in `db_sync_kanban_remote` and never in the task queue, where an older build could claim one.
pub(super) const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS db_sync_kanban_boards (
        board_id    TEXT PRIMARY KEY,
        collection  TEXT NOT NULL UNIQUE,
        founder     TEXT NOT NULL,
        sharing     INTEGER NOT NULL DEFAULT 1,
        switched_by TEXT
    );
    CREATE TABLE IF NOT EXISTS db_sync_kanban_ranges (
        collection TEXT NOT NULL,
        machine    TEXT NOT NULL,
        slot       INTEGER NOT NULL,
        PRIMARY KEY (collection, machine),
        UNIQUE (collection, slot)
    );
    CREATE TABLE IF NOT EXISTS db_sync_kanban_remote (
        work_id    TEXT PRIMARY KEY,
        board      TEXT NOT NULL,
        home       TEXT NOT NULL DEFAULT '',
        fields     TEXT NOT NULL,
        updated_at INTEGER NOT NULL DEFAULT 0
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

/// Notes that `board_id` is shared as `collection`, founded by `founder`, or switches it on again. `by` is who switched
/// it on here: an agent's name, empty for the person, none when this computer joined it. History already there is read
/// again by the next capture, which writes only what the collection does not hold.
pub fn share(conn: &Connection, board_id: &str, collection: &str, founder: &str, by: Option<&str>) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO db_sync_kanban_boards (board_id, collection, founder, sharing, switched_by) VALUES (?1, ?2, ?3, 1, ?4)
         ON CONFLICT(board_id) DO UPDATE SET sharing = 1, switched_by = excluded.switched_by",
        params![board_id, collection, founder, by],
    )?;
    conn.execute("DELETE FROM db_sync_kanban_mark WHERE name = 'events.' || ?1", params![board_id])?;
    conn.execute("DELETE FROM db_sync_kanban_seen WHERE board = ?1 AND work_id IN (SELECT id FROM db_work_queue)", params![board_id])?;
    Ok(())
}

/// Switches a board's sharing off, noting who did. Every card stays, here and on the other machines. True when it was
/// on.
pub fn stop(conn: &Connection, board_id: &str, by: &str) -> rusqlite::Result<bool> {
    let n = conn.execute("UPDATE db_sync_kanban_boards SET sharing = 0, switched_by = ?2 WHERE board_id = ?1 AND sharing = 1", params![board_id, by])?;
    Ok(n > 0)
}

/// Whether a board is shared now.
pub fn is_shared(conn: &Connection, board_id: &str) -> rusqlite::Result<bool> {
    if !any(conn) {
        return Ok(false);
    }
    conn.query_row("SELECT EXISTS (SELECT 1 FROM db_sync_kanban_boards WHERE board_id = ?1 AND sharing = 1)", params![board_id], |r| r.get(0))
}

/// A board that is or was shared, whether it is now, and who switched it last (see [`share`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Switched {
    pub board: Shared,
    pub on: bool,
    pub by: Option<String>,
}

/// Every board this computer shares or shared.
pub fn switched(conn: &Connection) -> rusqlite::Result<Vec<Switched>> {
    let mut stmt = conn.prepare("SELECT board_id, collection, founder, sharing, switched_by FROM db_sync_kanban_boards ORDER BY board_id")?;
    let rows = stmt.query_map([], |r| {
        let board = Shared { board_id: r.get(0)?, collection: r.get(1)?, founder: r.get(2)? };
        Ok(Switched { board, on: r.get::<_, i64>(3)? != 0, by: r.get(4)? })
    })?;
    rows.collect()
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

/// The founder gives each of `members` its range of numbers, once, and records the board's name. Nothing on a machine
/// that did not found the board. Returns how many ranges were newly recorded.
pub fn give_ranges(conn: &Connection, signer: &mut Signer, ring: &KeyRing, board: &Shared, members: &[String], now_ms: i64) -> Result<usize, SyncError> {
    if board.founder != signer.machine {
        return Ok(0);
    }
    let name: Option<String> = conn.query_row("SELECT name FROM db_boards WHERE id = ?1", params![board.board_id], |r| r.get(0)).optional()?;
    let Some(name) = name else { return Ok(0) };
    write_if_changed(conn, signer, ring, &board.collection, "board", &json!({ "id": board.board_id, "name": name }), now_ms)?;
    let mut given = 0;
    for machine in members.iter().filter(|m| m.as_str() != signer.machine) {
        // The slot is noted before the record is written, so a range is never given to two computers.
        conn.execute(
            "INSERT OR IGNORE INTO db_sync_kanban_ranges (collection, machine, slot)
             SELECT ?1, ?2, COALESCE(MAX(slot), 0) + 1 FROM db_sync_kanban_ranges WHERE collection = ?1",
            params![board.collection, machine],
        )?;
        let slot: i64 =
            conn.query_row("SELECT slot FROM db_sync_kanban_ranges WHERE collection = ?1 AND machine = ?2", params![board.collection, machine], |r| r.get(0))?;
        let range = json!({ "first": slot * RANGE + 1 });
        if write_if_changed(conn, signer, ring, &board.collection, &format!("range.{machine}"), &range, now_ms)? {
            given += 1;
        }
    }
    Ok(given)
}

/// Whether this store has ever shared or joined a board: the tables are made only then.
pub fn any(conn: &Connection) -> bool {
    conn.query_row("SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'db_sync_kanban_boards')", [], |r| r.get(0)).unwrap_or(false)
}

/// Whether the collection is a board whose sharing the person switched off here: it is then neither offered, served
/// nor synced.
pub fn switched_off(conn: &Connection, collection: &str) -> bool {
    conn.query_row("SELECT 1 FROM db_sync_kanban_boards WHERE collection = ?1 AND sharing = 0", params![collection], |_| Ok(())).is_ok()
}

/// The collection a board is, or was, shared as.
pub fn collection_of(conn: &Connection, board_id: &str) -> rusqlite::Result<Option<String>> {
    conn.query_row("SELECT collection FROM db_sync_kanban_boards WHERE board_id = ?1", params![board_id], |r| r.get(0)).optional()
}

/// The person switched LAN sharing on for a board: this machine founds a collection for it, or takes up the one it
/// had. Nothing is sent from here.
pub fn turn_on(ctx: &mut Ctx, board_id: &str, host_label: &str, by: &str) -> Result<String, String> {
    if !ctx.active {
        return Err("another AgentMux on this computer does the sharing: switch it on there".to_string());
    }
    let conn = ctx.conn;
    kanban::init(conn).map_err(|e| e.to_string())?;
    let board: Option<(bool, bool)> = conn
        .query_row("SELECT is_default, archived FROM db_boards WHERE id = ?1", params![board_id], |r| Ok((r.get::<_, i64>(0)? != 0, r.get::<_, i64>(1)? != 0)))
        .optional()
        .map_err(|e| e.to_string())?;
    match board {
        None => return Err("there is no such board".to_string()),
        Some((true, _)) => return Err("the default board stays on this computer for now: share another board".to_string()),
        Some((_, true)) => return Err("an archived board can't be shared".to_string()),
        Some(_) => {}
    }
    if let Some(collection) = collection_of(conn, board_id).map_err(|e| e.to_string())? {
        share(conn, board_id, &collection, ctx.me.id, Some(by)).map_err(|e| e.to_string())?;
        return Ok(collection);
    }
    let collection = format!("{PREFIX}{}", uuid::Uuid::new_v4().simple());
    let subject = me(ctx, host_label).ok_or("this install has no key to share with")?;
    // The collection, its first key and the board's row are made together or not at all.
    let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
    let chains: &mut BTreeMap<_, _> = ctx.chains;
    let done = ops::found(conn, chains, ctx.keys, &collection, KIND, &subject, ctx.me.private, Policy::AutoProven, ctx.now_ms)
        .map_err(|e| format!("not shared ({})", e.code()))
        .and_then(|()| share(conn, board_id, &collection, ctx.me.id, Some(by)).map_err(|e| e.to_string()));
    match done {
        Ok(()) => tx.commit().map(|()| collection).map_err(|e| e.to_string()),
        Err(e) => {
            ctx.chains.remove(&collection);
            Err(e)
        }
    }
}

/// `sync.offers` for boards: the shared boards this machine would take `caller` into, named. Empty unless the caller
/// is proven to be the person's own machine.
pub fn offers(ctx: &Ctx, caller: &str) -> Result<Vec<Offer>, OpError> {
    if !any(ctx.conn) {
        return Ok(Vec::new());
    }
    let boards = shared(ctx.conn)?;
    let mut out = Vec::new();
    for offered in ops::offers(ctx, caller)?.into_iter().filter(|o| o.kind == KIND) {
        let Some(board) = boards.iter().find(|b| b.collection == offered.collection) else { continue };
        let name: Option<String> = ctx.conn.query_row("SELECT name FROM db_boards WHERE id = ?1", params![board.board_id], |r| r.get(0)).optional()?;
        out.push(Offer { collection: offered.collection, kind: offered.kind, name: name.unwrap_or_default() });
    }
    Ok(out)
}

/// Whether this machine takes `offer`: a board's collection it is not a member of, did not decline and does not have.
pub fn wants(ctx: &Ctx, offer: &Offer) -> bool {
    ctx.active
        && offer.kind == KIND
        && offer.collection.starts_with(PREFIX)
        && offer.collection.len() <= 64
        && !ctx.chains.contains_key(&offer.collection)
        && matches!(declined::is_declined(ctx.conn, &offer.collection), Ok(false))
        && !(any(ctx.conn) && founder_of(ctx.conn, &offer.collection).ok().flatten().is_some())
}

/// This machine was added to the board `offer` names, by `from`, which proved to be the person's own: takes the chain
/// and the keys and notes the board. The board appears once its founder has given this machine its range of numbers.
pub fn arrive(ctx: &mut Ctx, from: &str, offer: &Offer, entries: Vec<Entry>, keys: Vec<(u32, String)>, sigs: Vec<String>) -> Result<String, String> {
    if !wants(ctx, offer) {
        return Err("not wanted".to_string());
    }
    let chain = ops::take_join(&offer.collection, ctx.me.id, entries, &|m| m == from).map_err(|e| format!("{e:?}"))?;
    if !ops::join_keys_signed(&chain, &offer.collection, from, ctx.me.id, &keys, &sigs) {
        return Err("its keys are not signed by the machine that sent them".to_string());
    }
    if ctx.keys.take(&offer.collection, &keys) == 0 {
        return Err("no key came with it".to_string());
    }
    let founder = match chain.entries.first().map(|e| &e.change) {
        Some(Change::Found { member, .. }) => member.id.clone(),
        _ => return Err("its member list has no founder".to_string()),
    };
    let conn = ctx.conn;
    kanban::init(conn).map_err(|e| e.to_string())?;
    let board_id = format!("shared-{}", &uuid::Uuid::new_v4().simple().to_string()[..12]);
    let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
    let chains: &mut BTreeMap<_, _> = ctx.chains;
    let done = ops::adopt(conn, chains, &offer.collection, KIND, chain, ctx.now_ms)
        .map_err(|e| format!("not joined ({})", e.code()))
        .and_then(|()| share(conn, &board_id, &offer.collection, &founder, None).map_err(|e| e.to_string()));
    match done {
        Ok(()) => tx.commit().map(|()| board_id).map_err(|e| e.to_string()),
        Err(e) => {
            ctx.chains.remove(&offer.collection);
            Err(e)
        }
    }
}

/// A computer waiting for the person's yes to join a board.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Waiting {
    pub board_id: String,
    pub machine: String,
    pub label: String,
}

/// The computers waiting to join a shared board.
pub fn waiting(ctx: &Ctx) -> Vec<Waiting> {
    if !any(ctx.conn) {
        return Vec::new();
    }
    let boards = shared(ctx.conn).unwrap_or_default();
    ctx.pending
        .iter()
        .filter_map(|p| {
            let board = boards.iter().find(|b| b.collection == p.collection)?;
            Some(Waiting { board_id: board.board_id.clone(), machine: p.subject.id.clone(), label: clean_label(&p.subject.sealed_label) })
        })
        .collect()
}

/// The person's yes to a waiting computer.
pub fn allow(ctx: &mut Ctx, board_id: &str, machine: &str) -> Result<(), String> {
    let collection = collection_of(ctx.conn, board_id).map_err(|e| e.to_string())?.ok_or("this board is not shared")?;
    ops::approve(ctx, &collection, machine).map(|_| ()).map_err(|e| match e {
        OpError::Bad => "that computer is no longer asking to join".to_string(),
        other => format!("not allowed ({})", other.code()),
    })
}
