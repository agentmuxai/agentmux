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
pub fn turn_on(ctx: &mut Ctx, board_id: &str, host_label: &str) -> Result<String, String> {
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
        share(conn, board_id, &collection, ctx.me.id).map_err(|e| e.to_string())?;
        return Ok(collection);
    }
    let collection = format!("{PREFIX}{}", uuid::Uuid::new_v4().simple());
    let subject = me(ctx, host_label).ok_or("this install has no key to share with")?;
    // The collection, its first key and the board's row are made together or not at all.
    let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
    let chains: &mut BTreeMap<_, _> = ctx.chains;
    let done = ops::found(conn, chains, ctx.keys, &collection, KIND, &subject, ctx.me.private, Policy::AutoProven, ctx.now_ms)
        .map_err(|e| format!("not shared ({})", e.code()))
        .and_then(|()| share(conn, board_id, &collection, ctx.me.id).map_err(|e| e.to_string()));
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
/// and the keys and notes the board. The board appears once its founder has given this machine its numbers.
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
        .and_then(|()| share(conn, &board_id, &offer.collection, &founder).map_err(|e| e.to_string()));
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
