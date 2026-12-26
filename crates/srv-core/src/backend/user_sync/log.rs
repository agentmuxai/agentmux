// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! The change log and the state tables beside it (SPEC_USER_DATA_SYNC_LAYER §3.2, §5). Every change, made here or
//! taken from another machine, is one row of `db_sync_log`, keyed by its origin machine and that machine's
//! sequence number, so a catch-up is "everything after these sequences" and applying a record twice changes
//! nothing. `db_sync_state` points at the log row that is each record's current state. `db_sync_mark` is the
//! high-water mark of the head last accepted from a store, so an older head is refused (rollback).
//!
//! Functions take a `&Connection` so the whole layer is tested against in-memory stores of fake machines.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use rusqlite::{params, Connection, OptionalExtension, Row};
use serde::{Deserialize, Serialize};

use super::adapter::{Adapter, Merge, Side};
use super::hlc::{Clock, SkewRefused, Version};
use super::record::{BadRecord, Header, Record};

/// The tables, all `IF NOT EXISTS` so [`init`] may run on every open (no schema version bump). Nothing calls
/// `init` yet: the first collection's adapter does, when it starts writing the log.
pub(crate) const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS db_sync_collections (
        id         TEXT PRIMARY KEY,
        kind       TEXT NOT NULL,
        epoch      INTEGER NOT NULL DEFAULT 0,
        tier       TEXT NOT NULL DEFAULT 'local',
        created_at INTEGER NOT NULL DEFAULT 0
    );
    CREATE TABLE IF NOT EXISTS db_sync_log (
        collection TEXT NOT NULL,
        origin     TEXT NOT NULL,
        seq        INTEGER NOT NULL,
        record     TEXT NOT NULL,
        wall_ms    INTEGER NOT NULL,
        counter    INTEGER NOT NULL,
        machine    TEXT NOT NULL,
        epoch      INTEGER NOT NULL,
        tombstone  INTEGER NOT NULL DEFAULT 0,
        size       INTEGER NOT NULL,
        base_wall    INTEGER,
        base_counter INTEGER,
        base_machine TEXT,
        sig        TEXT NOT NULL,
        body       BLOB NOT NULL,
        PRIMARY KEY (collection, origin, seq)
    );
    CREATE TABLE IF NOT EXISTS db_sync_epoch_cut (
        collection TEXT NOT NULL,
        epoch      INTEGER NOT NULL,
        origin     TEXT NOT NULL,
        last_seq   INTEGER NOT NULL,
        PRIMARY KEY (collection, epoch, origin)
    );
    CREATE INDEX IF NOT EXISTS idx_sync_log_record ON db_sync_log (collection, record);
    CREATE TABLE IF NOT EXISTS db_sync_state (
        collection TEXT NOT NULL,
        record     TEXT NOT NULL,
        origin     TEXT NOT NULL,
        seq        INTEGER NOT NULL,
        PRIMARY KEY (collection, record)
    );
    -- Records to keep if they count and lose: stored void as they arrived (no adapter has been shown them), or held
    -- by one until they stopped counting.
    CREATE TABLE IF NOT EXISTS db_sync_untaken (
        collection TEXT NOT NULL,
        origin     TEXT NOT NULL,
        seq        INTEGER NOT NULL,
        PRIMARY KEY (collection, origin, seq)
    );
    CREATE TABLE IF NOT EXISTS db_sync_recheck (
        collection TEXT NOT NULL,
        origin     TEXT NOT NULL,
        seq        INTEGER NOT NULL,
        PRIMARY KEY (collection, origin, seq)
    );
    CREATE TABLE IF NOT EXISTS db_sync_waiting (
        collection TEXT NOT NULL,
        origin     TEXT NOT NULL,
        seq        INTEGER NOT NULL,
        PRIMARY KEY (collection, origin, seq)
    );
    CREATE TABLE IF NOT EXISTS db_sync_waiting_for (
        collection TEXT NOT NULL,
        target     TEXT NOT NULL,
        signer     TEXT NOT NULL,
        at         INTEGER NOT NULL,
        beside     INTEGER NOT NULL DEFAULT 0,
        PRIMARY KEY (collection, target, signer)
    );
    CREATE TABLE IF NOT EXISTS db_sync_lost_held (
        collection TEXT NOT NULL,
        entry      TEXT NOT NULL,
        target     TEXT NOT NULL,
        signer     TEXT NOT NULL,
        epoch      INTEGER NOT NULL,
        at         INTEGER NOT NULL,
        PRIMARY KEY (collection, entry, target)
    );
    CREATE TABLE IF NOT EXISTS db_sync_aside (
        collection TEXT NOT NULL,
        origin     TEXT NOT NULL,
        seq        INTEGER NOT NULL,
        PRIMARY KEY (collection, origin, seq)
    );
    CREATE TABLE IF NOT EXISTS db_sync_mark (
        collection TEXT PRIMARY KEY,
        generation INTEGER NOT NULL DEFAULT 0,
        vector     TEXT NOT NULL DEFAULT '{}'
    );";

/// What a machine holds of a collection: for each origin, the highest sequence it has.
pub type Vector = BTreeMap<String, u64>;
/// The public keys pinned for each origin machine.
pub type Pins = BTreeMap<String, [u8; 32]>;

/// Days a deleted record's tombstone is kept: a board, and a Vault.
pub const HORIZON_BOARD_DAYS: i64 = 30;
pub const HORIZON_VAULT_DAYS: i64 = 90;

/// Why a record was refused.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Refused {
    UnknownCollection,
    UnknownOrigin,
    Bad(BadRecord),
    /// The record is at another key epoch than the collection's here (a removed member, or news not yet taken in).
    Epoch { have: u32, got: u32 },
    Skew(SkewRefused),
    /// A sequence was skipped: ask the origin again from `have`.
    Gap { have: u64 },
    /// A head older than the one already accepted.
    Rollback,
    /// A different record than the one held at this origin and sequence: the origin signed two (it was restored from a backup and wrote
    /// again, or it is not honest). The one held stays; the refusal is recorded (`forks`).
    Fork { origin: String, seq: u64 },
    /// This machine holds its own writes to the collection until it has taken back what its peers hold of them (it looks restored from
    /// a backup): a new record now would reuse a sequence the peers already hold.
    Held,
    /// A peer's floor for an origin claims more of its records than this machine holds or was sent: not used, and recorded.
    Floor { origin: String },
    /// An origin has left as many records as a collection keeps of it apart (void, written after the others had stopped at an old key epoch)
    /// as it may, by count or by size: no more are kept.
    Capped { origin: String },
}

/// The most records one origin may have in a collection that are void: written at an old key epoch beyond the end the membership change named
/// for it, kept so its sequence stays unbroken and changing nothing. Small under test.
#[cfg(not(test))]
pub const MAX_VOID_RECORDS: i64 = 2000;
#[cfg(test)]
pub const MAX_VOID_RECORDS: i64 = 3;
/// The most bytes of them.
pub const MAX_VOID_BYTES: i64 = 16 * 1024 * 1024;

#[derive(Debug)]
pub enum SyncError {
    Refused(Refused),
    Db(rusqlite::Error),
    /// The caller's sealing of a body failed; nothing was written.
    Seal(String),
}

impl From<rusqlite::Error> for SyncError {
    fn from(e: rusqlite::Error) -> Self {
        SyncError::Db(e)
    }
}

impl From<Refused> for SyncError {
    fn from(r: Refused) -> Self {
        SyncError::Refused(r)
    }
}

/// What applying a record did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Outcome {
    Applied,
    KeptLocal,
    Conflict,
    /// Already held (same origin and sequence): nothing changed.
    Duplicate,
    /// Written at a key epoch after the others had stopped at it: kept so the origin's sequence is unbroken, and
    /// changing no record's state (the origin writes it again at the current epoch).
    Void,
}

/// The machine writing: its identifier, its signing key's seed and its clock.
pub struct Signer<'a> {
    pub machine: &'a str,
    pub private: &'a [u8],
    pub clock: &'a mut Clock,
}

pub fn init(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(SCHEMA)?;
    conn.execute_batch(super::floor::SCHEMA)?;
    conn.execute_batch(super::away::SCHEMA)?;
    conn.execute_batch(super::lock::SCHEMA)?;
    conn.execute_batch(super::chain_store::SCHEMA)?;
    conn.execute_batch(super::declined::SCHEMA)?;
    conn.execute_batch(super::keys::SCHEMA)
}

pub fn ensure_collection(conn: &Connection, id: &str, kind: &str, now_ms: i64) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT OR IGNORE INTO db_sync_collections (id, kind, created_at) VALUES (?1, ?2, ?3)",
        params![id, kind, now_ms],
    )?;
    Ok(())
}

pub fn collection_epoch(conn: &Connection, id: &str) -> rusqlite::Result<Option<u32>> {
    conn.query_row("SELECT epoch FROM db_sync_collections WHERE id = ?1", params![id], |r| r.get(0)).optional()
}

/// A member left: the collection moves to the next key epoch. `ended` is what the membership change says each
/// remaining member had written at the epoch being left: a record at that old epoch is still taken (a member that
/// had not yet caught up completes its catch-up) when it is within its origin's end; any other record at an old
/// epoch is refused, so a removed member (which has no end) cannot write on at the old key.
pub fn set_epoch(conn: &Connection, id: &str, epoch: u32, ended: &Vector) -> rusqlite::Result<()> {
    let tx = conn.unchecked_transaction()?;
    if let Some(old) = collection_epoch(&tx, id)? {
        for (origin, last) in ended {
            tx.execute(
                "INSERT OR REPLACE INTO db_sync_epoch_cut (collection, epoch, origin, last_seq) VALUES (?1, ?2, ?3, ?4)",
                params![id, old, origin, *last as i64],
            )?;
        }
    }
    tx.execute("UPDATE db_sync_collections SET epoch = ?2 WHERE id = ?1", params![id, epoch])?;
    tx.commit()
}

/// Sets the collection's key epoch and the ends of the epochs before it to exactly what the membership chain says now,
/// in either direction: a removal that lost a fork to another entry leaves no epoch and no ends behind. `cuts` holds,
/// for each epoch left, what each remaining member had written at it. Several statements: the caller makes them one
/// (`ops::sync_epoch` and `ops::store_chain` do), so a failure part-way leaves nothing changed.
pub fn reset_epochs(conn: &Connection, id: &str, epoch: u32, cuts: &[(u32, &Vector)]) -> rusqlite::Result<()> {
    // Most calls change nothing, and telling which rows a change moves reads the whole log twice.
    if epochs_are(conn, id, epoch, cuts)? {
        return Ok(());
    }
    let before = standing(conn, id)?;
    conn.execute("DELETE FROM db_sync_epoch_cut WHERE collection = ?1", params![id])?;
    for (left, ended) in cuts {
        for (origin, last) in ended.iter() {
            conn.execute(
                "INSERT INTO db_sync_epoch_cut (collection, epoch, origin, last_seq) VALUES (?1, ?2, ?3, ?4)",
                params![id, left, origin, *last as i64],
            )?;
        }
    }
    conn.execute("UPDATE db_sync_collections SET epoch = ?2 WHERE id = ?1", params![id, epoch])?;
    // A row that was void and no longer is (its removal lost a fork), or the other way round, is to be settled by
    // [`recheck`], which has the collection's adapter.
    let after = standing(conn, id)?;
    for (key, now) in &after {
        if before.get(key).is_some_and(|was| was != now) {
            conn.execute(
                "INSERT OR IGNORE INTO db_sync_recheck (collection, origin, seq) VALUES (?1, ?2, ?3)",
                params![id, key.0, key.1 as i64],
            )?;
        }
    }
    Ok(())
}

/// Whether the log already holds exactly this key epoch and these ends.
fn epochs_are(conn: &Connection, id: &str, epoch: u32, cuts: &[(u32, &Vector)]) -> rusqlite::Result<bool> {
    if collection_epoch(conn, id)? != Some(epoch) {
        return Ok(false);
    }
    let mut stmt = conn.prepare("SELECT epoch, origin, last_seq FROM db_sync_epoch_cut WHERE collection = ?1")?;
    let rows = stmt.query_map(params![id], |r| Ok((r.get::<_, u32>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?)))?;
    let held: BTreeSet<(u32, String, i64)> = rows.collect::<Result<_, _>>()?;
    let wanted = cuts.iter().flat_map(|(left, ended)| ended.iter().map(move |(origin, last)| (*left, origin.clone(), *last as i64)));
    Ok(held == wanted.collect())
}

/// Whether each row of the collection counts: it is at the collection's epoch, or within the end its origin had at its
/// own epoch, and it was not set aside for its date (`aside`). (A row that does not count is kept so its origin's sequence
/// is unbroken, and changes nothing.)
fn standing(conn: &Connection, id: &str) -> rusqlite::Result<BTreeMap<(String, u64), bool>> {
    let mut stmt = conn.prepare(
        "SELECT l.origin, l.seq, (l.epoch = (SELECT epoch FROM db_sync_collections WHERE id = ?1)
                OR l.seq <= COALESCE((SELECT last_seq FROM db_sync_epoch_cut c
                                      WHERE c.collection = ?1 AND c.origin = l.origin AND c.epoch = l.epoch), -1))
         FROM db_sync_log l WHERE l.collection = ?1",
    )?;
    let rows = stmt.query_map(params![id], |r| Ok(((r.get::<_, String>(0)?, r.get::<_, i64>(1)? as u64), r.get::<_, bool>(2)?)))?;
    let mut out: BTreeMap<(String, u64), bool> = rows.collect::<Result<_, _>>()?;
    for row in super::aside::all(conn, id)? {
        out.insert(row, false);
    }
    Ok(out)
}

/// Settles the records that a change of the epoch ends moved rows in or out of ([`reset_epochs`] notes them): a write
/// stored as void under a removal that then lost a fork counts now and is merged as it would have been, and one that
/// no longer counts stops being its record's state. What counts is merged oldest version first, as the adapter would
/// have taken the records in; what `me` wrote is kept whether or not it counts (it is written again at the current
/// epoch, which supersedes it). An adapter may read the log, so a record's rows are put back one at a time as they are
/// replayed: what a void row, or one still to come, says it replaced is not held yet. Answers how many records' state
/// moved.
pub fn recheck(conn: &Connection, collection: &str, me: &str, adapter: &dyn Adapter) -> rusqlite::Result<usize> {
    let tx = conn.unchecked_transaction()?;
    let moved = settle_noted(&tx, collection, me, adapter)?;
    tx.commit()?;
    Ok(moved)
}

/// [`recheck`] inside the caller's transaction.
fn settle_noted(tx: &Connection, collection: &str, me: &str, adapter: &dyn Adapter) -> rusqlite::Result<usize> {
    let records: Vec<String> = {
        let mut stmt = tx.prepare(
            "SELECT DISTINCT l.record FROM db_sync_recheck r
             JOIN db_sync_log l ON l.collection = r.collection AND l.origin = r.origin AND l.seq = r.seq
             WHERE r.collection = ?1 ORDER BY l.record",
        )?;
        let rows = stmt.query_map(params![collection], |r| r.get(0))?;
        rows.collect::<Result<_, _>>()?
    };
    let standing = standing(tx, collection)?;
    let set_aside = super::aside::all(tx, collection)?;
    let mut moved = 0;
    for record in records {
        let rows: Vec<Record> = {
            let mut stmt = tx.prepare(&format!("SELECT {COLS}, sig, body FROM db_sync_log WHERE collection = ?1 AND record = ?2"))?;
            let rows = stmt.query_map(params![collection, record], record_of)?;
            rows.collect::<Result<Vec<_>, _>>()?
        };
        let (mut counted, void): (Vec<Record>, Vec<Record>) = rows.into_iter().partition(|r| {
            let row = (r.header.origin.clone(), r.header.seq);
            !set_aside.contains(&row) && (r.header.origin == me || standing.get(&row).copied().unwrap_or(false))
        });
        counted.sort_by(|a, b| a.header.version.cmp(&b.header.version));
        let mut untaken = untaken_of(tx, collection, &record)?;
        move_out(tx, collection, &record)?;
        let mut state: Option<&Header> = None;
        for r in &counted {
            put_back(tx, &r.header)?;
            match adapter.replay(state, &r.header) {
                Merge::Applied | Merge::Conflict { current: Side::Incoming } => state = Some(&r.header),
                Merge::KeptLocal | Merge::Conflict { current: Side::Local } => {}
            }
        }
        put_back_rest(tx)?;
        let was = current(tx, collection, &record)?.map(|r| r.header);
        // The values the adapter held that count no longer: the one that stood, and those it was made on. One that counts
        // again and loses is kept beside what stands, as one never taken is. A row set aside for its date is not.
        let mut held = was.as_ref().map(|h| h.version.clone());
        while let Some(h) = held.and_then(|v| void.iter().map(|r| &r.header).find(|h| h.version == v)) {
            if !set_aside.contains(&(h.origin.clone(), h.seq)) {
                mark_untaken(tx, h)?;
            }
            held = h.base.clone().filter(|base| *base < h.version);
        }
        // Whether a counted version was made on top of `v`.
        let followed = |v: &Version| counted.iter().any(|r| r.header.base.as_ref() == Some(v));
        if was.as_ref().map(|h| (&h.origin, h.seq)) != state.map(|h| (&h.origin, h.seq)) {
            moved += 1;
            match state {
                Some(h) => {
                    point_state(tx, h)?;
                    // What stood before, when `h` was made apart from it and is the later of the two.
                    let passed = was.as_ref().filter(|w| {
                        w.version < h.version && !followed(&w.version) && counted.iter().any(|r| r.header.origin == w.origin && r.header.seq == w.seq)
                    });
                    adapter.settled(passed, h);
                }
                None => {
                    tx.execute("DELETE FROM db_sync_state WHERE collection = ?1 AND record = ?2", params![collection, record])?;
                }
            }
        }
        for r in &counted {
            let Header { origin, seq, .. } = &r.header;
            if untaken.remove(&(origin.clone(), *seq)) {
                if let Some(h) = state.filter(|h| (&h.origin, h.seq) != (origin, *seq) && !followed(&r.header.version)) {
                    adapter.lost(h, &r.header);
                }
                tx.execute("DELETE FROM db_sync_untaken WHERE collection = ?1 AND origin = ?2 AND seq = ?3", params![collection, origin, *seq as i64])?;
            }
        }
    }
    tx.execute("DELETE FROM db_sync_recheck WHERE collection = ?1", params![collection])?;
    Ok(moved)
}

/// Notes that the row headed `h` is to be kept if it counts and loses.
fn mark_untaken(conn: &Connection, h: &Header) -> rusqlite::Result<()> {
    conn.execute("INSERT OR IGNORE INTO db_sync_untaken (collection, origin, seq) VALUES (?1, ?2, ?3)", params![h.collection, h.origin, h.seq as i64])?;
    Ok(())
}

/// The rows of `record` to keep if they count and lose ([`mark_untaken`]), by origin and sequence.
fn untaken_of(conn: &Connection, collection: &str, record: &str) -> rusqlite::Result<BTreeSet<(String, u64)>> {
    let mut stmt = conn.prepare(
        "SELECT u.origin, u.seq FROM db_sync_untaken u
         JOIN db_sync_log l ON l.collection = u.collection AND l.origin = u.origin AND l.seq = u.seq
         WHERE u.collection = ?1 AND l.record = ?2",
    )?;
    let rows = stmt.query_map(params![collection, record], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)? as u64)))?;
    rows.collect()
}

/// Moves the rows of `record` out of the log, into a table of this connection's own.
fn move_out(conn: &Connection, collection: &str, record: &str) -> rusqlite::Result<()> {
    conn.execute_batch("CREATE TEMP TABLE IF NOT EXISTS sync_aside AS SELECT * FROM db_sync_log WHERE 0")?;
    conn.execute("INSERT INTO temp.sync_aside SELECT * FROM db_sync_log WHERE collection = ?1 AND record = ?2", params![collection, record])?;
    conn.execute("DELETE FROM db_sync_log WHERE collection = ?1 AND record = ?2", params![collection, record])?;
    Ok(())
}

fn put_back(conn: &Connection, h: &Header) -> rusqlite::Result<()> {
    conn.execute("INSERT INTO db_sync_log SELECT * FROM temp.sync_aside WHERE origin = ?1 AND seq = ?2", params![h.origin, h.seq as i64])?;
    Ok(())
}

/// Puts back the rows [`move_out`] moved and [`put_back`] did not.
fn put_back_rest(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch("INSERT OR IGNORE INTO db_sync_log SELECT * FROM temp.sync_aside; DELETE FROM temp.sync_aside")
}

/// The last sequence its origin had written at the epoch `h` is at, as the membership change that ended the epoch
/// named it; none if that epoch ended without the origin being a remaining member.
pub(super) fn epoch_end(conn: &Connection, h: &Header) -> rusqlite::Result<Option<i64>> {
    conn.query_row(
        "SELECT last_seq FROM db_sync_epoch_cut WHERE collection = ?1 AND epoch = ?2 AND origin = ?3",
        params![h.collection, h.epoch, h.origin],
        |r| r.get(0),
    )
    .optional()
}

pub fn horizon_days(kind: &str) -> i64 {
    if kind == "vault" {
        HORIZON_VAULT_DAYS
    } else {
        HORIZON_BOARD_DAYS
    }
}

const COLS: &str = "collection, record, wall_ms, counter, machine, origin, seq, epoch, tombstone, size, base_wall, base_counter, base_machine";

fn header_of(r: &Row) -> rusqlite::Result<Header> {
    let base = match r.get::<_, Option<i64>>(10)? {
        Some(wall_ms) => Some(Version { wall_ms, counter: r.get(11)?, machine: r.get(12)? }),
        None => None,
    };
    Ok(Header {
        collection: r.get(0)?,
        record: r.get(1)?,
        version: Version { wall_ms: r.get(2)?, counter: r.get(3)?, machine: r.get(4)? },
        base,
        origin: r.get(5)?,
        seq: r.get::<_, i64>(6)? as u64,
        epoch: r.get(7)?,
        tombstone: r.get::<_, i64>(8)? != 0,
        size: r.get::<_, i64>(9)? as u64,
    })
}

fn record_of(r: &Row) -> rusqlite::Result<Record> {
    Ok(Record { header: header_of(r)?, sig: r.get(13)?, body: r.get(14)? })
}

/// The highest sequence this machine holds of an origin: its highest row, or its floor when that is higher (what was let go of).
pub(super) fn have(conn: &Connection, collection: &str, origin: &str) -> rusqlite::Result<u64> {
    let n: Option<i64> = conn.query_row(
        "SELECT MAX(n) FROM (SELECT MAX(seq) AS n FROM db_sync_log WHERE collection = ?1 AND origin = ?2
                             UNION ALL SELECT floor FROM db_sync_floor WHERE collection = ?1 AND origin = ?2)",
        params![collection, origin],
        |r| r.get(0),
    )?;
    Ok(n.unwrap_or(0) as u64)
}

const HOLD_TABLE: &str = "CREATE TABLE IF NOT EXISTS db_sync_hold (collection TEXT PRIMARY KEY, since_ms INTEGER NOT NULL, need INTEGER NOT NULL DEFAULT 0)";
/// What a peer showed it holds of this machine's own records when it held more than this machine did: kept apart from the hold's own number,
/// which a mark kept outside the database raises too, so the two can be told apart.
const PEER_HOLD_TABLE: &str = "CREATE TABLE IF NOT EXISTS db_sync_hold_peer (collection TEXT PRIMARY KEY, need INTEGER NOT NULL, who TEXT NOT NULL DEFAULT '')";
const FORK_TABLE: &str = "CREATE TABLE IF NOT EXISTS db_sync_fork (
        collection TEXT NOT NULL, origin TEXT NOT NULL, seq INTEGER NOT NULL, held_sig TEXT NOT NULL, got_sig TEXT NOT NULL, seen_ms INTEGER NOT NULL,
        PRIMARY KEY (collection, origin, seq, got_sig)
    )";

fn table_made(conn: &Connection, name: &str) -> rusqlite::Result<bool> {
    Ok(conn.query_row("SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1", params![name], |_| Ok(())).optional()?.is_some())
}

/// How many of this machine's own records the peers are known to hold, if its writes to `collection` are held (see
/// [`Refused::Held`]). A database that never held any has no table for it; any other error is the caller's, not "not held".
pub fn held_until(conn: &Connection, collection: &str) -> rusqlite::Result<Option<u64>> {
    if !table_made(conn, "db_sync_hold")? {
        return Ok(None);
    }
    Ok(conn.query_row("SELECT need FROM db_sync_hold WHERE collection = ?1", params![collection], |r| r.get::<_, i64>(0)).optional()?.map(|n| n as u64))
}

/// Whether this machine holds its own writes to `collection`.
pub fn is_held(conn: &Connection, collection: &str) -> rusqlite::Result<bool> {
    Ok(held_until(conn, collection)?.is_some())
}

/// The most of this machine's own records a peer has shown it holds beyond what this machine does, while its writes to `collection` are held.
pub fn peer_need(conn: &Connection, collection: &str) -> rusqlite::Result<Option<u64>> {
    if !table_made(conn, "db_sync_hold_peer")? {
        return Ok(None);
    }
    Ok(conn.query_row("SELECT need FROM db_sync_hold_peer WHERE collection = ?1", params![collection], |r| r.get::<_, i64>(0)).optional()?.map(|n| n as u64))
}

/// The machine that showed the number [`peer_need`] gives, as the loop knew it by when the round ended; empty before then.
pub fn peer_who(conn: &Connection, collection: &str) -> rusqlite::Result<String> {
    if !table_made(conn, "db_sync_hold_peer")? || !has_column(conn, "db_sync_hold_peer", "who")? {
        return Ok(String::new());
    }
    Ok(conn.query_row("SELECT who FROM db_sync_hold_peer WHERE collection = ?1", params![collection], |r| r.get::<_, String>(0)).optional()?.unwrap_or_default())
}

/// Names the machine that showed it holds more of this machine's own records than this machine does, for the line the pane says it with.
pub fn note_peer_who(conn: &Connection, collection: &str, machine: &str) -> rusqlite::Result<()> {
    if !table_made(conn, "db_sync_hold_peer")? {
        return Ok(());
    }
    add_who_column(conn)?;
    conn.execute("UPDATE db_sync_hold_peer SET who = ?2 WHERE collection = ?1", params![collection, machine])?;
    Ok(())
}

fn has_column(conn: &Connection, table: &str, column: &str) -> rusqlite::Result<bool> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
    let names = stmt.query_map([], |r| r.get::<_, String>(1))?.collect::<Result<Vec<_>, _>>()?;
    Ok(names.iter().any(|n| n == column))
}

/// A table made before the machine was named gets its column.
fn add_who_column(conn: &Connection) -> rusqlite::Result<()> {
    if !has_column(conn, "db_sync_hold_peer", "who")? {
        conn.execute("ALTER TABLE db_sync_hold_peer ADD COLUMN who TEXT NOT NULL DEFAULT ''", [])?;
    }
    Ok(())
}

fn note_peer_need(conn: &Connection, collection: &str, need: u64) -> rusqlite::Result<()> {
    conn.execute(PEER_HOLD_TABLE, [])?;
    add_who_column(conn)?;
    conn.execute(
        "INSERT INTO db_sync_hold_peer (collection, need) VALUES (?1, ?2) ON CONFLICT (collection) DO UPDATE SET need = MAX(need, excluded.need)",
        params![collection, need as i64],
    )?;
    Ok(())
}

/// Holds this machine's own writes to `collection` until it holds `need` of its own records (the most any peer is known to hold).
pub fn hold(conn: &Connection, collection: &str, now_ms: i64, need: u64) -> rusqlite::Result<()> {
    conn.execute(HOLD_TABLE, [])?;
    conn.execute(
        "INSERT INTO db_sync_hold (collection, since_ms, need) VALUES (?1, ?2, ?3) ON CONFLICT (collection) DO UPDATE SET need = MAX(need, excluded.need)",
        params![collection, now_ms, need as i64],
    )?;
    Ok(())
}

/// Lets this machine write to `collection` again.
pub fn release(conn: &Connection, collection: &str) -> rusqlite::Result<()> {
    if table_made(conn, "db_sync_hold")? {
        conn.execute("DELETE FROM db_sync_hold WHERE collection = ?1", params![collection])?;
    }
    if table_made(conn, "db_sync_hold_peer")? {
        conn.execute("DELETE FROM db_sync_hold_peer WHERE collection = ?1", params![collection])?;
    }
    Ok(())
}

/// Reads what a peer holds (`theirs`) against what this machine holds of its own records: when the peer has more, this machine holds its
/// writes until it has as many as the most any peer has shown; when it has caught up with all of them, it lets them go. A peer that holds
/// fewer never lets go of what another showed. Whether this peer holds more of this machine's records than it does.
pub fn settle_hold(conn: &Connection, collection: &str, me: &str, theirs: &Vector, now_ms: i64) -> rusqlite::Result<bool> {
    let mine = vector(conn, collection)?.get(me).copied().unwrap_or(0);
    let theirs_me = theirs.get(me).copied().unwrap_or(0);
    if theirs_me > mine {
        note_peer_need(conn, collection, theirs_me)?;
        hold(conn, collection, now_ms, theirs_me)?;
        return Ok(true);
    }
    if held_until(conn, collection)?.is_some_and(|need| mine >= need) {
        release(conn, collection)?;
    }
    Ok(false)
}

/// The highest sequence this machine holds of its own records in `collection` (a floor counts as held).
pub fn own_held(conn: &Connection, collection: &str, me: &str) -> rusqlite::Result<u64> {
    Ok(vector(conn, collection)?.get(me).copied().unwrap_or(0))
}

/// How many of this machine's own records the log holds above the sequence `above`: what a round took back after a restore. A version the others
/// had let go of (the floor) is not a record and is not among them.
pub fn own_taken(conn: &Connection, collection: &str, me: &str, above: u64) -> rusqlite::Result<u64> {
    let n: i64 = conn.query_row("SELECT COUNT(*) FROM db_sync_log WHERE collection = ?1 AND origin = ?2 AND seq > ?3", params![collection, me, above as i64], |r| r.get(0))?;
    Ok(n as u64)
}

/// Records a second record signed for a place the log already holds one: who, where, the signature of each and when it was first seen.
fn record_fork(conn: &Connection, h: &Header, held_sig: &str, got_sig: &str, now_ms: i64) -> rusqlite::Result<()> {
    conn.execute(FORK_TABLE, [])?;
    conn.execute(
        "INSERT OR IGNORE INTO db_sync_fork (collection, origin, seq, held_sig, got_sig, seen_ms) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![h.collection, h.origin, h.seq as i64, held_sig, got_sig, now_ms],
    )?;
    Ok(())
}

/// Records a floor that claimed more than the machine holds or was sent: who, how much and when it was first seen.
pub(super) fn record_floor_refused(conn: &Connection, collection: &str, origin: &str, floor: u64, now_ms: i64) -> rusqlite::Result<()> {
    conn.execute(FORK_TABLE, [])?;
    conn.execute(
        "INSERT OR IGNORE INTO db_sync_fork (collection, origin, seq, held_sig, got_sig, seen_ms) VALUES (?1, ?2, ?3, 'floor', ?4, ?5)",
        params![collection, origin, floor as i64, format!("floor:{floor}"), now_ms],
    )?;
    Ok(())
}

/// The forks recorded for `collection`: the origin, the sequence and when it was first seen, oldest first.
pub fn forks(conn: &Connection, collection: &str) -> rusqlite::Result<Vec<(String, u64, i64)>> {
    if !table_made(conn, "db_sync_fork")? {
        return Ok(Vec::new());
    }
    let mut stmt = conn.prepare("SELECT origin, seq, seen_ms FROM db_sync_fork WHERE collection = ?1 ORDER BY seen_ms, origin, seq")?;
    let rows = stmt.query_map(params![collection], |r| Ok((r.get(0)?, r.get::<_, i64>(1)? as u64, r.get(2)?)))?;
    rows.collect()
}

/// How many records of each machine were refused for `collection` because the log already held another record for the same place: the
/// machine's id and the count, by machine. A floor that was refused is not a record and is not counted.
pub fn fork_counts(conn: &Connection, collection: &str) -> rusqlite::Result<Vec<(String, u32)>> {
    if !table_made(conn, "db_sync_fork")? {
        return Ok(Vec::new());
    }
    let mut stmt = conn.prepare("SELECT origin, COUNT(*) FROM db_sync_fork WHERE collection = ?1 AND held_sig != 'floor' GROUP BY origin ORDER BY origin")?;
    let rows = stmt.query_map(params![collection], |r| Ok((r.get::<_, String>(0)?, u32::try_from(r.get::<_, i64>(1)?).unwrap_or(u32::MAX))))?;
    rows.collect()
}

/// What this machine holds: the highest sequence of each origin (a floor counts as held).
pub fn vector(conn: &Connection, collection: &str) -> rusqlite::Result<Vector> {
    let mut stmt = conn.prepare(
        "SELECT origin, MAX(n) FROM (SELECT origin, seq AS n FROM db_sync_log WHERE collection = ?1
                                    UNION ALL SELECT origin, floor FROM db_sync_floor WHERE collection = ?1) GROUP BY origin",
    )?;
    let rows = stmt.query_map(params![collection], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)? as u64)))?;
    rows.collect()
}

/// Whether the peer holds more of this machine's own records than this machine does: the peer's highest sequence for
/// `me` is above this machine's own. Only a restore from a backup, or a copy of the data folder brought back, does that:
/// the machine's later records were lost here and live on in the peer.
pub fn rewound(me: &str, mine: &Vector, theirs: &Vector) -> bool {
    theirs.get(me).copied().unwrap_or(0) > mine.get(me).copied().unwrap_or(0)
}

pub(super) fn insert_log(conn: &Connection, rec: &Record) -> rusqlite::Result<()> {
    let h = &rec.header;
    let base = h.base.as_ref();
    conn.execute(
        "INSERT INTO db_sync_log (collection, origin, seq, record, wall_ms, counter, machine, epoch, tombstone, size,
                                  base_wall, base_counter, base_machine, sig, body)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
        params![
            h.collection, h.origin, h.seq as i64, h.record, h.version.wall_ms, h.version.counter, h.version.machine, h.epoch,
            h.tombstone as i64, h.size as i64, base.map(|b| b.wall_ms), base.map(|b| b.counter), base.map(|b| b.machine.clone()),
            rec.sig, rec.body
        ],
    )?;
    Ok(())
}

pub(super) fn point_state(conn: &Connection, h: &Header) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT OR REPLACE INTO db_sync_state (collection, record, origin, seq) VALUES (?1, ?2, ?3, ?4)",
        params![h.collection, h.record, h.origin, h.seq as i64],
    )?;
    Ok(())
}

/// One record of the log as it was written: by the machine that wrote it and its number there, whether or not it is the
/// record's current state.
pub fn get(conn: &Connection, collection: &str, origin: &str, seq: u64) -> rusqlite::Result<Option<Record>> {
    conn.query_row(
        "SELECT collection, record, wall_ms, counter, machine, origin, seq, epoch, tombstone, size,
                base_wall, base_counter, base_machine, sig, body
         FROM db_sync_log WHERE collection = ?1 AND origin = ?2 AND seq = ?3",
        params![collection, origin, seq as i64],
        record_of,
    )
    .optional()
}

/// A record's current state, as a whole record.
pub fn current(conn: &Connection, collection: &str, record: &str) -> rusqlite::Result<Option<Record>> {
    conn.query_row(
        "SELECT l.collection, l.record, l.wall_ms, l.counter, l.machine, l.origin, l.seq, l.epoch, l.tombstone, l.size,
                l.base_wall, l.base_counter, l.base_machine, l.sig, l.body
         FROM db_sync_state s JOIN db_sync_log l ON l.collection = s.collection AND l.origin = s.origin AND l.seq = s.seq
         WHERE s.collection = ?1 AND s.record = ?2",
        params![collection, record],
        record_of,
    )
    .optional()
}

/// Whether a collection other than `collection` holds `record` as a live record (not a tombstone): a record the log has
/// moved to another collection is live in the new one while the old one ends it.
pub fn live_elsewhere(conn: &Connection, collection: &str, record: &str) -> rusqlite::Result<bool> {
    let n: i64 = conn.query_row(
        "SELECT COUNT(*) FROM db_sync_state s JOIN db_sync_log l ON l.collection = s.collection AND l.origin = s.origin AND l.seq = s.seq
         WHERE s.collection != ?1 AND s.record = ?2 AND l.tombstone = 0",
        params![collection, record],
        |r| r.get(0),
    )?;
    Ok(n > 0)
}

/// The highest version this store holds in a collection, from any origin, leaving out what was set aside for its date.
pub(super) fn max_version(conn: &Connection, collection: &str) -> rusqlite::Result<Option<Version>> {
    conn.query_row(
        "SELECT wall_ms, counter, machine FROM db_sync_log l WHERE collection = ?1
         AND NOT EXISTS (SELECT 1 FROM db_sync_aside a WHERE a.collection = l.collection AND a.origin = l.origin AND a.seq = l.seq)
         ORDER BY wall_ms DESC, counter DESC, machine DESC LIMIT 1",
        params![collection],
        |r| Ok(Version { wall_ms: r.get(0)?, counter: r.get(1)?, machine: r.get(2)? }),
    )
    .optional()
}

/// A change made here: the next sequence of this machine's log, the next version of its clock, signed. The clock
/// is first raised to the highest version the log holds, so a clock made fresh after a restart (or a wall clock
/// that stepped back) still makes a version after the record's current state, and the new write may point it.
pub fn append_local(
    conn: &Connection,
    signer: &mut Signer,
    collection: &str,
    record: &str,
    body: Vec<u8>,
    tombstone: bool,
    now_ms: i64,
) -> Result<Record, SyncError> {
    append_local_with(conn, signer, collection, record, tombstone, now_ms, |_| Ok(body))
}

/// What the header of a record being written will carry, handed to the caller before the body is made so it can
/// seal the body for exactly that place (the associated data of the seal is these fields).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SealAt {
    pub collection: String,
    pub record: String,
    pub version: Version,
    pub base: Option<Version>,
    pub epoch: u32,
}

/// [`append_local`] with the body made by `seal` once the version, base and epoch are known. A tombstone has no
/// body: `seal` is not called. An error from `seal` writes nothing.
pub fn append_local_with(
    conn: &Connection,
    signer: &mut Signer,
    collection: &str,
    record: &str,
    tombstone: bool,
    now_ms: i64,
    seal: impl FnOnce(&SealAt) -> Result<Vec<u8>, String>,
) -> Result<Record, SyncError> {
    let base = current(conn, collection, record)?.map(|r| r.header.version);
    append_local_after(conn, signer, collection, record, tombstone, now_ms, base, seal)
}

/// [`append_local_with`] on top of the version `base` of the record, which is the one the write says it replaced: this machine's own current
/// one for a change it makes, and the newest one the others hold for a write it makes again (`counted_version`).
#[allow(clippy::too_many_arguments)]
pub fn append_local_after(
    conn: &Connection,
    signer: &mut Signer,
    collection: &str,
    record: &str,
    tombstone: bool,
    now_ms: i64,
    base: Option<Version>,
    seal: impl FnOnce(&SealAt) -> Result<Vec<u8>, String>,
) -> Result<Record, SyncError> {
    let epoch = collection_epoch(conn, collection)?.ok_or(Refused::UnknownCollection)?;
    if is_held(conn, collection)? {
        return Err(Refused::Held.into());
    }
    if let Some(held) = max_version(conn, collection)? {
        signer.clock.raise(&held);
    }
    let version = signer.clock.tick(now_ms);
    let body = if tombstone {
        Vec::new()
    } else {
        seal(&SealAt { collection: collection.to_string(), record: record.to_string(), version: version.clone(), base: base.clone(), epoch })
            .map_err(SyncError::Seal)?
    };
    let header = Header {
        collection: collection.to_string(),
        record: record.to_string(),
        version,
        base,
        origin: signer.machine.to_string(),
        seq: have(conn, collection, signer.machine)? + 1,
        epoch,
        tombstone,
        size: body.len() as u64,
    };
    let rec = Record::sign(signer.private, header, body).ok_or(Refused::Bad(BadRecord::Malformed))?;
    let tx = conn.unchecked_transaction()?;
    insert_log(&tx, &rec)?;
    point_state(&tx, &rec.header)?;
    // Lower than one this machine signed before only after a clock put back; what that was the state of is settled by the next round.
    super::aside::supersede(&tx, &rec.header)?;
    super::reseal::hold_if_waiting(&tx, &rec.header)?;
    tx.commit()?;
    Ok(rec)
}

/// A record from another machine. Refused unless it is at this collection's key epoch, from a pinned origin,
/// correctly signed, not too far ahead of this clock and the next in its origin's sequence; applying one already
/// held changes nothing. The adapter says whether it becomes the record's state.
pub fn apply_remote(
    conn: &Connection,
    rec: &Record,
    pins: &Pins,
    clock: &mut Clock,
    now_ms: i64,
    adapter: &dyn Adapter,
) -> Result<Outcome, SyncError> {
    apply_remote_floored(conn, rec, pins, clock, now_ms, adapter, &Vector::new())
}

/// [`apply_remote`] with the floors a peer stated with the record, already checked (`floor::check_claims`): a record whose origin's
/// sequence skips only what the floor says was let go of is the next one, and the floor of this machine rises to meet it.
pub fn apply_remote_floored(
    conn: &Connection,
    rec: &Record,
    pins: &Pins,
    clock: &mut Clock,
    now_ms: i64,
    adapter: &dyn Adapter,
    floors: &Vector,
) -> Result<Outcome, SyncError> {
    let h = &rec.header;
    let epoch = collection_epoch(conn, &h.collection)?.ok_or(Refused::UnknownCollection)?;
    // A record at an older epoch is taken only from an origin that remained when the epoch ended. Within the end it
    // counts like any other; beyond it, it was written after the others had stopped at that key: it is kept in the
    // log, so the origin's sequence stays unbroken, and it changes nothing (it is void).
    let mut void = false;
    if h.epoch > epoch {
        return Err(Refused::Epoch { have: epoch, got: h.epoch }.into());
    }
    if h.epoch < epoch {
        let end = epoch_end(conn, h)?.ok_or(Refused::Epoch { have: epoch, got: h.epoch })?;
        void = h.seq as i64 > end;
    }
    let key = pins.get(&h.origin).ok_or(Refused::UnknownOrigin)?;
    rec.verify(key).map_err(Refused::Bad)?;
    let held = have(conn, &h.collection, &h.origin)?;
    if h.seq <= held {
        // The same record again changes nothing; a different one at a place already held is a fork, refused and recorded.
        return match get(conn, &h.collection, &h.origin, h.seq)? {
            Some(stored) if stored.sig != rec.sig => {
                record_fork(conn, h, &stored.sig, &rec.sig, now_ms)?;
                Err(Refused::Fork { origin: h.origin.clone(), seq: h.seq }.into())
            }
            _ => Ok(Outcome::Duplicate),
        };
    }
    if h.seq > held + 1 {
        if floors.get(&h.origin).is_none_or(|f| *f < h.seq - 1) {
            return Err(Refused::Gap { have: held }.into());
        }
        super::floor::raise_floor(conn, &h.collection, &h.origin, h.seq - 1)?;
    }
    if void {
        if void_is_full(conn, &h.collection, &h.origin, h.size as i64)? {
            return Err(Refused::Capped { origin: h.origin.clone() }.into());
        }
        // Its date is checked as any record's is, but not taken in: a record that changes nothing must not move this
        // machine's clock (its next writes would be refused as ahead by the others).
        clock.clone().observe(&h.version, now_ms).map_err(Refused::Skew)?;
        let tx = conn.unchecked_transaction()?;
        give_up_earlier(&tx, h, clock, now_ms, adapter)?;
        insert_log(&tx, rec)?;
        mark_untaken(&tx, h)?;
        tx.commit()?;
        return Ok(Outcome::Void);
    }
    clock.observe(&h.version, now_ms).map_err(Refused::Skew)?;
    let tx = conn.unchecked_transaction()?;
    give_up_earlier(&tx, h, clock, now_ms, adapter)?;
    insert_log(&tx, rec)?;
    let local = current(&tx, &h.collection, &h.record)?.map(|r| r.header);
    let merge = adapter.merge(local.as_ref(), h);
    if matches!(merge, Merge::Applied | Merge::Conflict { current: Side::Incoming }) {
        point_state(&tx, h)?;
    }
    tx.commit()?;
    Ok(match merge {
        Merge::Applied => Outcome::Applied,
        Merge::KeptLocal => Outcome::KeptLocal,
        Merge::Conflict { .. } => Outcome::Conflict,
    })
}

/// Before the record headed `h` is taken in: sets aside what it shows was dated wrong (`aside::supersede`) and settles what
/// those were the state of.
fn give_up_earlier(tx: &Connection, h: &Header, clock: &mut Clock, now_ms: i64, adapter: &dyn Adapter) -> rusqlite::Result<()> {
    if super::aside::supersede(tx, h)? > 0 {
        settle_noted(tx, &h.collection, clock.machine(), adapter)?;
        // The clock may have taken in a date that no longer counts.
        clock.settle(now_ms);
    }
    Ok(())
}

/// Takes a record in set aside (`aside::apply_in_batch`): kept, and changes nothing but what it sets aside itself.
pub(super) fn keep_aside(conn: &Connection, rec: &Record, clock: &mut Clock, now_ms: i64, adapter: &dyn Adapter) -> rusqlite::Result<()> {
    let h = &rec.header;
    let tx = conn.unchecked_transaction()?;
    give_up_earlier(&tx, h, clock, now_ms, adapter)?;
    insert_log(&tx, rec)?;
    tx.execute("INSERT OR IGNORE INTO db_sync_aside (collection, origin, seq) VALUES (?1, ?2, ?3)", params![h.collection, h.origin, h.seq as i64])?;
    tx.commit()
}

/// Whether `origin` has as many void records in the collection as it may, or this one of `size` bytes would take it over the bytes it may.
fn void_is_full(conn: &Connection, collection: &str, origin: &str, size: i64) -> rusqlite::Result<bool> {
    let (count, bytes): (i64, i64) = conn.query_row(
        "SELECT COUNT(*), COALESCE(SUM(l.size), 0) FROM db_sync_log l
         WHERE l.collection = ?1 AND l.origin = ?2 AND l.epoch < (SELECT epoch FROM db_sync_collections WHERE id = ?1)
           AND l.seq > COALESCE((SELECT last_seq FROM db_sync_epoch_cut c WHERE c.collection = ?1 AND c.origin = l.origin AND c.epoch = l.epoch), -1)",
        params![collection, origin],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    Ok(count >= MAX_VOID_RECORDS || bytes + size > MAX_VOID_BYTES)
}

/// What a peer lacks: the records after the sequences in `vector`, per origin, at most `limit`, oldest version first.
/// A record at an epoch other than the collection's is served only if its origin remained when that epoch ended (the
/// peer keeps one beyond the end as void): any other would be refused, so it is never sent and the peer's vector
/// never waits on it.
pub fn since(conn: &Connection, collection: &str, vector: &Vector, limit: usize) -> rusqlite::Result<Vec<Record>> {
    let mut origins = conn.prepare("SELECT DISTINCT origin FROM db_sync_log WHERE collection = ?1 ORDER BY origin")?;
    let names: Vec<String> = origins.query_map(params![collection], |r| r.get(0))?.collect::<Result<_, _>>()?;
    let mut queues: Vec<VecDeque<Record>> = Vec::new();
    for origin in names {
        let after = vector.get(&origin).copied().unwrap_or(0) as i64;
        let mut stmt = conn.prepare(&format!(
            "SELECT {COLS}, sig, body FROM db_sync_log WHERE collection = ?1 AND origin = ?2 AND seq > ?3
             AND (epoch = (SELECT epoch FROM db_sync_collections WHERE id = ?1)
                  OR EXISTS (SELECT 1 FROM db_sync_epoch_cut c WHERE c.collection = ?1 AND c.origin = ?2 AND c.epoch = db_sync_log.epoch))
             AND NOT EXISTS (SELECT 1 FROM db_sync_waiting w WHERE w.collection = ?1 AND w.origin = ?2 AND w.seq = db_sync_log.seq)
             ORDER BY seq LIMIT ?4"
        ))?;
        let rows = stmt.query_map(params![collection, origin, after, limit as i64], record_of)?;
        queues.push(rows.collect::<Result<_, _>>()?);
    }
    // Oldest version first, so a record arrives after the ones it replaced, and each origin's own in sequence, so a cut at
    // `limit` keeps a prefix of each. An origin's versions rise with its sequence except where its clock was put back.
    let mut out = Vec::new();
    while out.len() < limit {
        let next = queues.iter_mut().filter(|q| !q.is_empty()).min_by(|a, b| a[0].header.version.cmp(&b[0].header.version));
        let Some(queue) = next else { break };
        out.extend(queue.pop_front());
    }
    Ok(out)
}

/// The newest version of `record` that counts here: from a row at the collection's epoch, or within the end its origin had at the epoch it was
/// written at. What a machine writes again after a removal cut its own writes off is written on top of this one, the one the others hold.
pub fn counted_version(conn: &Connection, collection: &str, record: &str) -> rusqlite::Result<Option<Version>> {
    let standing = standing(conn, collection)?;
    let mut stmt = conn.prepare(&format!("SELECT {COLS} FROM db_sync_log WHERE collection = ?1 AND record = ?2"))?;
    let rows = stmt.query_map(params![collection, record], header_of)?;
    let mut best: Option<Version> = None;
    for h in rows {
        let h = h?;
        if standing.get(&(h.origin.clone(), h.seq)).copied().unwrap_or(false) && best.as_ref().is_none_or(|b| h.version > *b) {
            best = Some(h.version);
        }
    }
    Ok(best)
}

/// One record of the collection written at `epoch` that is not a delete, if this machine holds one: what a key delivered for that
/// epoch has to open before it is kept.
pub fn held_at(conn: &Connection, collection: &str, epoch: u32) -> rusqlite::Result<Option<Record>> {
    conn.query_row(
        "SELECT l.collection, l.record, l.wall_ms, l.counter, l.machine, l.origin, l.seq, l.epoch, l.tombstone, l.size,
                l.base_wall, l.base_counter, l.base_machine, l.sig, l.body
         FROM db_sync_log l WHERE l.collection = ?1 AND l.epoch = ?2 AND l.tombstone = 0
           AND NOT EXISTS (SELECT 1 FROM db_sync_waiting w WHERE w.collection = l.collection AND w.origin = l.origin AND w.seq = l.seq)
         ORDER BY l.seq LIMIT 1",
        params![collection, epoch],
        record_of,
    )
    .optional()
}

/// The rows of the collection written at any of `epochs`, each origin's in its own sequence.
pub(super) fn at_epochs(conn: &Connection, collection: &str, epochs: &[u32]) -> rusqlite::Result<Vec<Record>> {
    let mut stmt = conn.prepare(&format!("SELECT {COLS}, sig, body FROM db_sync_log WHERE collection = ?1 AND epoch = ?2 ORDER BY origin, seq"))?;
    let mut out = Vec::new();
    for epoch in epochs.iter().collect::<std::collections::BTreeSet<_>>() {
        for row in stmt.query_map(params![collection, epoch], record_of)? {
            out.push(row?);
        }
    }
    Ok(out)
}

/// What this machine wrote at an older key epoch beyond the end the membership change named for it, and that is still
/// a record's current state: the writes the others refuse, to be written again at the current epoch.
pub fn cut_off(conn: &Connection, collection: &str, origin: &str) -> rusqlite::Result<Vec<Record>> {
    let mut stmt = conn.prepare(
        "SELECT l.collection, l.record, l.wall_ms, l.counter, l.machine, l.origin, l.seq, l.epoch, l.tombstone, l.size,
                l.base_wall, l.base_counter, l.base_machine, l.sig, l.body
         FROM db_sync_state s JOIN db_sync_log l ON l.collection = s.collection AND l.origin = s.origin AND l.seq = s.seq
         WHERE s.collection = ?1 AND l.origin = ?2 AND l.epoch < (SELECT epoch FROM db_sync_collections WHERE id = ?1)
           AND l.seq > COALESCE((SELECT last_seq FROM db_sync_epoch_cut c WHERE c.collection = ?1 AND c.origin = ?2 AND c.epoch = l.epoch), l.seq)
           AND NOT EXISTS (SELECT 1 FROM db_sync_waiting w WHERE w.collection = l.collection AND w.origin = l.origin AND w.seq = l.seq)
         ORDER BY l.seq",
    )?;
    let rows = stmt.query_map(params![collection, origin], record_of)?;
    rows.collect()
}

/// The newest head accepted from a store: a generation (it rises when a store compacts or re-seals) and the vector.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Head {
    pub generation: u64,
    pub vector: Vector,
}

pub fn mark(conn: &Connection, collection: &str) -> rusqlite::Result<Head> {
    let row: Option<(i64, String)> = conn
        .query_row("SELECT generation, vector FROM db_sync_mark WHERE collection = ?1", params![collection], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    Ok(match row {
        Some((g, v)) => Head { generation: g as u64, vector: serde_json::from_str(&v).unwrap_or_default() },
        None => Head::default(),
    })
}

/// Takes a head served by a store as the new high-water mark; refuses one lower than the mark (a lower generation,
/// or the same generation with any origin behind where it was).
pub fn accept_head(conn: &Connection, collection: &str, head: &Head) -> Result<(), SyncError> {
    let m = mark(conn, collection)?;
    let behind = head.generation < m.generation
        || (head.generation == m.generation && m.vector.iter().any(|(o, s)| head.vector.get(o).copied().unwrap_or(0) < *s));
    if behind {
        return Err(Refused::Rollback.into());
    }
    conn.execute(
        "INSERT OR REPLACE INTO db_sync_mark (collection, generation, vector) VALUES (?1, ?2, ?3)",
        params![collection, head.generation as i64, serde_json::to_string(&head.vector).unwrap_or_else(|_| "{}".into())],
    )?;
    Ok(())
}

/// Records whose current state is a tombstone older than the collection's horizon: safe to forget once every
/// member has acknowledged them.
pub fn expired_tombstones(conn: &Connection, collection: &str, now_ms: i64) -> rusqlite::Result<Vec<String>> {
    let kind: String = conn.query_row("SELECT kind FROM db_sync_collections WHERE id = ?1", params![collection], |r| r.get(0))?;
    let cutoff = now_ms - horizon_days(&kind) * 86_400_000;
    let mut stmt = conn.prepare(
        "SELECT l.record FROM db_sync_state s JOIN db_sync_log l ON l.collection = s.collection AND l.origin = s.origin AND l.seq = s.seq
         WHERE s.collection = ?1 AND l.tombstone = 1 AND l.wall_ms < ?2 ORDER BY l.record",
    )?;
    let rows = stmt.query_map(params![collection, cutoff], |r| r.get(0))?;
    rows.collect()
}

/// A member that was last in contact before the horizon resyncs from scratch; what it changed offline goes to the
/// conflict inbox, not silently lost.
pub fn needs_full_resync(last_contact_ms: i64, now_ms: i64, horizon_days: i64) -> bool {
    now_ms - last_contact_ms > horizon_days * 86_400_000
}

/// What kind of change a history line is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    Created,
    Updated,
    Deleted,
}

/// A line of a collection's change history: who (which machine), when, what kind of change; never a value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryEntry {
    pub machine: String,
    pub seq: u64,
    pub wall_ms: i64,
    pub record: String,
    pub change: Change,
}

/// The collection's change history, newest first, from its log.
pub fn history(conn: &Connection, collection: &str, limit: usize) -> rusqlite::Result<Vec<HistoryEntry>> {
    let mut stmt = conn.prepare(
        "SELECT origin, seq, wall_ms, counter, record, tombstone, machine FROM db_sync_log WHERE collection = ?1
         ORDER BY wall_ms DESC, counter DESC, machine DESC LIMIT ?2",
    )?;
    let rows: Vec<(String, i64, i64, i64, String, i64, String)> = stmt
        .query_map(params![collection, limit as i64], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?))
        })?
        .collect::<Result<_, _>>()?;
    let mut out = Vec::new();
    for (origin, seq, wall_ms, counter, record, tombstone, version_machine) in rows {
        let change = if tombstone != 0 {
            Change::Deleted
        } else {
            // The nearest earlier entry of the record: a change after a live one is an update; after a delete, or
            // with nothing before it, the record is made (again).
            let before: Option<i64> = conn
                .query_row(
                    "SELECT tombstone FROM db_sync_log WHERE collection = ?1 AND record = ?2
                     AND (wall_ms < ?3 OR (wall_ms = ?3 AND (counter < ?4 OR (counter = ?4 AND machine < ?5))))
                     ORDER BY wall_ms DESC, counter DESC, machine DESC LIMIT 1",
                    params![collection, record, wall_ms, counter, version_machine],
                    |r| r.get(0),
                )
                .optional()?;
            if before == Some(0) {
                Change::Updated
            } else {
                Change::Created
            }
        };
        out.push(HistoryEntry { machine: origin, seq: seq as u64, wall_ms, record, change });
    }
    Ok(out)
}
